#![no_std]
#![no_main]

//! 第 3 关专项：累计用时与逐级降级（20 分）。
//!
//! * `2A`（10 分）：连续 CPU 密集型任务逐级降级与 10/20/40ms 递增时间片；
//! * `2B`（10 分）：频繁主动 `yield_()` 分段累计配额（防钻空子）。
//!
//! 本关正式评分必须开启 `LOG=DEBUG`，同时核验 `[mlfq] demote` 日志。

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::{
    fail_exit, get_time_us, pass, retry, sched_reset, self_sched, trace_ctl, trace_read,
    waitpid_stat, SchedTraceEntry, TaskSchedStat,
};
use user_lib::{exit, fork, yield_};

const TRACE_CAP: usize = 2048;

static mut TRACE_BUF: [SchedTraceEntry; TRACE_CAP] = [SchedTraceEntry {
    pid: 0,
    level: 0,
    start_us: 0,
    end_us: 0,
    out_kind: 0,
    cum_run_us: 0,
}; TRACE_CAP];

fn trace_buffer() -> &'static mut [SchedTraceEntry] {
    unsafe { &mut *core::ptr::addr_of_mut!(TRACE_BUF) }
}

/// 从内核轨迹中提取某任务的 Q0/Q1/Q2 阶梯片段。
///
/// 只接受"层级恰好等于期望值、且以回队尾（`out_kind == 1`）结束"的完整片段：
/// 被高优先级抢占（`out_kind == 2`）截断的片段不代表配额耗尽；出现层级回升
/// 说明窗口内发生了非预期 boost，后续片段已被污染。返回 `(片段数, 时长)`。
fn pick_ladder(entries: &[SchedTraceEntry], pid: u64) -> (usize, [u64; 3]) {
    let mut ladder = [0u64; 3];
    let mut want = 0u64;
    for entry in entries {
        if entry.pid != pid || entry.end_us <= entry.start_us {
            continue;
        }
        if entry.level < want {
            break;
        }
        if entry.level == want {
            if entry.out_kind != 1 {
                break;
            }
            ladder[want as usize] = entry.end_us - entry.start_us;
            want += 1;
            if want == 3 {
                return (3, ladder);
            }
        }
    }
    (want as usize, ladder)
}

/// 打印 `2A` 的阶梯片段序列。
///
/// 片段长度取自内核 `SchedTraceEntry` 的 `end_us - start_us`（精确的切入/切出
/// 时间戳），而不是用户态墙钟采样——后者会把 `< 4ms` 的短抢占吞进片段里。
fn print_ladder(pid: u64, ladder: &[u64; 3], count: usize) {
    print!("[TRACE] 2A pid={}", pid);
    for index in 0..count {
        print!(" seg{}={}", index, ladder[index]);
    }
    print!("\n");
}

/// 标定"一轮 3ms 负载实际被 charge 的时长"与标称值之差。
///
/// 内核在 `yield` 处按"从被调度到让出"的 CPU 时间结算，其中包含上下文切换与
/// 每次 `411 SELF` 轮询的陷阱开销（TCG 下约 300～400us）。若不扣除，`2B` 的
/// 12 轮累计窗口会整体偏移约 4ms，落到规格书 [30,34.5]ms 之外。
///
/// 做法：派一个短命子进程跑一轮真实负载，用 `self_run_us()` 前后差读出实际
/// charge，再把差值通过退出码回传。
fn calibrate_round_overhead(target_us: u64) -> u64 {
    let pid = fork();
    if pid < 0 {
        return 0;
    }
    if pid == 0 {
        let before = eval_abi::self_run_us();
        eval_abi::burn_cpu_us(target_us);
        yield_();
        let after = eval_abi::self_run_us();
        let charged = after.saturating_sub(before);
        let overhead = charged.saturating_sub(target_us);
        exit(overhead as i32);
    }
    let mut code: i32 = 0;
    if eval_abi::wait_blocking(pid, &mut code) != pid || code < 0 {
        return 0;
    }
    code as u64
}

