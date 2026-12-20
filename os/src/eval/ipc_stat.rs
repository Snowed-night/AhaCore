//! IPC lifetime counters and resettable wake latency samples.

use super::TaskKey;
use crate::sync::UPSafeCell;
use alloc::collections::VecDeque;
use lazy_static::lazy_static;

const WAKE_CAPACITY: usize = 4096;

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct GlobalIpcMetrics {
    block_cnt: u64,
    wakeup_cnt: u64,
    wakeup_delay_total_us: u64,
    wakeup_delay_max_us: u64,
    wakeup_delay_samples: u64,
    pipe_read_calls: u64,
    pipe_write_calls: u64,
    pipe_read_bytes: u64,
    pipe_write_bytes: u64,
    shm_map_ok_cnt: u64,
    pipe_mode: u64,
    pipe_copy_mode: u64,
}

#[derive(Clone, Copy, Default)]
#[repr(C)]
pub(super) struct ThreadWaitStat {
    pid: u64,
    tid: u64,
    /// Actual switches into the thread.
    pub(super) dispatch_cnt: u64,
    /// Reschedules requested by the running thread.
    pub(super) yield_cnt: u64,
    /// Transitions from running to blocked.
    pub(super) block_cnt: u64,
    /// Transitions from blocked to ready.
    pub(super) wakeup_cnt: u64,
    /// CPU time, including the open segment for the running thread.
    pub(super) total_run_us: u64,
    /// Longest delay between a real wake and its first dispatch.
    pub(super) max_wakeup_delay_us: u64,
    /// Current or final MLFQ level.
    pub(super) final_level: u64,
    /// Whether the thread has exited.
    pub(super) exited: u64,
}

impl ThreadWaitStat {
    pub(super) fn new((pid, tid): TaskKey) -> Self {
        Self {
            pid: pid as u64,
            tid: tid as u64,
            ..Self::default()
        }
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
struct WakeSample {
    seq: u64,
    pid: u64,
    tid: u64,
    ready_us: u64,
    run_us: u64,
}

struct Window {
    epoch: u64,
    next_seq: u64,
    metrics: GlobalIpcMetrics,
    samples: VecDeque<WakeSample>,
    overflow: bool,
}

lazy_static! {
    static ref WINDOW: UPSafeCell<Window> = unsafe {
        UPSafeCell::new(Window {
            epoch: 0,
            next_seq: 0,
            metrics: GlobalIpcMetrics::default(),
            samples: VecDeque::new(),
            overflow: false,
        })
    };
}

pub(super) fn block() {
    WINDOW.exclusive_access().metrics.block_cnt += 1;
}

pub(super) fn wake() -> u64 {
    let mut window = WINDOW.exclusive_access();
    window.metrics.wakeup_cnt += 1;
    window.epoch
}

pub(super) fn dispatch((pid, tid): TaskKey, epoch: u64, ready_us: u64, run_us: u64) {
    let mut window = WINDOW.exclusive_access();
    if window.epoch != epoch {
        return;
    }
    let delay = run_us.saturating_sub(ready_us);
    window.metrics.wakeup_delay_total_us += delay;
    window.metrics.wakeup_delay_max_us = window.metrics.wakeup_delay_max_us.max(delay);
    window.metrics.wakeup_delay_samples += 1;
    if window.samples.len() == WAKE_CAPACITY {
        window.overflow = true;
    }
    if window.overflow {
        return;
    }
    let seq = window.next_seq;
    window.next_seq += 1;
    window.samples.push_back(WakeSample {
        seq,
        pid: pid as u64,
        tid: tid as u64,
        ready_us,
        run_us,
    });
}

/// Count pipe syscalls before transfer, including errors and zero-length transfers.
pub(crate) fn pipe_call(read: bool) {
    let mut window = WINDOW.exclusive_access();
    if read {
        window.metrics.pipe_read_calls += 1;
    } else {
        window.metrics.pipe_write_calls += 1;
    }
}

/// Count bytes successfully returned to the caller.
pub(crate) fn pipe_bytes(read: bool, result: isize) {
    if result <= 0 {
        return;
    }
    let mut window = WINDOW.exclusive_access();
    if read {
        window.metrics.pipe_read_bytes += result as u64;
    } else {
        window.metrics.pipe_write_bytes += result as u64;
    }
}

/// Count successful 480 calls.
pub(crate) fn shm_map_ok() {
    WINDOW.exclusive_access().metrics.shm_map_ok_cnt += 1;
}

pub(super) fn syscall(cmd: usize, arg1: usize, arg2: usize) -> isize {
    match (cmd, arg2) {
        (0, 0) => {
            let mut metrics = WINDOW.exclusive_access().metrics;
            metrics.pipe_mode = u64::from(!cfg!(pipe_mode = "poll"));
            metrics.pipe_copy_mode = u64::from(!cfg!(pipe_copy = "byte"));
            if super::copy_out(arg1, &metrics) {
                0
            } else {
                -1
            }
        }
        (1, 0) if arg1 == 0 => {
            let mut window = WINDOW.exclusive_access();
            window.epoch = window.epoch.wrapping_add(1);
            window.next_seq = 0;
            window.metrics = GlobalIpcMetrics::default();
            window.samples.clear();
            window.overflow = false;
            0
        }
        (2, 0) if arg1 != 0 => {
            let mut key = [0; 16];
            if !crate::mm::read_user_bytes(crate::task::current_user_token(), arg1, &mut key) {
                return -1;
            }
            let pid = usize::from_ne_bytes(key[..8].try_into().unwrap());
            let tid = usize::from_ne_bytes(key[8..].try_into().unwrap());
            let Some(stat) = super::sched_stat::thread_stat((pid, tid)) else {
                return -1;
            };
            if super::copy_out(arg1, &stat) {
                0
            } else {
                -1
            }
        }
        (3, 1..=WAKE_CAPACITY) => {
            let mut window = WINDOW.exclusive_access();
            if window.overflow
                || !super::writable_range(arg1, arg2 * core::mem::size_of::<WakeSample>())
            {
                return -1;
            }
            let count = arg2.min(window.samples.len());
            let samples = window.samples.make_contiguous();
            if !super::copy_slice_out(arg1, &samples[..count]) {
                return -1;
            }
            drop(window.samples.drain(..count));
            count as isize
        }
        _ => -1,
    }
}
