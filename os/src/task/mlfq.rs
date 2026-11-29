//! 管理三级就绪队列，负责按层级入队和选择下一个任务。

use super::TaskControlBlock;
use alloc::{collections::VecDeque, sync::Arc};

/// Q0、Q1、Q2 的时间片和配额，单位为微秒。
pub(super) const TIME_SLICE_US: [usize; 3] = [10_000, 20_000, 40_000];

/// 任务在同层队列中的插入位置。
pub(super) enum QueuePosition {
    #[allow(dead_code)] // 第 3 关在跨级抢占时使用。
    Front,
    Back,
}

/// MLFQ 调度器。
pub(super) struct MlfqScheduler {
    // 下标越小，优先级越高。
    ready_queue: [VecDeque<Arc<TaskControlBlock>>; TIME_SLICE_US.len()],
}

impl MlfqScheduler {
    pub(super) fn new() -> Self {
        Self {
            ready_queue: core::array::from_fn(|_| VecDeque::new()),
        }
    }

    pub(super) fn enqueue(&mut self, task: Arc<TaskControlBlock>, position: QueuePosition) {
        let level = task.inner_exclusive_access().level;
        let queue = &mut self.ready_queue[level];
        match position {
            QueuePosition::Front => queue.push_front(task),
            QueuePosition::Back => queue.push_back(task),
        }
    }

    pub(super) fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        self.ready_queue.iter_mut().find_map(VecDeque::pop_front)
    }
}
