//! 仅在 I/O 写后读验收中编入。三个信号量由 ch5b_fs_read_after_write 创建。
use crate::task::{current_task, suspend_current_and_run_next};

fn rendezvous(tid: usize, notify: usize, resume: usize) {
    let Some(task) = current_task().filter(|task| task.tid == tid) else { return; };
    let process = task.process.upgrade().unwrap();
    let inner = process.inner_exclusive_access();
    let semaphores = &inner.semaphore_list;
    if semaphores.len() != 3 { return; }
    let notify = semaphores[notify].clone();
    let resume = semaphores[resume].clone();
    drop(inner);
    notify.up();
    resume.down();
}

pub(crate) fn transaction_yield() {
    // 写线程已经准备好事务，等旧读请求完成后再继续提交。
    rendezvous(1, 0, 1);
    suspend_current_and_run_next();
}

pub(crate) fn old_read_completed() {
    // 旧读线程暂不领取结果，让写线程先提交，再让主线程读取同一文件。
    rendezvous(2, 1, 2);
}
