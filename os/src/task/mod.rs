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
mod context;
mod id;
mod linux_core;
mod manager;
mod mlfq;
mod processor;
mod process;
mod wait;
pub(crate) use process::ProcessControlBlock;
pub(crate) use wait::WaitQueue;
mod switch;
#[allow(clippy::module_inception)]
mod task;

use crate::eval::{io_driver, sched_stat, thread_trace::{self, Event}};
use crate::loader::get_app_data_by_name;
use crate::timer::get_time_us;
use alloc::sync::Arc;
use lazy_static::*;
use manager::fetch_task;
pub use manager::TaskManager;
pub(crate) use manager::{bench_fetch, boost_ready_tasks, last_boost_us};
pub(crate) use mlfq::BOOST_INTERVAL_US;
use mlfq::{QueuePosition, TIME_SLICE_US};
use processor::{charge_current, restart_accounting};
use switch::__switch;
pub(crate) use task::{TaskControlBlock, TaskStatus};

pub use context::TaskContext;
pub use id::{kstack_alloc, pid_alloc, KernelStack, PidHandle};
pub(crate) use manager::add_task;
pub(crate) use processor::{current_task, take_current_task,account_transition};
pub use processor::{
    current_trap_cx, current_user_token, run_tasks, schedule, Processor,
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

/// MLFQ 核心调度规则
/// 先处理配额和主动让出，再检查提升与抢占，最后决定是否切换。
pub(crate) fn reschedule_current(reason: RescheduleReason) {

    // 1. 用时结算，扣除当前任务本轮运行时间，判断配额是否耗尽
    let now = get_time_us();
    let exhausted = charge_current(now);
    let yielding = matches!(reason, RescheduleReason::Yield);
    if yielding {
        crate::eval::fs_trace::yielding();
        sched_stat::on_yield(current_task().unwrap().key());
    }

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
    let mut task_cx_ptr = if exhausted || yielding {
        // 当前任务已重新入队，用它的上下文指针Some(str)切回调度循环
        Some(requeue_current(
            QueuePosition::Back,
            if exhausted { "exhausted" } else { "yield" },
            now,
        ))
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
            task_cx_ptr = Some(requeue_current(QueuePosition::Back, "boost", now));
        }
        // 5、高优先级抢占， 保留原层级和剩余配额，放回原队列队首
        else if manager::has_higher_ready(level) {
            debug!(
                "[mlfq] preempt pid={} level={} remaining_us={}",
                task.getpid(),
                level,
                remaining_us
            );
            task_cx_ptr = Some(requeue_current(QueuePosition::Front, "preempt", now));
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

fn requeue_current(position: QueuePosition, reason: &'static str, now: usize) -> *mut TaskContext {
    let task = take_current_task().unwrap();
    let task_cx_ptr = {
        let mut inner = task.inner_exclusive_access();
        inner.task_status = TaskStatus::Ready;
        &mut inner.task_cx as *mut TaskContext
    };
    manager::requeue_task(task, position, reason, now);
    task_cx_ptr
}

/// 初始进程负责接管孤儿进程。
pub const IDLE_PID: usize = 0;

pub(crate) fn current_process() -> Arc<ProcessControlBlock> {
    current_task().unwrap().process.upgrade().unwrap()
}

pub(crate) fn current_is_exiting() -> bool {
    current_process().inner_exclusive_access().exiting.is_some()
}

/// 调用方已检查条件并登记等待者，且尚未重新开启 S 态中断。
pub(crate) fn block_current_and_run_next() {
    let now = get_time_us();
    let exhausted = charge_current(now);
    let task = take_current_task().unwrap();
    let cx = {
        let mut inner = task.inner_exclusive_access();
        if exhausted {
            let level = (inner.level + 1).min(TIME_SLICE_US.len() - 1);
            inner.reset_mlfq_level(level);
        }
        inner.task_status = TaskStatus::Blocked;
        inner.blocked_at = now;
        let key = task.key();
        sched_stat::on_block(key, inner.level, now);
        thread_trace::push(key, now, Event::Block {
            level: inner.level,
            remaining: inner.remaining_us,
        });
        &mut inner.task_cx as *mut TaskContext
    };
    io_driver::schedule_block(task.key(), task.active_syscall());
    // PCB 持有任务。睡眠栈无需保留一个任务强引用。
    drop(task);
    schedule(cx);
}

pub(crate) fn wakeup_task(task: Arc<TaskControlBlock>) -> bool {
    let now = get_time_us();
    {
        let mut inner = task.inner_exclusive_access();
        if inner.task_status != TaskStatus::Blocked {
            return false;
        }
        let last_boost_us = manager::last_boost_us();
        let level_before = inner.level;
        let remaining_before = inner.remaining_us;
        if inner.level > 0 && inner.blocked_at <= last_boost_us {
            inner.reset_mlfq_level(0);
        }
        inner.task_status = TaskStatus::Ready;
        let key = task.key();
        sched_stat::on_wake(key, inner.level, now);
        thread_trace::push(key, now, Event::Wake {
            level_before,
            level_after: inner.level,
            remaining_before,
            remaining_after: inner.remaining_us,
            blocked_at: inner.blocked_at,
            last_boost_us,
        });
    }
    io_driver::schedule_wake(task.key(), task.active_syscall());
    manager::enqueue(task, QueuePosition::Back, "wake", now);
    true
}

/// 将异常退出码和 Linux 默认动作的退出码转换为终止信号。
pub(crate) fn linux_term_signal(code: i32) -> i32 {
    match code {
        -2 => 11, // 地址错误
        -3 => 4,  // 非法指令
        _ => code.wrapping_neg() & 127,
    }
}

pub(crate) fn exit_current_and_run_next(exit_code: i32) -> ! {
    if current_process().inner_exclusive_access().linux_abi {
        let leader = current_task().unwrap().tid == 0;
        // 先保存信号现场，再清理用户线程和页表。写盘时当前任务仍可睡眠。
        if leader && exit_code < 0 && linux_core::dump(linux_term_signal(exit_code)) {
            current_process().inner_exclusive_access().core_dumped = true;
        }
        crate::syscall::linux_thread::clear_tid();
        if leader {
            crate::syscall::linux_mm::flush_all();
        }
    }
    let now = get_time_us();
    charge_current(now);
    let task = take_current_task().unwrap();
    let process = task.process.upgrade().unwrap();
    let pid = process.getpid();
    if pid == IDLE_PID && task.tid == 0 {
        if cfg!(oscomp_runner) && exit_code == 0 { crate::sbi::shutdown(); }
        panic!("All applications completed: {}", exit_code);
    }
    {
        let mut inner = task.inner_exclusive_access();
        inner.exit_code = exit_code;
        inner.task_status = TaskStatus::Zombie;
        let key = task.key();
        sched_stat::on_exit(key, inner.level, exit_code, now);
        thread_trace::push(key, now, Event::Exit {
            level: inner.level,
            remaining: inner.remaining_us,
        });
    }
    let mut inner = process.inner_exclusive_access();
    if task.tid == 0 {
        inner.exiting = Some(exit_code);
        inner.wait_children.wake_all();
        inner.wait_threads.wake_all();
        for sibling in inner.threads.values() {
            if sibling.tid != 0 {
                wakeup_task(Arc::clone(sibling));
            }
        }
    } else {
        inner.reclaim_thread_pages(task.tid);
        inner.wait_threads.wake_matching(task.tid);
    }
    let finished = inner.exiting.filter(|_| inner.running_threads() == 0);
    if let Some(code) = finished {
        inner.exit_code = Some(code);
        let parent = inner.parent.as_ref().and_then(|p| p.upgrade());
        let children = core::mem::take(&mut inner.children);
        let descriptors = core::mem::take(&mut inner.fd_table);
        inner.memory_set.recycle_data_pages();
        drop(inner);
        drop(descriptors);
        for child in children {
            INITPROC.attach_child(&child);
            if child.inner_exclusive_access().exit_code.is_some() {
                INITPROC.inner_exclusive_access().wait_children.wake_matching(child.getpid());
            }
        }
        if let Some(parent) = parent {
            let mut parent=parent.inner_exclusive_access();
            if parent.linux_abi {parent.pending|=1u64<<16;}
            parent.wait_children.wake_matching(pid);
        }
    } else {
        drop(inner);
    }
    drop(process);
    // 线程结束后切回调度栈，父进程随后才能回收其栈。
    drop(task);
    let mut unused = TaskContext::zero_init();
    schedule(&mut unused);
    unreachable!()
}

lazy_static! {
    static ref INITPROC: Arc<ProcessControlBlock> =
        ProcessControlBlock::new(get_app_data_by_name(if cfg!(oscomp_runner) { "contest_runner" } else { "ch5b_initproc" }).unwrap());
}

pub(crate) fn add_initproc() {
    INITPROC.start();
}
