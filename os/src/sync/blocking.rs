//! 按 LearningOS ch8 的接口提供互斥锁、计数信号量和条件变量。
use super::UPSafeCell;
use crate::task::{
    block_current_and_run_next, current_is_exiting, suspend_current_and_run_next, WaitQueue,
};
use alloc::sync::Arc;

/// Mutex trait.
pub(crate) trait Mutex: Send + Sync {
    /// Lock the mutex.
    fn lock(&self);
    /// Unlock the mutex.
    fn unlock(&self);
}

/// Spin-like mutex that yields while waiting.
pub(crate) struct MutexSpin(UPSafeCell<bool>);

impl MutexSpin {
    pub(crate) fn new() -> Self {
        Self(unsafe { UPSafeCell::new(false) })
    }
}

impl Mutex for MutexSpin {
    fn lock(&self) {
        while !current_is_exiting() {
            let mut locked = self.0.exclusive_access();
            if !*locked {
                *locked = true;
                return;
            }
            drop(locked);
            suspend_current_and_run_next();
        }
    }
    fn unlock(&self) {
        *self.0.exclusive_access() = false;
    }
}

/// Blocking mutex.
pub(crate) struct MutexBlocking(UPSafeCell<(bool, WaitQueue)>);

impl MutexBlocking {
    pub(crate) fn new() -> Self {
        Self(unsafe { UPSafeCell::new((false, WaitQueue::new())) })
    }
}

impl Mutex for MutexBlocking {
    fn lock(&self) {
        while !current_is_exiting() {
            let mut inner = self.0.exclusive_access();
            if !inner.0 {
                inner.0 = true;
                return;
            }
            inner.1.register(0);
            drop(inner);
            block_current_and_run_next();
        }
    }
    fn unlock(&self) {
        let mut inner = self.0.exclusive_access();
        inner.0 = false;
        inner.1.wake_one();
    }
}

/// Counting semaphore.
pub(crate) struct Semaphore(UPSafeCell<(usize, WaitQueue)>);

impl Semaphore {
    pub(crate) fn new(count: usize) -> Self {
        Self(unsafe { UPSafeCell::new((count, WaitQueue::new())) })
    }
    /// Up operation of the semaphore.
    pub(crate) fn up(&self) {
        let mut inner = self.0.exclusive_access();
        inner.0 = inner.0.saturating_add(1);
        inner.1.wake_one();
    }
    /// Down operation of the semaphore.
    pub(crate) fn down(&self) {
        while !current_is_exiting() {
            let mut inner = self.0.exclusive_access();
            if inner.0 != 0 {
                inner.0 -= 1;
                return;
            }
            inner.1.register(0);
            drop(inner);
            block_current_and_run_next();
        }
    }
}

/// Condition variable.
pub(crate) struct Condvar(UPSafeCell<WaitQueue>);

impl Condvar {
    pub(crate) fn new() -> Self {
        Self(unsafe { UPSafeCell::new(WaitQueue::new()) })
    }
    /// Signal one task waiting on the condition variable.
    pub(crate) fn signal(&self) {
        self.0.exclusive_access().wake_one();
    }
    /// Wait for a signal, releasing the mutex while blocked.
    pub(crate) fn wait(&self, mutex: Arc<dyn Mutex>) {
        self.0.exclusive_access().register(0);
        mutex.unlock();
        block_current_and_run_next();
        mutex.lock();
    }
}
