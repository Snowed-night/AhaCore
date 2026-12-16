//!Implementation of [`Processor`] and Intersection of control flow
//! 保存当前任务的上下文和计费起点，负责切入任务和结算用时。
//!
//! Here, the continuous operation of user apps in CPU is maintained,
//! the current running state of CPU is recorded,
//! and the replacement and transfer of control flow of different applications are executed.

use super::__switch;
use super::{fetch_task, TaskStatus};
use super::{TaskContext, TaskControlBlock};
use crate::eval::{
    self, sched_stat,
    thread_trace::{self, Event},
};
use crate::sync::UPSafeCell;
use crate::timer::get_time_us;
use crate::trap::TrapContext;
use alloc::sync::Arc;
use lazy_static::*;

/// Processor management structure
pub struct Processor {
    ///The task currently executing on the current processor
    current: Option<Arc<TaskControlBlock>>,

    ///The basic control flow of each core, helping to select and switch process
    idle_task_cx: TaskContext,

    // 记录当前任务计费起点，用于计算本轮消耗时间。
    run_started_us: Option<usize>,
    cpu_start: usize,
}

impl Processor {
    ///Create an empty Processor
    pub fn new() -> Self {
        Self {
            current: None,
            idle_task_cx: TaskContext::zero_init(),
            run_started_us: None,
            cpu_start: 0,
        }
    }

    ///Get mutable reference to `idle_task_cx`
    fn get_idle_task_cx_ptr(&mut self) -> *mut TaskContext {
        &mut self.idle_task_cx as *mut _
    }

    ///Get current task in moving semanteme
    fn take_current(&mut self) -> Option<Arc<TaskControlBlock>> {
        self.run_started_us = None;
        self.current.take()
    }

    ///Get current task in cloning semanteme
    fn current(&self) -> Option<Arc<TaskControlBlock>> {
        self.current.as_ref().map(Arc::clone)
    }
}

lazy_static! {
    pub static ref PROCESSOR: UPSafeCell<Processor> = unsafe { UPSafeCell::new(Processor::new()) };
}

///The main part of process execution and scheduling
///Loop `fetch_task` to get the process that needs to run, and switch the process through `__switch`
pub fn run_tasks() {
    loop {
        eval::io_driver::scheduler_poll();
        if riscv::register::sip::read().sext() {
            crate::trap::service_block_irq();
        }
        crate::timer::wake_expired();
        eval::poll_due(get_time_us());
        let mut processor = PROCESSOR.exclusive_access();
        if let Some(task) = fetch_task() {
            let idle_task_cx_ptr = processor.get_idle_task_cx_ptr();
            // access coming task TCB exclusively
            let mut task_inner = task.inner_exclusive_access();
            let next_task_cx_ptr = &task_inner.task_cx as *const TaskContext;
            task_inner.task_status = TaskStatus::Running;
            let now = get_time_us();
            let key = task.key();
            sched_stat::on_dispatch(key, task_inner.level, now);
            thread_trace::push(
                key,
                now,
                Event::Dispatch {
                    level: task_inner.level,
                    remaining: task_inner.remaining_us,
                },
            );
            // release coming task_inner manually
            drop(task_inner);
            // release coming task TCB manually
            processor.cpu_start = now;
            processor.current = Some(task);
            processor.run_started_us = Some(now);
            // release processor manually
            drop(processor);
            unsafe {
                __switch(idle_task_cx_ptr, next_task_cx_ptr);
            }
        } else {
            drop(processor);
            // 仅在调度栈空闲时开启 S 态中断。
            unsafe {
                core::arch::asm!("csrsi sstatus, 2", "wfi", "csrci sstatus, 2");
            }
        }
    }
}

/// Get current task through take, leaving a None in its place
pub(crate) fn take_current_task() -> Option<Arc<TaskControlBlock>> {
    PROCESSOR.exclusive_access().take_current()
}

/// Get a copy of the current task
pub(crate) fn current_task() -> Option<Arc<TaskControlBlock>> {
    PROCESSOR.exclusive_access().current()
}

/// 扣除当前任务本轮用时，返回配额是否耗尽。
pub(super) fn charge_current(now: usize) -> bool {
    let mut processor = PROCESSOR.exclusive_access();
    let Some(started) = processor.run_started_us.take() else {
        return false;
    };
    let Some(task) = processor.current.as_ref() else {
        return false;
    };
    let elapsed = now.saturating_sub(started);
    if cfg!(oscomp_runner) {
        if let Some(p) = task.process.upgrade() {
            p.inner_exclusive_access().ticks[1] += now.saturating_sub(processor.cpu_start);
        }
    }
    let mut inner = task.inner_exclusive_access();
    let before = inner.remaining_us;
    inner.remaining_us = before.saturating_sub(elapsed);
    let key = task.key();
    sched_stat::on_charge(key, elapsed);
    sched_stat::record_overrun(elapsed as u64, before as u64);
    thread_trace::push(
        key,
        now,
        Event::Charge {
            level: inner.level,
            before,
            elapsed,
            after: inner.remaining_us,
        },
    );
    inner.remaining_us == 0
}

/// 当前任务继续运行时，从调度检查结束后重新计时。
pub(super) fn restart_accounting() {
    let mut processor = PROCESSOR.exclusive_access();
    if let Some(task) = processor.current.as_ref() {
        let now = get_time_us();
        sched_stat::on_resume(task.key(), now);
        processor.run_started_us = Some(now);
        processor.cpu_start = now;
    }
}

/// Get the current user token(addr of page table)
pub fn current_user_token() -> usize {
    super::current_process()
        .inner_exclusive_access()
        .memory_set
        .token()
}

///Get the mutable reference to trap context of current task
pub fn current_trap_cx() -> &'static mut TrapContext {
    current_task()
        .expect("a user trap has a running thread")
        .inner_exclusive_access()
        .get_trap_cx()
}

///Return to idle control flow for new scheduling
pub fn schedule(switched_task_cx_ptr: *mut TaskContext) {
    let mut processor = PROCESSOR.exclusive_access();
    let idle_task_cx_ptr = processor.get_idle_task_cx_ptr();
    drop(processor);
    unsafe {
        __switch(switched_task_cx_ptr, idle_task_cx_ptr);
    }
}

pub(crate) fn account_transition(from_kernel: bool) {
    if !cfg!(oscomp_runner) {
        return;
    }
    let now = get_time_us();
    let mut cpu = PROCESSOR.exclusive_access();
    let elapsed = now.saturating_sub(cpu.cpu_start);
    cpu.cpu_start = now;
    if let Some(p) = cpu.current.as_ref().and_then(|t| t.process.upgrade()) {
        p.inner_exclusive_access().ticks[from_kernel as usize] += elapsed;
    }
}
