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
    fail_exit, pass, sched_reset, self_sched, trace_ctl, trace_read, waitpid_stat,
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
fn test_3a() -> Result<(), &'static str> {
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
            return Err("fork_failed");
        }
        if pid == 0 && index == 0 {
            // A：持续计算 55ms。在 Q1 已用 5～12ms 时向 Q0 注入 6ms 短任务 C，
            // 制造一次"低层任务被更高优先级抢占"。余额是否保留由父进程用内核
            // 轨迹判定（`[mlfq] preempt ... remaining_us` + 恢复片段时长），
            // 子进程只负责把 C 投喂出去，不做相位敏感的墙钟自测。
            let base = eval_abi::self_run_us();
            let mut q1_base: Option<u64> = None;
            let mut fed = false;
            while eval_abi::self_run_us().saturating_sub(base) < 55_000 {
                let status = self_sched();
                if status.level == 1 && q1_base.is_none() {
                    q1_base = Some(status.total_run_us);
                }
                if !fed {
                    if let Some(start) = q1_base {
                        let used = status.total_run_us.saturating_sub(start);
                        // 窗口取 5～12ms：采样粒度再粗也不会整段跳过，
                        // 且此时余额仍有 8ms 以上，足以观察"恢复后继续跑余额"。
                        if (5_000..12_000).contains(&used) {
                            eval_abi::feed("ch5b_w_burn6\0", 0, 0, 1);
                            fed = true;
                        }
                    }
                }
                for _ in 0..200 {
                    core::hint::spin_loop();
                }
            }
            print!("[TRACE] 3A child fed={}\n", fed as u64);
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
        return Err("trace_read_failed");
    }
    let entries = &buffer[..count as usize];

    let mut stats = [TaskSchedStat::default(); 2];
    for (index, slot) in pids.iter().enumerate() {
        let mut code: i32 = 0;
        let reaped = eval_abi::waitpid_stat_blocking(*slot, &mut code, &mut stats[index]);
        if reaped != *slot {
            return Err("child_missing");
        }
        if code != 0 {
            return Err("child_not_clean");
        }
    }
    let a_pid = stats[0].pid;
    let b_pid = stats[1].pid;

    // 1) A 在 level=1 存在 out_kind == 2（被抢占回队首）片段
    let preempt_index = match find_index(entries, a_pid, |entry| {
        entry.level == 1 && entry.out_kind == 2
    }) {
        Some(index) => index,
        None => return Err("no_preempt_front_segment"),
    };
    if stats[0].preempt_cnt < 1 {
        return Err("preempt_cnt_zero");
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
        return Err("preemptor_not_found");
    }
    let mut c_finished: u64 = u64::MAX;
    for entry in entries {
        if entry.pid == c_pid && entry.out_kind == 0 {
            c_finished = entry.end_us;
        }
    }
    if c_finished == u64::MAX {
        return Err("preemptor_never_exited");
    }
    if stats[0].finished_us <= c_finished || stats[1].finished_us <= c_finished {
        return Err("preemptor_not_first_to_exit");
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
        return Err("back_instead_of_front");
    }
    // 余额保留由 A 自测（退出码 38/39）判定；这里只要求恢复片段不为 0。
    if next_q1_duration == 0 {
        return Err("no_q1_resume_segment");
    }

    // 3.5) 余额健全性：A 在 Q1 的全部片段总时长应接近一份 20ms 配额
    //      （允许一个 10ms 时钟检查点的结算粒度 + 2ms 采样余量）。
    //      若实现错误地在抢占时把配额重置为整份，总时长会接近 40ms。
    let mut q1_total = 0u64;
    for entry in entries {
        if entry.pid == a_pid && entry.level == 1 && entry.end_us > entry.start_us {
            q1_total += entry.end_us - entry.start_us;
        }
    }
    if q1_total > 33_000 {
        return Err("balance_was_reset");
    }
    if q1_total < 16_000 {
        return Err("q1_underused");
    }

    // 4) A 恢复后的 Q1 片段跑完余额后必须随即降入 Q2
    let after = nth_entry(entries, a_pid, preempt_index + 2);
    match after {
        Some(entry) if entry.level == 2 => {}
        _ => return Err("not_demoted_to_q2"),
    }

    // 5) 相位保护：A 的前若干片段内不得出现层级回升
    let mut last_level = 0u64;
    let mut seen = 0;
    for entry in entries {
        if entry.pid != a_pid || entry.end_us <= entry.start_us {
            continue;
        }
        if seen > 0 && entry.level < last_level {
            return Err("unexpected_boost");
        }
        last_level = entry.level;
        seen += 1;
        if seen > preempt_index + 2 {
            break;
        }
    }

    trace_ctl(0, 0);
    Ok(())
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
    // 3A 采用软失败：抢占/余额不成立时也要让 3B 独立报告。
    match test_3a() {
        Ok(()) => eval_abi::pass("MLFQ_STAGE3.3A"),
        Err(reason) => eval_abi::fail_soft("MLFQ_STAGE3.3A", reason),
    }
    test_3b();
    eval_abi::suite_pass("MLFQ_STAGE3");
    0
}