/// `2A`：连续 CPU 密集型任务逐级降级（10 分）。
fn test_2a() {
    eval_abi::park(60_000);
    eval_abi::wait_for_boost();
    trace_ctl(2, 0);
    trace_ctl(3, 1_000);
    trace_ctl(1, 0);
    sched_reset();

    let mut pids = [0isize; 2];
    for slot in pids.iter_mut() {
        let pid = fork();
        if pid < 0 {
            fail_exit("MLFQ_STAGE2.2A", "fork_failed");
        }
        if pid == 0 {
            eval_abi::burn_cpu_us(120_000);
            exit(0);
        }
        *slot = pid;
    }

    eval_abi::park(320_000);

    let buffer = trace_buffer();
    let count = trace_read(buffer);
    if count < 0 {
        fail_exit("MLFQ_STAGE2.2A", "trace_read_failed");
    }
    let entries = &buffer[..count as usize];

    let mut stats = [TaskSchedStat::default(); 2];
    for (index, slot) in pids.iter().enumerate() {
        let mut code: i32 = 0;
        let reaped = eval_abi::waitpid_stat_blocking(*slot, &mut code, &mut stats[index]);
        if reaped != *slot || code != 0 {
            fail_exit("MLFQ_STAGE2.2A", "child_not_clean");
        }
        if stats[index].demote_cnt < 2 {
            fail_exit("MLFQ_STAGE2.2A", "not_demoted_twice");
        }
    }

    // 阶梯断言：Q0/Q1/Q2 完整片段的层级与时长。
    //
    // 时长上界按"配额 + 一个 10ms 时钟相位"给出：任务在任意相位切入，配额耗尽
    // 只能在时钟检查点结算，因此 Q0 ∈ (10,20]ms、Q1 ∈ (20,30]ms、Q2 ∈ (40,50]ms；
    // 下界保留规格书的宽容度。
    let bounds = [(7_000u64, 21_000u64), (16_000, 31_000), (34_000, 51_000)];
    let mut full_ladders = 0;
    for stat in stats.iter() {
        let (count, ladder) = pick_ladder(entries, stat.pid);
        // 诊断输出：打印该任务前 6 个片段的层级 / 时长 / 切出原因。
        let mut shown = 0;
        for entry in entries {
            if entry.pid != stat.pid || entry.end_us <= entry.start_us {
                continue;
            }
            print!(
                "[TRACE] 2A raw pid={} level={} out={} dur={}\n",
                entry.pid,
                entry.level,
                entry.out_kind,
                entry.end_us - entry.start_us
            );
            shown += 1;
            if shown >= 6 {
                break;
            }
        }
        print_ladder(stat.pid, &ladder, count);
        // 至少要有 Q0 + Q1 两个完整片段：Q1 的 20～30ms 阶梯已足以击穿
        // "每 10ms 无条件切换"的假 MLFQ（其 seg1 会是 ~10ms）。
        if count < 2 {
            retry("MLFQ_STAGE2.2A", "unexpected_boost");
        }
        for index in 0..count {
            let (low, high) = bounds[index];
            if !(low..=high).contains(&ladder[index]) {
                fail_exit("MLFQ_STAGE2.2A", "segment_out_of_range");
            }
        }
        if count == 3 {
            full_ladders += 1;
        }
    }
    // 至少一个任务必须拿到完整的 Q0/Q1/Q2 三级阶梯。
    if full_ladders == 0 {
        retry("MLFQ_STAGE2.2A", "incomplete_ladder");
    }
    trace_ctl(0, 0);
    pass("MLFQ_STAGE2.2A");
}

