//! 线程创建、退出结果回收与进程内同步对象。
use crate::sync::{Condvar, Mutex, MutexBlocking, MutexSpin, Semaphore};
use crate::task::{current_process, current_task, TaskStatus};
use alloc::sync::Arc;

/// thread create syscall
pub(crate) fn sys_thread_create(entry: usize, arg: usize) -> isize {
    current_process()
        .create_thread(entry, arg)
        .map_or(-1, |tid| tid as isize)
}

/// wait for a thread to exit and reclaim it
pub(crate) fn sys_waittid(tid: usize) -> isize {
    // A thread cannot wait for itself, and TID 0 belongs to the main thread.
    if tid == 0 || tid == current_task().unwrap().tid {
        return -1;
    }
    loop {
        let process = current_process();
        let mut inner = process.inner_exclusive_access();
        if inner.exiting.is_some() {
            return -1;
        }
        let Some(target) = inner.threads.get(&tid) else {
            return -1;
        };
        let code = {
            let state = target.inner_exclusive_access();
            (state.task_status == TaskStatus::Zombie).then_some(state.exit_code)
        };
        if let Some(code) = code {
            inner.threads.remove(&tid);
            return code as isize;
        }
        inner.wait_threads.register(tid);
        drop(inner);
        drop(process);
        crate::task::block_current_and_run_next();
    }
}

/// mutex create syscall
pub(crate) fn sys_mutex_create(blocking: bool) -> isize {
    let mutex: Arc<dyn Mutex> = if blocking {
        Arc::new(MutexBlocking::new())
    } else {
        Arc::new(MutexSpin::new())
    };
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let id = inner.mutex_list.len();
    inner.mutex_list.push(mutex);
    id as isize
}

fn mutex_at(id: usize) -> Option<Arc<dyn Mutex>> {
    current_process()
        .inner_exclusive_access()
        .mutex_list
        .get(id)
        .cloned()
}

/// mutex lock syscall
pub(crate) fn sys_mutex_lock(id: usize) -> isize {
    let Some(mutex) = mutex_at(id) else {
        return -1;
    };
    mutex.lock();
    0
}

/// mutex unlock syscall
pub(crate) fn sys_mutex_unlock(id: usize) -> isize {
    let Some(mutex) = mutex_at(id) else {
        return -1;
    };
    mutex.unlock();
    0
}

/// semaphore create syscall
pub(crate) fn sys_semaphore_create(count: usize) -> isize {
    if count > isize::MAX as usize {
        return -1;
    }
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let id = inner.semaphore_list.len();
    inner.semaphore_list.push(Arc::new(Semaphore::new(count)));
    id as isize
}

fn semaphore_at(id: usize) -> Option<Arc<Semaphore>> {
    current_process()
        .inner_exclusive_access()
        .semaphore_list
        .get(id)
        .cloned()
}

/// semaphore up syscall
pub(crate) fn sys_semaphore_up(id: usize) -> isize {
    let Some(sem) = semaphore_at(id) else {
        return -1;
    };
    sem.up();
    0
}

/// semaphore down syscall
pub(crate) fn sys_semaphore_down(id: usize) -> isize {
    let Some(sem) = semaphore_at(id) else {
        return -1;
    };
    sem.down();
    0
}

/// condvar create syscall
pub(crate) fn sys_condvar_create() -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let id = inner.condvar_list.len();
    inner.condvar_list.push(Arc::new(Condvar::new()));
    id as isize
}

fn condvar_at(id: usize) -> Option<Arc<Condvar>> {
    current_process()
        .inner_exclusive_access()
        .condvar_list
        .get(id)
        .cloned()
}

/// condvar signal syscall
pub(crate) fn sys_condvar_signal(id: usize) -> isize {
    let Some(cv) = condvar_at(id) else {
        return -1;
    };
    cv.signal();
    0
}

/// condvar wait syscall
pub(crate) fn sys_condvar_wait(id: usize, mutex: usize) -> isize {
    let (Some(cv), Some(mutex)) = (condvar_at(id), mutex_at(mutex)) else {
        return -1;
    };
    cv.wait(mutex);
    0
}
