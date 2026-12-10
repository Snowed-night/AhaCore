//!Implementation of [`TaskManager`]
//! 提供任务入队和选取入口，由 MLFQ 管理就绪队列。
use super::mlfq::{MlfqScheduler, QueuePosition};
use super::TaskControlBlock;
use crate::eval::{self, sched_stat, thread_trace::{self, Event}};
use crate::timer::get_time_us;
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
    ///新任务加入队列，Q0队尾
    fn add(&mut self, task: Arc<TaskControlBlock>) {
        self.requeue(task, QueuePosition::Back);
    }
    /// 按任务层级和指定位置重新入队
    fn requeue(&mut self, task: Arc<TaskControlBlock>, position: QueuePosition) {
        self.mlfq.enqueue(task, position);
    }
    /// 从最高优先级的非空队列取出队首任务
    pub(super) fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        self.mlfq.fetch()
    }
}

lazy_static! {
    /// TASK_MANAGER instance through lazy_static!
    pub static ref TASK_MANAGER: UPSafeCell<TaskManager> =
        unsafe { UPSafeCell::new(TaskManager::new()) };
}

/// Add process to ready queue
pub(crate) fn add_task(task: Arc<TaskControlBlock>) {
    let now = get_time_us();
    let level = task.inner_exclusive_access().level;
    sched_stat::on_add(task.key(), level, now);
    enqueue(task, QueuePosition::Back, "new", now);
}

pub(super) fn enqueue(task: Arc<TaskControlBlock>, position: QueuePosition, reason: &'static str, now: usize) {
    {
        let inner = task.inner_exclusive_access();
        thread_trace::push(task.key(), now, Event::Enqueue {
            level: inner.level,
            remaining: inner.remaining_us,
            front: matches!(position, QueuePosition::Front),
            reason,
        });
    }
    TASK_MANAGER.exclusive_access().requeue(task, position);
}

pub(super) fn requeue_task(task: Arc<TaskControlBlock>, position: QueuePosition, reason: &'static str, now: usize) {
    let level = task.inner_exclusive_access().level;
    sched_stat::on_requeue(task.key(), level, matches!(position, QueuePosition::Front), now);
    enqueue(task, position, reason, now);
}

pub(crate) fn bench_fetch(n: usize, iters: usize) -> (u64, u64) {
    let task = Arc::clone(&super::INITPROC.inner_exclusive_access().threads[&0]);
    let mut manager = TaskManager::new();
    for _ in 0..n {
        manager.add(Arc::clone(&task));
    }
    let instret = eval::read_instret();
    let cycles = eval::read_cycle();
    for _ in 0..iters {
        manager.add(Arc::clone(&task));
        manager.fetch();
    }
    (eval::read_instret().saturating_sub(instret), eval::read_cycle().saturating_sub(cycles))
}

pub(crate) fn boost_ready_tasks(now: usize) -> bool {
    TASK_MANAGER.exclusive_access().mlfq.boost(now)
}

pub(crate) fn last_boost_us() -> usize {
    TASK_MANAGER.exclusive_access().mlfq.last_boost_us()
}

pub(super) fn has_higher_ready(level: usize) -> bool {
    TASK_MANAGER.exclusive_access().mlfq.has_higher_ready(level)
}

/// Take a process out of the ready queue
pub(crate) fn fetch_task() -> Option<Arc<TaskControlBlock>> {
    let instret = eval::read_instret();
    let cycles = eval::read_cycle();
    let task = TASK_MANAGER.exclusive_access().fetch();
    sched_stat::on_fetch(eval::read_instret().saturating_sub(instret), eval::read_cycle().saturating_sub(cycles));
    task
}
