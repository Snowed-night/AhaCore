//!Implementation of [`TaskManager`]
//! 提供任务入队和选取入口，由 MLFQ 管理就绪队列。
use super::mlfq::{MlfqScheduler, QueuePosition};
use super::TaskControlBlock;
use crate::sync::UPSafeCell;
use alloc::sync::Arc;
use lazy_static::*;

/// 任务管理器。
pub struct TaskManager {
    mlfq: MlfqScheduler,
}

impl TaskManager {
    ///Creat an empty TaskManager
    pub fn new() -> Self {
        Self {
            mlfq: MlfqScheduler::new(),
        }
    }
    fn add(&mut self, task: Arc<TaskControlBlock>) {
        // 新进程在创建时已设置为 Q0。
        self.requeue(task);
    }

    fn requeue(&mut self, task: Arc<TaskControlBlock>) {
        self.mlfq.enqueue(task, QueuePosition::Back);
    }
    /// Take a process out of the ready queue
    pub fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        self.mlfq.fetch()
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
