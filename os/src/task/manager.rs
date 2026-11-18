//!Implementation of [`TaskManager`]
use super::TaskControlBlock;
use crate::sync::UPSafeCell;
use alloc::collections::VecDeque;
use alloc::sync::Arc;
use lazy_static::*;

const STRIDE_SCALE: u64 = 1 << 63;

///A array of `TaskControlBlock` that is thread-safe
pub struct TaskManager {
    ready_queue: VecDeque<Arc<TaskControlBlock>>,
    virtual_time: u64,
}

impl TaskManager {
    ///Creat an empty TaskManager
    pub fn new() -> Self {
        Self {
            ready_queue: VecDeque::new(),
            virtual_time: 0,
        }
    }
    fn add(&mut self, task: Arc<TaskControlBlock>) {
        task.inner_exclusive_access().stride_total = self.virtual_time;
        self.requeue(task);
    }

    fn requeue(&mut self, task: Arc<TaskControlBlock>) {
        self.ready_queue.push_back(task);
    }
    /// Take a process out of the ready queue
    pub fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        let (index, _) = self
            .ready_queue
            .iter()
            .enumerate()
            .min_by_key(|(_, task)| {
                let stride_total = task.inner_exclusive_access().stride_total;
                stride_total.wrapping_sub(self.virtual_time)
            })?;
        let task = self.ready_queue.remove(index)?;
        {
            let mut inner = task.inner_exclusive_access();
            self.virtual_time = inner.stride_total;
            let stride_increment = STRIDE_SCALE / inner.priority;
            inner.stride_total = inner.stride_total.wrapping_add(stride_increment);
        }
        Some(task)
    }
}

lazy_static! {
    /// TASK_MANAGER instance through lazy_static!
    pub static ref TASK_MANAGER: UPSafeCell<TaskManager> =
        unsafe { UPSafeCell::new(TaskManager::new()) };
}

/// Add process to ready queue
pub fn add_task(task: Arc<TaskControlBlock>) {
    //trace!("kernel: TaskManager::add_task");
    TASK_MANAGER.exclusive_access().add(task);
}

pub(super) fn requeue_task(task: Arc<TaskControlBlock>) {
    TASK_MANAGER.exclusive_access().requeue(task);
}

/// Take a process out of the ready queue
pub fn fetch_task() -> Option<Arc<TaskControlBlock>> {
    //trace!("kernel: TaskManager::fetch_task");
    TASK_MANAGER.exclusive_access().fetch()
}
