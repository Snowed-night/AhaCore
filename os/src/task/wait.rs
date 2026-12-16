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

    /// 可中断等待提前返回时，撤销原队列中的登记。
    pub(crate) fn unregister_current(&mut self) {
        let current = Arc::downgrade(&current_task().unwrap());
        self.tasks.retain(|(_, t)| !Weak::ptr_eq(&current, t));
    }

    pub(crate) fn wake_one(&mut self) -> bool {
        self.wake_one_with(|_| {})
    }

    pub(crate) fn wake_one_with(&mut self, observe: impl FnOnce(&TaskControlBlock)) -> bool {
        while let Some((_, task)) = self.tasks.pop_front() {
            if let Some(task) = task.upgrade() {
                if task.inner_exclusive_access().task_status != TaskStatus::Blocked {
                    continue;
                }
                if crate::eval::io_driver::defer_wake(&task) {
                    return true;
                }
                if wakeup_task(Arc::clone(&task)) {
                    observe(&task);
                    return true;
                }
            }
        }
        false
    }

    /// 只唤醒可完成写入的队首候选，短写等待长度由写者登记。
    pub(crate) fn wake_fitting(&mut self, available: usize) {
        let mut i = 0;
        while i < self.tasks.len() {
            let (needed, task) = &self.tasks[i];
            let task = task
                .upgrade()
                .filter(|t| t.inner_exclusive_access().task_status == TaskStatus::Blocked);
            if let Some(task) = task {
                if *needed > available {
                    i += 1;
                    continue;
                }
                self.tasks.remove(i);
                wakeup_task(task);
                break;
            }
            self.tasks.remove(i);
        }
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
        self.wake_all_with(|_| {});
    }

    pub(crate) fn wake_all_with(&mut self, mut observe: impl FnMut(&TaskControlBlock)) {
        while self.wake_one_with(&mut observe) {}
    }
}
