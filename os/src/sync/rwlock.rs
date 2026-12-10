//! 单核可睡眠读写锁。等待时释放状态借用，排队写者阻止新读者抢占。
use super::UPSafeCell;
use crate::{
    eval::fs_trace,
    task::{block_current_and_run_next, WaitQueue},
};
use core::cell::UnsafeCell;

struct State {
    readers: usize,
    writer: bool,
    waiting_writers: usize,
    wait_read: WaitQueue,
    wait_write: WaitQueue,
}

pub(crate) struct SleepRwLock<T> {
    state: UPSafeCell<State>,
    value: UnsafeCell<T>,
}

// 状态按单核关中断规则更新，只有取得读写资格的线程能访问 value。
unsafe impl<T: Send + Sync> Sync for SleepRwLock<T> {}

struct Release<'a, T> {
    lock: &'a SleepRwLock<T>,
    write: bool,
}

impl<T> Drop for Release<'_, T> {
    fn drop(&mut self) {
        let mut state = self.lock.state.exclusive_access();
        if self.write {
            state.writer = false;
        } else {
            state.readers -= 1;
        }
        let id = self.lock as *const SleepRwLock<T> as usize;
        let readers = state.readers;
        let writer = state.writer;
        fs_trace::lock("release", id, self.write, readers, writer, None);
        if !writer && readers == 0 {
            if state.waiting_writers > 0 {
                state.wait_write.wake_one_with(|task| {
                    fs_trace::lock("wake", id, true, readers, writer, Some(task));
                });
            } else {
                state.wait_read.wake_all_with(|task| {
                    fs_trace::lock("wake", id, false, readers, writer, Some(task));
                });
            }
        }
    }
}

impl<T> SleepRwLock<T> {
    pub(crate) fn new(value: T) -> Self {
        Self {
            state: unsafe {
                UPSafeCell::new(State {
                    readers: 0,
                    writer: false,
                    waiting_writers: 0,
                    wait_read: WaitQueue::new(),
                    wait_write: WaitQueue::new(),
                })
            },
            value: UnsafeCell::new(value),
        }
    }

    pub(crate) fn read<R>(&self, f: impl FnOnce(&T) -> R) -> R {
        let id = self as *const SleepRwLock<T> as usize;
        loop {
            let mut state = self.state.exclusive_access();
            if !state.writer && state.waiting_writers == 0 {
                state.readers += 1;
                fs_trace::lock("acquire", id, false, state.readers, state.writer, None);
                break;
            }
            state.wait_read.register(0);
            fs_trace::lock("block", id, false, state.readers, state.writer, None);
            drop(state);
            block_current_and_run_next();
        }
        let _release = Release {
            lock: self,
            write: false,
        };
        f(unsafe { &*self.value.get() })
    }

    pub(crate) fn write<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        let id = self as *const SleepRwLock<T> as usize;
        self.state.exclusive_access().waiting_writers += 1;
        loop {
            let mut state = self.state.exclusive_access();
            if !state.writer && state.readers == 0 {
                state.waiting_writers -= 1;
                state.writer = true;
                fs_trace::lock("acquire", id, true, state.readers, state.writer, None);
                break;
            }
            state.wait_write.register(0);
            fs_trace::lock("block", id, true, state.readers, state.writer, None);
            drop(state);
            block_current_and_run_next();
        }
        let _release = Release {
            lock: self,
            write: true,
        };
        f(unsafe { &mut *self.value.get() })
    }
}
