//! 等待队列持有弱引用。条件检查、登记和挂起均在单核关中断期间执行。
use super::{current_task, wakeup_task, TaskControlBlock, TaskStatus};
use alloc::{
    collections::VecDeque,
    sync::{Arc, Weak},
};

#[derive(Default)]
pub(crate) struct WaitQueue {
    tasks: VecDeque<(usize, Weak<TaskControlBlock>)>,
}

impl WaitQueue {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn register(&mut self, key: usize) {
        self.tasks
            .push_back((key, Arc::downgrade(&current_task().unwrap())));
    }

    pub(crate) fn wake_one(&mut self) -> bool {
        while let Some((_, task)) = self.tasks.pop_front() {
            if let Some(task) = task.upgrade() {
                if wakeup_task(task) {
                    return true;
                }
            }
        }
        false
    }

    pub(crate) fn wake_matching(&mut self, key: usize) {
        self.tasks.retain(|(waiting, task)| {
            let Some(task) = task.upgrade() else {
                return false;
            };
            if task.inner_exclusive_access().task_status != TaskStatus::Blocked {
                return false;
            }
            if *waiting == key || *waiting == usize::MAX {
                wakeup_task(task);
                false
            } else {
                true
            }
        });
    }

    pub(crate) fn wake_all(&mut self) {
        while self.wake_one() {}
    }
}
