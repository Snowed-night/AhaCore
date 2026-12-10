//! 备选就绪队列实现：单队列 FIFO 轮转（RR）与 Stride 步长调度。
//!
//! 两者都是上游 rCore 第五章的原生调度语义，**不包含任何 Lab 1 参考实现**，
//! 因此可以同时出现在 `lab1`（学生起点）与 `lab1_answer` 分支上，用于
//! `SCHED_ALGO=rr` / `SCHED_ALGO=stride` 对照组与 OJ 预编译基线二进制。

use super::TaskControlBlock;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::sync::Arc;

/// Stride 步长换算基数。
const STRIDE_SCALE: u64 = 1 << 63;

/// 单队列 FIFO 轮转。
///
/// 时间片长度由调用方的配额结算（`charge_current`）决定，本结构只负责
/// 严格的先进先出顺序。
pub(super) struct RrScheduler {
    /// 就绪队列。
    ready_queue: VecDeque<Arc<TaskControlBlock>>,
}

impl RrScheduler {
    /// 新建空队列。
    pub(super) fn new() -> Self {
        Self {
            ready_queue: VecDeque::new(),
        }
    }

    /// 入队，`front=true` 时放入队首。
    pub(super) fn enqueue(&mut self, task: Arc<TaskControlBlock>, front: bool) {
        if front {
            self.ready_queue.push_front(task);
        } else {
            self.ready_queue.push_back(task);
        }
    }

    /// 取出队首任务。
    pub(super) fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        self.ready_queue.pop_front()
    }
}

/// Stride 步长调度：每次取相对虚拟时间最小的任务，选队复杂度 `O(n)`。
///
/// 步长累计值保存在调度器侧（按 PID 索引），不写入 `TaskControlBlock`，
/// 以免污染学生需要修改的 TCB 字段。
pub(super) struct StrideScheduler {
    /// 就绪队列，元素为（任务, 入队时步长累计值）。
    ready_queue: VecDeque<(Arc<TaskControlBlock>, u64)>,
    /// 各任务最近一次结算后的步长累计值。
    strides: BTreeMap<usize, u64>,
    /// 当前调度位置。
    virtual_time: u64,
}

impl StrideScheduler {
    /// 新建空队列。
    pub(super) fn new() -> Self {
        Self {
            ready_queue: VecDeque::new(),
            strides: BTreeMap::new(),
            virtual_time: 0,
        }
    }

    /// 入队，`front=true` 时放入队首。
    ///
    /// 新任务从当前调度位置开始，避免从零追赶已运行的进程。
    pub(super) fn enqueue(&mut self, task: Arc<TaskControlBlock>, front: bool) {
        let pid = task.getpid();
        let stride = *self.strides.get(&pid).unwrap_or(&self.virtual_time);
        if front {
            self.ready_queue.push_front((task, stride));
        } else {
            self.ready_queue.push_back((task, stride));
        }
    }

    /// 选出相对调度位置最小的任务并推进其步长。
    pub(super) fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        let (index, _) = self
            .ready_queue
            .iter()
            .enumerate()
            .min_by_key(|(_, (_, stride))| stride.wrapping_sub(self.virtual_time))?;
        let (task, stride) = self.ready_queue.remove(index)?;
        self.virtual_time = stride;
        let priority = task.inner_exclusive_access().priority.max(1);
        let next = stride.wrapping_add(STRIDE_SCALE / priority);
        self.strides.insert(task.getpid(), next);
        Some(task)
    }
}
