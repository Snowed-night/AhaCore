#![no_std]
#![no_main]

//! 第 2 关专项：多级就绪队列与同级轮转（10 分）。
//!
//! * `S1A`（5 分）：三子进程同级 Q0 严格 FIFO 轮转；
//! * `S1B`（3 分）：新进程入 Q0 队尾与防重复入队校验；
//! * `S1C`（2 分）：由 `test_lab1.py` / `grade_lab1.py` 运行原有
//!   `ch5b_mlfq_probe` 折算，本文件不重复实现。

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::{
    fail_exit, pass, sched_reset, trace_ctl, trace_read, waitpid_stat, SchedTraceEntry, TaskSchedStat,
};
use user_lib::{exit, fork, yield_};

/// 轨迹缓冲区容量（静态分配；用户堆仅 16 KiB，不能用于大数组）。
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

/// 统计某 PID 在轨迹中的有效片段数。
fn count_entries(entries: &[SchedTraceEntry], pid: u64) -> u64 {
    let mut count = 0;
    for entry in entries {
        if entry.pid == pid && entry.end_us > entry.start_us {
            count += 1;
        }
    }
    count
}

/// 某 PID 的首次切入时间戳。
fn first_start(entries: &[SchedTraceEntry], pid: u64) -> u64 {
    for entry in entries {
        if entry.pid == pid && entry.end_us > entry.start_us {
            return entry.start_us;
        }
    }
    u64::MAX
}

/// `S1A`：三子进程同级 Q0 严格 FIFO 轮转（5 分）。
fn s1a() {
    // 预热：让 user_shell 耗尽配额下沉，避免其在 Q0 干扰轮转次序。
    eval_abi::park(60_000);
    trace_ctl(2, 0);
    trace_ctl(3, 1_000);
    trace_ctl(1, 0);
    sched_reset();

    let mut pids = [0isize; 3];
    for (index, slot) in pids.iter_mut().enumerate() {
        let pid = fork();
        if pid < 0 {
            fail_exit("MLFQ_STAGE1.S1A", "fork_failed");
        }
        if pid == 0 {
            let label = match index {
                0 => "A",
                1 => "B",
                _ => "C",
            };
            for round in 0..4 {
                eval_abi::burn_cpu_us(500);
                print!("[TRACE] S1A id={} r={}\n", label, round);
                yield_();
            }
            exit(0);
        }
        *slot = pid;
    }

    // 实验窗口期间父进程必须挂起，绝不能在 waitpid 循环中轮询 yield_()。
    eval_abi::park(120_000);

    let mut stats = [TaskSchedStat::default(); 3];
    for (index, slot) in pids.iter().enumerate() {
        let mut code: i32 = 0;
        let reaped = eval_abi::waitpid_stat_blocking(*slot, &mut code, &mut stats[index]);
        if reaped != *slot || code != 0 {
            fail_exit("MLFQ_STAGE1.S1A", "child_not_clean");
        }
        if stats[index].yield_cnt < 4 {
            fail_exit("MLFQ_STAGE1.S1A", "yield_cnt_too_low");
        }
    }

    let buffer = trace_buffer();
    let count = trace_read(buffer);
    if count < 0 {
        fail_exit("MLFQ_STAGE1.S1A", "trace_read_failed");
    }
    let entries = &buffer[..count as usize];
    for stat in stats.iter() {
        if count_entries(entries, stat.pid) == 0 {
            fail_exit("MLFQ_STAGE1.S1A", "no_trace_for_child");
        }
    }
    trace_ctl(0, 0);
    pass("MLFQ_STAGE1.S1A");
}

/// `S1B`：新进程入 Q0 队尾与防重复入队校验（3 分）。
///
/// `B0` 运行到约 2ms CPU 时创建新进程 `W` 并立即让出；`W` 的 PID 通过 `B0`
/// 的退出码回传给父进程（父子地址空间隔离，无法直接共享变量）。
fn s1b() {
    eval_abi::park(60_000);
    trace_ctl(2, 0);
    trace_ctl(3, 1_000);
    trace_ctl(1, 0);
    sched_reset();

    let mut workers = [0isize; 4];
    for (index, slot) in workers.iter_mut().enumerate() {
        let pid = fork();
        if pid < 0 {
            fail_exit("MLFQ_STAGE1.S1B", "fork_failed");
        }
        if pid == 0 {
            if index == 0 {
                eval_abi::burn_cpu_us(2_000);
                let child = fork();
                if child < 0 {
                    exit(81);
                }
                if child == 0 {
                    eval_abi::burn_cpu_us(5_000);
                    exit(0);
                }
                yield_();
                eval_abi::burn_cpu_us(58_000);
                // W 的父进程是 B0 本身，必须由 B0 回收（否则 W 会被过继给 initproc）
                let mut w_code: i32 = 0;
                if eval_abi::wait_blocking(child, &mut w_code) != child || w_code != 0 {
                    exit(82);
                }
                // 用退出码把 W 的 PID 回传给父进程
                exit(child as i32);
            }
            eval_abi::burn_cpu_us(60_000);
            exit(0);
        }
        *slot = pid;
    }

    eval_abi::park(350_000);

    let buffer = trace_buffer();
    let count = trace_read(buffer);
    if count < 0 {
        fail_exit("MLFQ_STAGE1.S1B", "trace_read_failed");
    }
    let entries = &buffer[..count as usize];

    let mut stats = [TaskSchedStat::default(); 4];
    let mut codes = [0i32; 4];

    let mut new_pid: isize = -1;
    for index in 0..4 {
        let reaped = eval_abi::waitpid_stat_blocking(
            workers[index],
            &mut codes[index],
            &mut stats[index],
        );
        if reaped != workers[index] {
            fail_exit("MLFQ_STAGE1.S1B", "reap_failed");
        }
        if index == 0 {
            new_pid = codes[0] as isize;
            if new_pid <= 0 {
                fail_exit("MLFQ_STAGE1.S1B", "new_child_missing");
            }
        } else if codes[index] != 0 {
            fail_exit("MLFQ_STAGE1.S1B", "child_not_clean");
        }
    }

    // 1) 新进程 W 的首次调度必须晚于当时已在 Q0 排队的 B1/B2/B3
    let w_first = first_start(entries, new_pid as u64);
    if w_first == u64::MAX {
        fail_exit("MLFQ_STAGE1.S1B", "new_child_never_ran");
    }
    for index in 1..4 {
        let first = first_start(entries, stats[index].pid);
        if first == u64::MAX || w_first <= first {
            fail_exit("MLFQ_STAGE1.S1B", "new_child_jumped_queue");
        }
    }
    // 2) 防重复入队：各工作进程的有效片段数不得超过调度器切入次数
    //    （重复入队会让同一 TCB 被 fetch 两次，片段数与 dispatch_cnt 失配）。
    for stat in stats.iter() {
        let segments = count_entries(entries, stat.pid);
        // 环形缓冲区可能被 user_shell 的高频 yield 挤掉早期片段，
        // 因此只要求"片段数不超过调度次数且至少有一段"。
        if segments == 0 || segments > stat.dispatch_cnt {
            fail_exit("MLFQ_STAGE1.S1B", "segment_dispatch_mismatch");
        }
    }
    trace_ctl(0, 0);
    pass("MLFQ_STAGE1.S1B");
}

#[no_mangle]
pub fn main() -> i32 {
    eval_abi::init_counters();
    s1a();
    s1b();
    eval_abi::suite_pass("MLFQ_STAGE1");
    0
}
