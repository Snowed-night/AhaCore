//! 按截止时间唤醒睡眠线程。堆只保留弱引用。
use crate::sync::UPSafeCell;
use crate::task::{current_task, wakeup_task, TaskControlBlock};
use alloc::{
    collections::BinaryHeap,
    sync::{Arc, Weak},
};
use core::cmp::Ordering;
use lazy_static::lazy_static;

struct Sleep {
    deadline: usize,
    task: Weak<TaskControlBlock>,
}

impl PartialEq for Sleep {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline
    }
}
impl Eq for Sleep {}
impl PartialOrd for Sleep {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Sleep {
    fn cmp(&self, other: &Self) -> Ordering {
        other.deadline.cmp(&self.deadline)
    }
}

lazy_static! {
    static ref SLEEPERS: UPSafeCell<BinaryHeap<Sleep>> =
        unsafe { UPSafeCell::new(BinaryHeap::new()) };
}

pub(crate) fn sleep(ms: usize) {
    let deadline = super::get_time_ms().saturating_add(ms).saturating_mul(1000);
    sleep_until_us(deadline);
}

/// 共用休眠堆，只有国赛构建需要在调度时钟到期前唤醒。
pub(crate) fn sleep_until_us(deadline: usize) {
    SLEEPERS.exclusive_access().push(Sleep {
        deadline,
        task: Arc::downgrade(&current_task().unwrap()),
    });
    if cfg!(oscomp_runner) {
        arm_earlier();
    }
    crate::task::block_current_and_run_next();
    // 带超时的 futex 也可能先由等待队列唤醒。
    if cfg!(oscomp_runner) {
        let current = Arc::downgrade(&current_task().unwrap());
        SLEEPERS
            .exclusive_access()
            .retain(|entry| !Weak::ptr_eq(&entry.task, &current));
    }
}

pub(crate) fn wake_expired() {
    let now = super::get_time_us();
    let mut queue = SLEEPERS.exclusive_access();
    while queue.peek().is_some_and(|entry| entry.deadline <= now) {
        if let Some(task) = queue.pop().unwrap().task.upgrade() {
            wakeup_task(task);
        }
    }
}

// 较早的休眠唤醒不能推迟原有的调度时钟。
pub(crate) fn arm_earlier() {
    if let Some(first) = SLEEPERS.exclusive_access().peek() {
        let due = first
            .deadline
            .saturating_mul(crate::config::CLOCK_FREQ / 1_000_000);
        let tick = super::NEXT_TICK.load(core::sync::atomic::Ordering::Relaxed);
        if due < tick {
            crate::sbi::set_timer(due);
        }
    }
}
