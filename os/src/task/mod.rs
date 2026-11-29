//! Task management implementation
//! 处理进程创建、让出 CPU 和退出时的状态转换。
//!
//! Everything about task management, like starting and switching tasks is
//! implemented here.
//!
//! A single global instance of [`TaskManager`] called `TASK_MANAGER` controls
//! all the tasks in the whole operating system.
//!
//! A single global instance of [`Processor`] called `PROCESSOR` monitors running
//! task(s) for each core.
//!
//! A single global instance of `PID_ALLOCATOR` allocates pid for user apps.
//!
//! Be careful when you see `__switch` ASM function in `switch.S`. Control flow around this function
//! might not be what you expect.
mod context;
mod id;
mod manager;
mod mlfq;
mod processor;
mod switch;
#[allow(clippy::module_inception)]
mod task;

use crate::loader::get_app_data_by_name;
use crate::timer::get_time_us;
use alloc::sync::Arc;
use lazy_static::*;
pub use manager::{fetch_task, TaskManager};
use mlfq::TIME_SLICE_US;
use processor::{charge_current, restart_accounting};
use switch::__switch;
pub use task::{TaskControlBlock, TaskStatus};

pub use context::TaskContext;
pub use id::{kstack_alloc, pid_alloc, KernelStack, PidHandle};
pub use manager::add_task;
pub use processor::{
    current_task, current_trap_cx, current_user_token, run_tasks, schedule, take_current_task,
    Processor,
};
/// 当前任务主动让出 CPU，让调度器重新选择就绪任务。
pub fn suspend_current_and_run_next() {
    reschedule_current(RescheduleReason::Yield);
}

/// 触发调度检查的原因。
pub(crate) enum RescheduleReason {
    Timer,
    Yield,
}

/// 先结算配额，再处理时间片到期或主动让出。
pub(crate) fn reschedule_current(reason: RescheduleReason) {
    let exhausted = charge_current(get_time_us());
    if !exhausted && matches!(reason, RescheduleReason::Timer) {
        restart_accounting();
        return;
    }

    let task = take_current_task().unwrap();
    let task_cx_ptr = {
        let mut inner = task.inner_exclusive_access();
        if exhausted {
            let previous = inner.level;
            inner.level = (previous + 1).min(TIME_SLICE_US.len() - 1);
            inner.remaining_us = TIME_SLICE_US[inner.level];
            if inner.level != previous {
                debug!(
                    "[mlfq] demote pid={} from={} to={}",
                    task.getpid(), previous, inner.level
                );
            }
        }
        // 主动让出时保留余额，同层轮转从队尾重新排队。
        inner.task_status = TaskStatus::Ready;
        &mut inner.task_cx as *mut TaskContext
    };
    manager::requeue_task(task);
    // 先结束可变借用，切回调度循环后它会再次借用任务状态。
    schedule(task_cx_ptr);
}

/// pid of usertests app in make run TEST=1
pub const IDLE_PID: usize = 0;

/// Exit the current 'Running' task and run the next task in task list.
pub fn exit_current_and_run_next(exit_code: i32) {
    // take from Processor
    let task = take_current_task().unwrap();

    let pid = task.getpid();
    if pid == IDLE_PID {
        println!(
            "[kernel] Idle process exit with exit_code {} ...",
            exit_code
        );
        panic!("All applications completed!");
    }

    // **** access current TCB exclusively
    let mut inner = task.inner_exclusive_access();
    // Change status to Zombie
    inner.task_status = TaskStatus::Zombie;
    // Record exit code
    inner.exit_code = exit_code;
    // do not move to its parent but under initproc

    // ++++++ access initproc TCB exclusively
    {
        let mut initproc_inner = INITPROC.inner_exclusive_access();
        for child in inner.children.iter() {
            child.inner_exclusive_access().parent = Some(Arc::downgrade(&INITPROC));
            initproc_inner.children.push(child.clone());
        }
    }
    // ++++++ release parent PCB

    inner.children.clear();
    // deallocate user space
    inner.memory_set.recycle_data_pages();
    drop(inner);
    // **** release current PCB
    // drop task manually to maintain rc correctly
    drop(task);
    // we do not have to save task context
    let mut _unused = TaskContext::zero_init();
    schedule(&mut _unused as *mut _);
}

lazy_static! {
    /// Creation of initial process
    ///
    /// the name "initproc" may be changed to any other app name like "usertests",
    /// but we have user_shell, so we don't need to change it.
    pub static ref INITPROC: Arc<TaskControlBlock> = Arc::new(TaskControlBlock::new(
        get_app_data_by_name("ch5b_initproc").unwrap()
    ));
}

///Add init process to the manager
pub fn add_initproc() {
    add_task(INITPROC.clone());
}
