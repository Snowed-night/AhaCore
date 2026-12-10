//! Task management implementation
//! 处理任务的状态转换与调度切换。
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
mod alt_sched;
mod context;
mod id;
mod manager;
// [AhaCore-EVAL] 勿删：非 MLFQ 对照组（rr/stride）构建时 mlfq 模块不参与调度，
// 放宽其内部告警以保证 `#![deny(warnings)]` 下仍可编译。
#[cfg_attr(any(sched_algo_rr, sched_algo_stride), allow(warnings))]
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
#[cfg(not(any(sched_algo_rr, sched_algo_stride)))]
use mlfq::TIME_SLICE_US;
pub use processor::{charge_current, restart_accounting};
use switch::__switch;
pub use task::{TaskControlBlock, TaskStatus};

pub use context::TaskContext;
pub use id::{kstack_alloc, pid_alloc, KernelStack, PidHandle};
pub use manager::{add_task, ActiveBenchScheduler};
pub use processor::{
    current_task, current_trap_cx, current_user_token, run_tasks, schedule, take_current_task,
    Processor,
};

/// 当前任务主动让出 CPU，让调度器重新选择就绪任务。
pub fn suspend_current_and_run_next() {
    // [AhaCore-EVAL] 勿删
    if let Some(task) = current_task() {
        crate::eval::on_yield(task.getpid());
    }
    reschedule_current(RescheduleReason::Yield);
}

/// 触发调度检查的原因。
pub(crate) enum RescheduleReason {
    Timer,
    Yield,
}

/// 把任务按原层级放回就绪队列队尾（供 `eval::feed` 的 PARK 唤醒使用）。
pub(crate) fn requeue_back(task: Arc<TaskControlBlock>) {
    manager::requeue_task(task, false);
}

/// MLFQ 核心调度规则
/// 先处理配额和主动让出，再检查提升与抢占，最后决定是否切换。
pub(crate) fn reschedule_current(reason: RescheduleReason) {
    // 1. 用时结算，扣除当前任务本轮运行时间，判断配额是否耗尽
    let now = get_time_us();
    let exhausted = charge_current(now);

    #[cfg(not(any(sched_algo_rr, sched_algo_stride)))]
    {
        //2、时间配额耗尽：Q0 降到 Q1，Q1 降到 Q2，Q2 保持不变
        // 重置为所在层的时间配额
        if exhausted {
            let task = current_task().unwrap();
            let mut inner = task.inner_exclusive_access();
            let previous = inner.level;
            let level = (previous + 1).min(TIME_SLICE_US.len() - 1);
            inner.reset_mlfq_level(level);
            if level != previous {
                debug!(
                    "[mlfq] demote pid={} from={} to={}",
                    task.getpid(),
                    previous,
                    level
                );
            }
        }

        // 3、配额耗尽或主动让出重新入队
        let mut task_cx_ptr = if exhausted || matches!(reason, RescheduleReason::Yield) {
            // 当前任务已重新入队，用它的上下文指针Some(str)切回调度循环
            Some(requeue_current(false))
        } else {
            None
        };

        //4、周期性优先级提升
        let boosted = manager::boost_ready_tasks(now);

        //当前有任务运行
        if task_cx_ptr.is_none() {
            let task = current_task().unwrap();
            let (level, remaining_us) = {
                let inner = task.inner_exclusive_access();
                (inner.level, inner.remaining_us)
            };
            //周期性优先级提升。Q0：保留剩余配额，继续运行，Q1，Q2停止入Q0队尾
            if boosted && level > 0 {
                task.inner_exclusive_access().reset_mlfq_level(0);
                debug!("[mlfq] boost pid={} from={}", task.getpid(), level);
                task_cx_ptr = Some(requeue_current(false));
            }
            // 5、高优先级抢占， 保留原层级和剩余配额，放回原队列队首
            else if manager::has_higher_ready(level) {
                debug!(
                    "[mlfq] preempt pid={} level={} remaining_us={}",
                    task.getpid(),
                    level,
                    remaining_us
                );
                task_cx_ptr = Some(requeue_current(true));
            }
        }

        //6、上下文切换。Some(ptr)当前任务已从进程取出重新入队，需要重新调度，即需要切换上下文
        if let Some(task_cx_ptr) = task_cx_ptr {
            schedule(task_cx_ptr);
        } else {
            //当前任务仍在运行，无需切换
            restart_accounting();
        }
    }

    // 单队列 RR / Stride 对照组：10ms 配额耗尽或主动让出时回到队尾。
    #[cfg(any(sched_algo_rr, sched_algo_stride))]
    {
        if exhausted {
            if let Some(task) = current_task() {
                task.inner_exclusive_access().reset_mlfq_level(0);
            }
        }
        if exhausted || matches!(reason, RescheduleReason::Yield) {
            schedule(requeue_current(false));
        } else {
            restart_accounting();
        }
    }
}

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
    // [AhaCore-EVAL] 勿删：退出前必须先结算最后一段运行时间，
    // 否则不足一个时间片即结束的短任务 total_run_us 会被统计为 0。
    charge_current(get_time_us());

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
