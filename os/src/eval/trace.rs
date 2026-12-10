//! 调度轨迹环形缓冲区（`411 cmd=6/7`）。

use crate::sync::UPSafeCell;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use lazy_static::*;

/// 环形缓冲区容量（条）。
pub const TRACE_CAPACITY: usize = 4096;

/// 单条调度轨迹记录。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct SchedTraceEntry {
    /// 运行任务 PID。
    pub pid: u64,
    /// 本运行片段所属层级（0/1/2）。
    pub level: u64,
    /// 切入运行的微秒时间戳。
    pub start_us: u64,
    /// 切出或退出的微秒时间戳。
    pub end_us: u64,
    /// 切出原因：0=退出，1=回队尾，2=回队首（被抢占）。
    pub out_kind: u64,
    /// 截止本片段结束时该任务累计总运行微秒数。
    pub cum_run_us: u64,
}

lazy_static! {
    /// 轨迹环形缓冲区。
    static ref RING: UPSafeCell<Vec<SchedTraceEntry>> =
        unsafe { UPSafeCell::new(Vec::with_capacity(TRACE_CAPACITY)) };
}

static ENABLED: AtomicBool = AtomicBool::new(false);
/// 最小记录片段时长（微秒），用于过滤 `user_shell` 高频 `yield` 产生的
/// 微秒级片段，避免 4096 条环形缓冲区被挤爆而丢失被测任务的早期片段。
static MIN_DURATION_US: AtomicU64 = AtomicU64::new(0);

/// 追加一条轨迹记录（超出容量时丢弃最旧的一条）。
pub fn push(entry: SchedTraceEntry) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    if entry.end_us.saturating_sub(entry.start_us)
        < MIN_DURATION_US.load(Ordering::Relaxed)
    {
        return;
    }
    let mut ring = RING.exclusive_access();
    if ring.len() == TRACE_CAPACITY {
        ring.remove(0);
    }
    ring.push(entry);
}

/// 轨迹开关：`0` 关闭，`1` 开启，`2` 清空缓冲区，`3` 设置最小片段时长（微秒）。
pub fn control(cmd: usize, arg: usize) {
    match cmd {
        0 => ENABLED.store(false, Ordering::Relaxed),
        1 => ENABLED.store(true, Ordering::Relaxed),
        2 => RING.exclusive_access().clear(),
        3 => MIN_DURATION_US.store(arg as u64, Ordering::Relaxed),
        _ => {}
    }
}

/// 拷出并消费环形缓冲区中的记录，返回实际写回条数。
pub fn read_out(ptr: usize, capacity: usize) -> isize {
    if ptr == 0 || capacity == 0 {
        return -1;
    }
    let entries: Vec<SchedTraceEntry> = {
        let mut ring = RING.exclusive_access();
        let take = ring.len().min(capacity);
        let taken: Vec<SchedTraceEntry> = ring.drain(..take).collect();
        taken
    };
    let count = entries.len();
    let Some(task) = crate::task::current_task() else {
        return -1;
    };
    let mut inner = task.inner_exclusive_access();
    for (index, entry) in entries.iter().enumerate() {
        let bytes = unsafe {
            core::slice::from_raw_parts(
                (entry as *const SchedTraceEntry) as *const u8,
                core::mem::size_of::<SchedTraceEntry>(),
            )
        };
        let addr = ptr + index * core::mem::size_of::<SchedTraceEntry>();
        if !inner.memory_set.copy_to_user(addr, bytes) {
            return -1;
        }
    }
    count as isize
}

/// 当前缓冲区中的记录条数（仅用于诊断）。
#[allow(dead_code)]
pub fn len() -> usize {
    RING.exclusive_access().len()
}
