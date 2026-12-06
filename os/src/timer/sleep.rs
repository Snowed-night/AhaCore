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
    SLEEPERS.exclusive_access().push(Sleep {
        deadline: super::get_time_ms().saturating_add(ms),
        task: Arc::downgrade(&current_task().unwrap()),
    });
    crate::task::block_current_and_run_next();
}

pub(crate) fn wake_expired() {
    let now = super::get_time_ms();
    let mut queue = SLEEPERS.exclusive_access();
    while queue.peek().is_some_and(|entry| entry.deadline <= now) {
        if let Some(task) = queue.pop().unwrap().task.upgrade() {
            wakeup_task(task);
        }
    }
}
