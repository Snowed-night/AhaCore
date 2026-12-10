//!Implementation of [`TaskManager`]
//! 管理就绪队列，按累计步长选择进程。
//!
//! Lab 1 的起点是**单队列 Stride**：`level` 恒为 0，没有队列分级、没有周期性
//! 提升、没有高优先级抢占。评测基座（`crate::eval`）只通过下面几个入口做旁路
//! 观测，学生替换调度策略时保留这些 `[AhaCore-EVAL]` 标注的调用即可。
use super::TaskControlBlock;
use crate::eval::BenchScheduler;
use crate::sync::UPSafeCell;
use alloc::collections::VecDeque;
use alloc::sync::Arc;
use lazy_static::*;

const STRIDE_SCALE: u64 = 1 << 63;

/// Ready tasks and the current Stride scheduling position.
pub struct TaskManager {
    ready_queue: VecDeque<Arc<TaskControlBlock>>,
    virtual_time: u64,
}

/// 读取任务当前层级（起始实现只有单队列，恒为 0）。
fn level_of(task: &Arc<TaskControlBlock>) -> usize {
    task.inner_exclusive_access().level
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
        // [AhaCore-EVAL] 勿删：登记任务创建时刻与初始层级。
        crate::eval::on_add(task.getpid(), level_of(&task));
        // 新进程从当前调度位置开始，避免从零追赶已运行的进程。
        task.inner_exclusive_access().stride_total = self.virtual_time;
        self.push(task, false);
    }

    fn requeue(&mut self, task: Arc<TaskControlBlock>, front: bool) {
        // [AhaCore-EVAL] 勿删：登记回队层级与位置（队首/队尾）。
        crate::eval::on_requeue(task.getpid(), level_of(&task), front);
        // 时间片结束或 yield 后保留累计步长。
        self.push(task, front);
    }

    /// 入队，`front=true` 时插入队首（被抢占时使用）。
    fn push(&mut self, task: Arc<TaskControlBlock>, front: bool) {
        if front {
            self.ready_queue.push_front(task);
        } else {
            self.ready_queue.push_back(task);
        }
    }

    /// Take a process out of the ready queue
    pub fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        // [AhaCore-EVAL] 勿删：以 rdinstret/rdcycle 统计正常调度路径的选队开销。
        let instret_start = crate::eval::read_instret();
        let cycle_start = crate::eval::read_cycle();
        let task = self.pick();
        let instret = crate::eval::read_instret().saturating_sub(instret_start);
        let cycles = crate::eval::read_cycle().saturating_sub(cycle_start);
        match &task {
            Some(task) => crate::eval::on_fetch(task.getpid(), level_of(task), instret, cycles),
            None => crate::eval::on_fetch_miss(instret, cycles),
        }
        task
    }

    /// 选队主体：取累计步长最小者。
    fn pick(&mut self) -> Option<Arc<TaskControlBlock>> {
        let (index, _) = self
            .ready_queue
            .iter()
            .enumerate()
            .min_by_key(|(_, task)| {
                let stride_total = task.inner_exclusive_access().stride_total;
                // 按相对位置比较，累计值回绕后仍可排序。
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

pub(super) fn requeue_task(task: Arc<TaskControlBlock>, front: bool) {
    TASK_MANAGER.exclusive_access().requeue(task, front);
}

/// Take a process out of the ready queue
pub fn fetch_task() -> Option<Arc<TaskControlBlock>> {
    //trace!("kernel: TaskManager::fetch_task");
    TASK_MANAGER.exclusive_access().fetch()
}

/// 评测微基准使用的独立调度器实例（`411 cmd=2`）。
///
/// 必须与当前生效的调度器同构，否则 `P4` 的 `O(1)` 对比就失去意义。本分支
/// 起始实现为 Stride，因此这里同样按"遍历求最小步长"的代价选队。
pub struct ActiveBenchScheduler {
    queue: VecDeque<Arc<TaskControlBlock>>,
    virtual_time: u64,
}

impl BenchScheduler for ActiveBenchScheduler {
    fn new() -> Self {
        Self {
            queue: VecDeque::new(),
            virtual_time: 0,
        }
    }

    fn enqueue(&mut self, task: Arc<TaskControlBlock>) {
        self.queue.push_back(task);
    }

    fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        let (index, _) = self.queue.iter().enumerate().min_by_key(|(_, task)| {
            let stride_total = task.inner_exclusive_access().stride_total;
            stride_total.wrapping_sub(self.virtual_time)
        })?;
        let task = self.queue.remove(index)?;
        {
            let mut inner = task.inner_exclusive_access();
            self.virtual_time = inner.stride_total;
            let stride_increment = STRIDE_SCALE / inner.priority;
            inner.stride_total = inner.stride_total.wrapping_add(stride_increment);
        }
        Some(task)
    }
}