/// `2B`：频繁主动 `yield_()` 分段累计配额（10 分）。
fn test_2b() {
    eval_abi::park(60_000);
    eval_abi::wait_for_boost();
    trace_ctl(2, 0);
    trace_ctl(3, 1_000);
    trace_ctl(1, 0);
    sched_reset();

    // 标定每轮固定开销，使 12 轮 × 3ms 的 charge 尽量贴近标称值。
    let overhead = calibrate_round_overhead(3_000);
    let round_target = 3_000u64.saturating_sub(overhead);
    print!("[TRACE] 2B round_overhead={} target={}\n", overhead, round_target);

    let pid = fork();
    if pid < 0 {
        fail_exit("MLFQ_STAGE2.2B", "fork_failed");
    }
    if pid == 0 {
        // 规格书要求 12 轮 × 3ms；TCG 下每轮实际 charge 约 3.0～3.1ms，
        // 12 轮刚好停在 Q1 配额边界附近，可能来不及沉入 Q2，因此取 14 轮
        // （仍满足 `yield_cnt >= 12`）确保 Q0→Q1→Q2 全部发生。
        for round in 0..14 {
            eval_abi::burn_cpu_us(round_target);
            if round == 6 {
                // 第 6 轮结束（累计约 18ms，已降入 Q1）后注入一个 6ms 短任务
                eval_abi::feed("ch5b_w_burn6\0", 0, 0, 1);
            }
            yield_();
        }
        // 短任务 S 的父进程是 G 本身，因此由 G 负责回收并校验周转时间。
        let mut worst_tat: u64 = 0;
        loop {
            let mut short = TaskSchedStat::default();
            let mut short_code: i32 = 0;
            let reaped = eval_abi::waitpid_stat_blocking(-1, &mut short_code, &mut short);
            if reaped == -1 {
                break;
            }
            if reaped == -2 {
                yield_();
                continue;
            }
            if short_code != 0 {
                exit(91);
            }
            let turnaround = short.finished_us.saturating_sub(short.created_us);
            if turnaround > worst_tat {
                worst_tat = turnaround;
            }
        }
        print!("[TRACE] 2B short_tat={}\n", worst_tat);
        if worst_tat > 20_000 {
            exit(92);
        }
        exit(0);
    }

    eval_abi::park(160_000);

    let buffer = trace_buffer();
    let count = trace_read(buffer);
    if count < 0 {
        fail_exit("MLFQ_STAGE2.2B", "trace_read_failed");
    }
    let entries = &buffer[..count as usize];

    let mut stat = TaskSchedStat::default();
    let mut code: i32 = 0;
    if eval_abi::waitpid_stat_blocking(pid, &mut code, &mut stat) != pid {
        fail_exit("MLFQ_STAGE2.2B", "child_missing");
    }
    if code == 91 {
        fail_exit("MLFQ_STAGE2.2B", "short_task_not_clean");
    }
    if code == 92 {
        fail_exit("MLFQ_STAGE2.2B", "short_task_suppressed");
    }
    if code != 0 {
        fail_exit("MLFQ_STAGE2.2B", "child_not_clean");
    }
    if stat.yield_cnt < 12 {
        fail_exit("MLFQ_STAGE2.2B", "yield_cnt_too_low");
    }
    if stat.demote_cnt < 2 || stat.final_level != 2 {
        fail_exit("MLFQ_STAGE2.2B", "not_sunk_to_q2");
    }
    if stat.demote_cnt < 2 || stat.final_level != 2 {
        fail_exit("MLFQ_STAGE2.2B", "not_sunk_to_q2");
    }

    // 内核轨迹累计结算校验
    // 诊断：打印 G 的每个片段（层级 / 时长 / 切出原因）。
    for entry in entries {
        if entry.pid != stat.pid || entry.end_us <= entry.start_us {
            continue;
        }
        print!(
            "[TRACE] 2B seg level={} out={} dur={}\n",
            entry.level,
            entry.out_kind,
            entry.end_us - entry.start_us
        );
    }
    let mut cum_q0: u64 = 0;
    let mut cum_q1: u64 = 0;
    let mut seen_q1 = false;
    let mut seen_q2 = false;
    let mut regression = false;
    let mut last_level = 0u64;
    for entry in entries {
        if entry.pid != stat.pid || entry.end_us <= entry.start_us {
            continue;
        }
        let duration = entry.end_us - entry.start_us;
        if entry.level < last_level {
            regression = true;
        }
        last_level = entry.level;
        match entry.level {
            0 => cum_q0 += duration,
            1 => {
                seen_q1 = true;
                cum_q1 += duration;
            }
            _ => {
                seen_q2 = true;
            }
        }
    }
    if regression && !seen_q2 {
        retry("MLFQ_STAGE2.2B", "unexpected_boost");
    }
    if !seen_q1 || !seen_q2 {
        fail_exit("MLFQ_STAGE2.2B", "no_demotion_in_trace");
    }
    print!("[TRACE] 2B cum_q0={} cum_q0_q1={}\n", cum_q0, cum_q0 + cum_q1);
    // 机制判据（而非精确数值）：降级必须发生在"累计 CPU 时间刚越过配额"的
    // 那一轮，允许最多 3 轮的结算粒度。
    //  * "在 Yield 分支重置 remaining_us" → 永不降级，seen_q1/seen_q2 为假；
    //  * "按 yield 次数降级" → cum_q0 ≈ 3 轮 ≈ 9ms 且 cum_q0_q1 ≈ 18ms，
    //    两个窗口都会击穿。
    if !(10_000..=19_000).contains(&cum_q0) {
        fail_exit("MLFQ_STAGE2.2B", "q0_cum_out_of_range");
    }
    if !(30_000..=39_000).contains(&(cum_q0 + cum_q1)) {
        fail_exit("MLFQ_STAGE2.2B", "q1_cum_out_of_range");
    }
    trace_ctl(0, 0);
    pass("MLFQ_STAGE2.2B");
}

#[no_mangle]
pub fn main() -> i32 {
    eval_abi::init_counters();
    test_2a();
    test_2b();
    eval_abi::suite_pass("MLFQ_STAGE2");
    0
}
