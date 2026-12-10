//!Implementation of [`TaskManager`]
//! 提供任务入队和选取入口，按编译期 `SCHED_ALGO` 选择 rr / stride / mlfq。
use super::alt_sched::{RrScheduler, StrideScheduler};
#[cfg(not(any(sched_algo_rr, sched_algo_stride)))]
use super::mlfq::{MlfqScheduler, QueuePosition};
use super::TaskControlBlock;
use crate::eval::BenchScheduler;
use crate::sync::UPSafeCell;
use alloc::sync::Arc;
use lazy_static::*;

/// 就绪队列统一接口。
///
/// 三个调度器实现各自的入队/选队语义，`TaskManager` 只面向本接口编程，
/// 因此 `SCHED_ALGO` 编译期开关不会泄漏到 `eval` 或其他模块。
pub(super) trait ReadyQueue {
    /// 新建空的就绪队列。
    fn create() -> Self;
    /// 入队，`front=true` 表示放入队首（被高优先级抢占时使用）。
    fn push(&mut self, task: Arc<TaskControlBlock>, front: bool);
    /// 选出下一个应当运行的任务。
    fn pop(&mut self) -> Option<Arc<TaskControlBlock>>;
    /// 是否存在比 `level` 更高优先级的就绪任务。
    #[allow(dead_code)]
    fn higher_ready(&self, level: usize) -> bool {
        let _ = level;
        false
    }
    /// 周期性全局提升，返回本轮是否真的执行了提升。
    #[allow(dead_code)]
    fn boost_all(&mut self, now: usize) -> bool {
        let _ = now;
        false
    }
}

#[cfg(not(any(sched_algo_rr, sched_algo_stride)))]
impl ReadyQueue for MlfqScheduler {
    fn create() -> Self {
        MlfqScheduler::new()
    }
    fn push(&mut self, task: Arc<TaskControlBlock>, front: bool) {
        let position = if front {
            QueuePosition::Front
        } else {
            QueuePosition::Back
        };
        MlfqScheduler::enqueue(self, task, position);
    }
    fn pop(&mut self) -> Option<Arc<TaskControlBlock>> {
        MlfqScheduler::fetch(self)
    }
    fn higher_ready(&self, level: usize) -> bool {
        MlfqScheduler::has_higher_ready(self, level)
    }
    fn boost_all(&mut self, now: usize) -> bool {
        MlfqScheduler::boost(self, now)
    }
}

impl ReadyQueue for RrScheduler {
    fn create() -> Self {
        RrScheduler::new()
    }
    fn push(&mut self, task: Arc<TaskControlBlock>, front: bool) {
        RrScheduler::enqueue(self, task, front);
    }
    fn pop(&mut self) -> Option<Arc<TaskControlBlock>> {
        RrScheduler::fetch(self)
    }
}

impl ReadyQueue for StrideScheduler {
    fn create() -> Self {
        StrideScheduler::new()
    }
    fn push(&mut self, task: Arc<TaskControlBlock>, front: bool) {
        StrideScheduler::enqueue(self, task, front);
    }
    fn pop(&mut self) -> Option<Arc<TaskControlBlock>> {
        StrideScheduler::fetch(self)
    }
}

/// `SCHED_ALGO=mlfq` 生效。
#[cfg(sched_algo_mlfq)]
type ActiveQueue = MlfqScheduler;
/// `SCHED_ALGO=rr` 生效。
#[cfg(sched_algo_rr)]
type ActiveQueue = RrScheduler;
/// `SCHED_ALGO=stride` 生效。
#[cfg(sched_algo_stride)]
type ActiveQueue = StrideScheduler;
/// 未显式指定时，`lab1_answer` 默认使用 MLFQ。
#[cfg(not(any(sched_algo_mlfq, sched_algo_rr, sched_algo_stride)))]
type ActiveQueue = MlfqScheduler;

/// 任务管理器。
pub struct TaskManager {
    queue: ActiveQueue,
}

/// 读取任务当前层级（MLFQ 语义下为 0/1/2）。
fn level_of(task: &Arc<TaskControlBlock>) -> usize {
    task.inner_exclusive_access().level
}

impl TaskManager {
    ///Creat an empty TaskManager
    pub fn new() -> Self {
        Self {
            queue: ActiveQueue::create(),
        }
    }
    ///新任务加入队列，Q0队尾
    fn add(&mut self, task: Arc<TaskControlBlock>) {
        // [AhaCore-EVAL] 勿删
        crate::eval::on_add(task.getpid(), level_of(&task));
        self.queue.push(task, false);
    }
    /// 按任务层级和指定位置重新入队
    fn requeue(&mut self, task: Arc<TaskControlBlock>, front: bool) {
        // [AhaCore-EVAL] 勿删
        crate::eval::on_requeue(task.getpid(), level_of(&task), front);
        self.queue.push(task, front);
    }
    /// 从最高优先级的非空队列取出队首任务
    pub fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        // [AhaCore-EVAL] 勿删：以 rdinstret/rdcycle 统计正常调度路径的选队开销。
        let instret_start = crate::eval::read_instret();
        let cycle_start = crate::eval::read_cycle();
        let task = self.queue.pop();
        let instret = crate::eval::read_instret().saturating_sub(instret_start);
        let cycles = crate::eval::read_cycle().saturating_sub(cycle_start);
        match &task {
            Some(task) => crate::eval::on_fetch(task.getpid(), level_of(task), instret, cycles),
            None => crate::eval::on_fetch_miss(instret, cycles),
        }
        task
    }
    /// 是否存在比 `level` 更高优先级的就绪任务。
    #[allow(dead_code)]
    fn has_higher_ready(&self, level: usize) -> bool {
        self.queue.higher_ready(level)
    }
    /// 周期性全局提升。
    #[allow(dead_code)]
    fn boost(&mut self, now: usize) -> bool {
        self.queue.boost_all(now)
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

pub(super) fn requeue_task(task: Arc<TaskControlBlock>, front: bool) {
    TASK_MANAGER.exclusive_access().requeue(task, front);
}

#[allow(dead_code)]
pub(super) fn boost_ready_tasks(now: usize) -> bool {
    TASK_MANAGER.exclusive_access().boost(now)
}

#[allow(dead_code)]
pub(super) fn has_higher_ready(level: usize) -> bool {
    TASK_MANAGER.exclusive_access().has_higher_ready(level)
}

/// Take a process out of the ready queue
pub fn fetch_task() -> Option<Arc<TaskControlBlock>> {
    //trace!("kernel: TaskManager::fetch_task");
    TASK_MANAGER.exclusive_access().fetch()
}

/// 评测微基准使用的独立调度器实例（`411 cmd=2`）。
pub struct ActiveBenchScheduler(ActiveQueue);

impl BenchScheduler for ActiveBenchScheduler {
    fn new() -> Self {
        Self(ActiveQueue::create())
    }
    fn enqueue(&mut self, task: Arc<TaskControlBlock>) {
        self.0.push(task, false);
    }
    fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        self.0.pop()
    }
}
