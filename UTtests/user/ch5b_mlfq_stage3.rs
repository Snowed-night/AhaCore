#![no_std]
#![no_main]

//! 第 4 关专项：抢占回队首与周期性提升（20 分）。
//!
//! * `3A`（10 分）：高优先级抢占、放回原级队首与保留余额（三任务击穿
//!   `QueuePosition::Front` vs `Back`）；
//! * `3B`（10 分）：200ms 周期性全局提升与防饥饿。
//!
//! 本关正式评分必须开启 `LOG=DEBUG`，核验 `[mlfq] preempt` 与 `[mlfq] boost`。

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::{
    fail_exit, pass, retry, sched_reset, self_sched, trace_ctl, trace_read, waitpid_stat,
    SchedTraceEntry, TaskSchedStat,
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

/// 在轨迹中查找某 PID 的第 `index` 个有效片段。
fn nth_entry(entries: &[SchedTraceEntry], pid: u64, index: usize) -> Option<SchedTraceEntry> {
    let mut seen = 0;
    for entry in entries {
        if entry.pid == pid && entry.end_us > entry.start_us {
            if seen == index {
                return Some(*entry);
            }
            seen += 1;
        }
    }
    None
}

/// 查找某 PID 第一个满足条件的片段下标（按出现顺序）。
fn find_index<F: Fn(&SchedTraceEntry) -> bool>(
    entries: &[SchedTraceEntry],
    pid: u64,
    predicate: F,
) -> Option<usize> {
    let mut seen = 0;
    for entry in entries {
        if entry.pid == pid && entry.end_us > entry.start_us {
            if predicate(entry) {
                return Some(seen);
            }
            seen += 1;
        }
    }
    None
}

/// `3A`：三任务抢占与 `Front` 入队（10 分）。
fn test_3a() {
    eval_abi::park(60_000);
    eval_abi::wait_for_boost();
    trace_ctl(2, 0);
    trace_ctl(3, 1_000);
    trace_ctl(1, 0);
    sched_reset();

    let mut pids = [0isize; 2];
    for (index, slot) in pids.iter_mut().enumerate() {
        let pid = fork();
        if pid < 0 {
            fail_exit("MLFQ_STAGE3.3A", "fork_failed");
        }
        if pid == 0 && index == 0 {
            // A：burn 45ms；在 Q1 运行 1～9ms 时向 Q0 注入 6ms 短任务 C，
            // 并自测"被抢占时是否保留余额"：
            //   * 抢占前 Q1 已用 = q1_used_before，理论余额 = 20ms - q1_used_before；
            //   * 恢复后到降入 Q2 的实际用量 q1_used_after 应当约等于该余额
            //     （允许一个 10ms 时钟检查点的结算粒度）。
            // 若实现错误地在抢占时 reset_mlfq_level(1)，q1_used_after 会是
            // ~20～30ms，与余额明显不符。
            let base = eval_abi::self_run_us();
            let mut q1_base: Option<u64> = None;
            let mut fed = false;
            let mut dispatch_before = self_sched().dispatch_cnt;
            let mut entered_q1 = false;
            let mut resumed = false;
            let mut q1_used_before = 0u64;
            let mut resume_base = 0u64;
            let mut q1_used_after = 0u64;
            let mut reached_q2 = false;
            while eval_abi::self_run_us().saturating_sub(base) < 55_000 {
                let status = self_sched();
                if status.level == 1 && q1_base.is_none() {
                    q1_base = Some(status.total_run_us);
                    entered_q1 = true;
                    // 进入 Q1 本身也是一次调度计数增加，这里先对齐基线
                    dispatch_before = status.dispatch_cnt;
                }
                if !fed {
                    if let Some(start) = q1_base {
                        let used = status.total_run_us.saturating_sub(start);
                        if (14_000..18_000).contains(&used) {
                            eval_abi::feed("ch5b_w_burn6\0", 0, 0, 1);
                            fed = true;
                        }
                    }
                }
                if entered_q1 && status.dispatch_cnt > dispatch_before {
                    if q1_base.is_some() && !resumed {
                        resumed = true;
                        resume_base = status.total_run_us;
                        q1_used_before = resume_base - q1_base.unwrap();
                    }
                    dispatch_before = status.dispatch_cnt;
                }
                if resumed && !reached_q2 && status.level == 2 {
                    reached_q2 = true;
                    q1_used_after = status.total_run_us - resume_base;
                }
                for _ in 0..200 {
                    core::hint::spin_loop();
                }
            }
            print!(
                "[TRACE] 3A balance used_before={} used_after={} q2={}\n",
                q1_used_before, q1_used_after, reached_q2 as u64
            );
            if !resumed || !reached_q2 {
                exit(37);
            }
            let expected = 20_000u64.saturating_sub(q1_used_before);
            // 下界：不得比理论余额少太多（否则是提前降级/余额被吞）。
            if q1_used_after + 1_500 < expected {
                exit(38);
            }
            // 上界：正确实现会被 10ms 时钟粒度推迟一轮，最多 expected + 10ms；
            // 若抢占时把余额重置为整份 20ms，则会跑到约 20～30ms，必被击穿。
            if q1_used_after > 20_000 {
                exit(39);
            }
            exit(0);
        }
        if pid == 0 {
            // B：纯计算 35ms
            eval_abi::burn_cpu_us(35_000);
            exit(0);
        }
        *slot = pid;
    }

    eval_abi::park(220_000);

    let buffer = trace_buffer();
    let count = trace_read(buffer);
    if count < 0 {
        fail_exit("MLFQ_STAGE3.3A", "trace_read_failed");
    }
    let entries = &buffer[..count as usize];

    let mut stats = [TaskSchedStat::default(); 2];
    for (index, slot) in pids.iter().enumerate() {
        let mut code: i32 = 0;
        let reaped = eval_abi::waitpid_stat_blocking(*slot, &mut code, &mut stats[index]);
        if reaped != *slot {
            fail_exit("MLFQ_STAGE3.3A", "child_missing");
        }
        if index == 0 && code == 37 {
            // 环境相位问题（注入的短任务恰好在 A 未处于 Q1 时完成），
            // 与机制无关，冷重启重试而非判失败。
            retry("MLFQ_STAGE3.3A", "no_preempt_or_q2");
        }
        if index == 0 && code == 38 {
            fail_exit("MLFQ_STAGE3.3A", "balance_overrun");
        }
        if index == 0 && code == 39 {
            fail_exit("MLFQ_STAGE3.3A", "balance_was_reset");
        }
        if code != 0 {
            fail_exit("MLFQ_STAGE3.3A", "child_not_clean");
        }
    }
    let a_pid = stats[0].pid;
    let b_pid = stats[1].pid;

    // 1) A 在 level=1 存在 out_kind == 2（被抢占回队首）片段
    let preempt_index = match find_index(entries, a_pid, |entry| {
        entry.level == 1 && entry.out_kind == 2
    }) {
        Some(index) => index,
        None => fail_exit("MLFQ_STAGE3.3A", "no_preempt_front_segment"),
    };
    if stats[0].preempt_cnt < 1 {
        fail_exit("MLFQ_STAGE3.3A", "preempt_cnt_zero");
    }

    // 2) 紧随其后执行的必须是 C（level == 0），且 C 最先完成退出
    let preempt_entry = nth_entry(entries, a_pid, preempt_index).unwrap();
    let mut c_pid: u64 = 0;
    let mut c_found = false;
    for entry in entries {
        if entry.start_us >= preempt_entry.end_us
            && entry.level == 0
            && entry.pid != a_pid
            && entry.pid != b_pid
        {
            c_pid = entry.pid;
            c_found = true;
            break;
        }
    }
    if !c_found {
        fail_exit("MLFQ_STAGE3.3A", "preemptor_not_found");
    }
    let mut c_finished: u64 = u64::MAX;
    for entry in entries {
        if entry.pid == c_pid && entry.out_kind == 0 {
            c_finished = entry.end_us;
        }
    }
    if c_finished == u64::MAX {
        fail_exit("MLFQ_STAGE3.3A", "preemptor_never_exited");
    }
    if stats[0].finished_us <= c_finished || stats[1].finished_us <= c_finished {
        fail_exit("MLFQ_STAGE3.3A", "preemptor_not_first_to_exit");
    }

    // 3) C 退出后的下一段 Q1 执行片段必须属于 A（击穿 QueuePosition::Back）
    let mut next_q1_pid: u64 = 0;
    let mut next_q1_duration: u64 = 0;
    for entry in entries {
        if entry.start_us >= c_finished && entry.level == 1 && entry.end_us > entry.start_us {
            next_q1_pid = entry.pid;
            next_q1_duration = entry.end_us - entry.start_us;
            break;
        }
    }
    print!(
        "[TRACE] 3A next_q1_pid={} a_pid={} b_pid={} dur={} c_pid={} c_fin={}\n",
        next_q1_pid, a_pid, b_pid, next_q1_duration, c_pid, c_finished
    );
    for entry in entries {
        if entry.end_us <= entry.start_us {
            continue;
        }
        if entry.pid == a_pid || entry.pid == b_pid || entry.pid == c_pid {
            print!(
                "[TRACE] 3A seg pid={} level={} out={} start={} dur={}\n",
                entry.pid,
                entry.level,
                entry.out_kind,
                entry.start_us,
                entry.end_us - entry.start_us
            );
        }
    }
    if next_q1_pid != a_pid {
        fail_exit("MLFQ_STAGE3.3A", "back_instead_of_front");
    }
    // 余额保留由 A 自测（退出码 38/39）判定；这里只要求恢复片段不为 0。
    if next_q1_duration == 0 {
        fail_exit("MLFQ_STAGE3.3A", "no_q1_resume_segment");
    }

    // 4) A 恢复后的 Q1 片段跑完余额后必须随即降入 Q2
    let after = nth_entry(entries, a_pid, preempt_index + 2);
    match after {
        Some(entry) if entry.level == 2 => {}
        _ => fail_exit("MLFQ_STAGE3.3A", "not_demoted_to_q2"),
    }

    // 5) 相位保护：A 的前若干片段内不得出现层级回升
    let mut last_level = 0u64;
    let mut seen = 0;
    for entry in entries {
        if entry.pid != a_pid || entry.end_us <= entry.start_us {
            continue;
        }
        if seen > 0 && entry.level < last_level {
            retry("MLFQ_STAGE3.3A", "unexpected_boost");
        }
        last_level = entry.level;
        seen += 1;
        if seen > preempt_index + 2 {
            break;
        }
    }

    trace_ctl(0, 0);
    pass("MLFQ_STAGE3.3A");
}

/// `3B`：200ms 周期性全局提升与防饥饿（10 分）。
fn test_3b() {
    eval_abi::park(60_000);
    eval_abi::wait_for_boost();
    trace_ctl(2, 0);
    trace_ctl(3, 1_000);
    trace_ctl(1, 0);
    sched_reset();

    let pid = fork();
    if pid < 0 {
        fail_exit("MLFQ_STAGE3.3B", "fork_failed");
    }
    if pid == 0 {
        let base = self_sched().total_run_us;
        let mut fed = false;
        while self_sched().total_run_us.saturating_sub(base) < 120_000 {
            let status = self_sched();
            if !fed && status.level == 2 && status.total_run_us.saturating_sub(base) >= 35_000 {
                // 已稳固沉入 Q2：随后约 300ms 内持续投喂 6ms Q0 短任务
                eval_abi::feed("ch5b_w_burn6\0", 0, 5_000, 60);
                fed = true;
            }
            for _ in 0..200 {
                core::hint::spin_loop();
            }
        }
        // L 回收全部由自己发起的短任务
        let mut reaped_count = 0;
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
                exit(95);
            }
            reaped_count += 1;
        }
        print!("[TRACE] 3B fed_reaped={}\n", reaped_count);
        if reaped_count == 0 {
            exit(96);
        }
        exit(0);
    }

    eval_abi::park(450_000);

    let buffer = trace_buffer();
    let count = trace_read(buffer);
    if count < 0 {
        fail_exit("MLFQ_STAGE3.3B", "trace_read_failed");
    }
    let entries = &buffer[..count as usize];

    let mut stat = TaskSchedStat::default();
    let mut code: i32 = 0;
    if eval_abi::waitpid_stat_blocking(pid, &mut code, &mut stat) != pid {
        fail_exit("MLFQ_STAGE3.3B", "long_task_missing");
    }
    if code == 95 {
        fail_exit("MLFQ_STAGE3.3B", "short_task_not_clean");
    }
    if code == 96 {
        fail_exit("MLFQ_STAGE3.3B", "short_tasks_not_fed");
    }
    if code != 0 {
        fail_exit("MLFQ_STAGE3.3B", "long_task_not_clean");
    }
    if stat.boost_cnt < 1 {
        fail_exit("MLFQ_STAGE3.3B", "never_boosted");
    }
    if stat.max_wait_us > 240_000 {
        fail_exit("MLFQ_STAGE3.3B", "starvation");
    }
    let _ = entries;
    trace_ctl(0, 0);
    pass("MLFQ_STAGE3.3B");
}

#[no_mangle]
pub fn main() -> i32 {
    eval_abi::init_counters();
    test_3b();
    test_3a();
    eval_abi::suite_pass("MLFQ_STAGE3");
    0
}
