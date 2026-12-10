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
mod processor;
mod switch;
#[allow(clippy::module_inception)]
mod task;

use crate::loader::get_app_data_by_name;
use alloc::sync::Arc;
use lazy_static::*;
pub use manager::{fetch_task, TaskManager};
use switch::__switch;
pub use task::{TaskControlBlock, TaskStatus};

pub use context::TaskContext;
pub use id::{kstack_alloc, pid_alloc, KernelStack, PidHandle};
pub use manager::{add_task, ActiveBenchScheduler};
pub use processor::{
    charge_current, current_task, current_trap_cx, current_user_token, restart_accounting,
    run_tasks, schedule, take_current_task, Processor,
};
/// Suspend the current 'Running' task and run the next task in task list.
pub fn suspend_current_and_run_next() {
    // [AhaCore-EVAL] 勿删：登记一次主动让出。
    if let Some(task) = current_task() {
        crate::eval::on_yield(task.getpid());
    }
    reschedule_current(RescheduleReason::Yield);
}

/// 触发调度检查的原因。
pub(crate) enum RescheduleReason {
    /// 时钟中断到了检查点。
    Timer,
    /// 当前任务主动让出。
    Yield,
}

/// 把任务按原层级放回就绪队列队尾（供 `eval::feed` 的 PARK 唤醒使用）。
pub(crate) fn requeue_back(task: Arc<TaskControlBlock>) {
    manager::requeue_task(task, false);
}

/// 调度检查：结算用时，决定是否切换。
///
/// 起始实现只有单队列，规则是"配额耗尽或主动让出 → 回队尾"。
/// 实现 MLFQ 时需要在这里补：配额耗尽降级、周期性提升、高优先级抢占
/// （抢占必须回**队首**并保留剩余配额）。
pub(crate) fn reschedule_current(reason: RescheduleReason) {
    // 1. 用时结算
    let now = crate::timer::get_time_us();
    let exhausted = charge_current(now);

    if exhausted {
        if let Some(task) = current_task() {
            task.inner_exclusive_access().reset_mlfq_level(0);
        }
    }
    // 2. 配额耗尽或主动让出：重新入队并切换
    if exhausted || matches!(reason, RescheduleReason::Yield) {
        schedule(requeue_current(false));
    } else {
        restart_accounting();
    }
}

/// 把当前任务按原层级重新入队，返回其上下文指针。
fn requeue_current(front: bool) -> *mut TaskContext {
    let task = take_current_task().unwrap();
    let task_cx_ptr = {
        let mut inner = task.inner_exclusive_access();
        inner.task_status = TaskStatus::Ready;
        &mut inner.task_cx as *mut TaskContext
    };
    manager::requeue_task(task, front);
    task_cx_ptr
}

/// pid of usertests app in make run TEST=1
pub const IDLE_PID: usize = 0;

/// Exit the current 'Running' task and run the next task in task list.
pub fn exit_current_and_run_next(exit_code: i32) {
    // [AhaCore-EVAL] 勿删：退出前必须结算最后一段运行时间，否则不足一个
    // 时间片即结束的短任务 total_run_us 会被统计为 0。
    charge_current(crate::timer::get_time_us());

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

    // [AhaCore-EVAL] 勿删：归档退出时刻与 TaskSchedStat，等待 410 读取。
    crate::eval::on_exit(pid, exit_code);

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
