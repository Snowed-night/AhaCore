//! 线程持有执行上下文与 MLFQ 配额，进程资源由 PCB 持有。
use super::mlfq::TIME_SLICE_US;
use super::{kstack_alloc, KernelStack, ProcessControlBlock, TaskContext};
use crate::mm::{PhysPageNum, KERNEL_SPACE};
use crate::sync::UPSafeCell;
use crate::trap::{trap_handler, TrapContext};
use alloc::sync::{Arc, Weak};
use core::cell::RefMut;

/// Task control block for one thread.
pub(crate) struct TaskControlBlock {
    pub(crate) process: Weak<ProcessControlBlock>,
    pub(crate) tid: usize,
    pub(crate) trap_va: usize,
    pub(crate) kernel_stack: KernelStack,
    inner: UPSafeCell<TaskControlBlockInner>,
}

pub(crate) struct TaskControlBlockInner {
    /// The physical page number of the frame that holds the trap context.
    pub(super) trap_cx_ppn: PhysPageNum,
    /// Saved task context.
    pub(crate) task_cx: TaskContext,
    /// Execution state of the current thread.
    pub(crate) task_status: TaskStatus,
    pub(crate) exit_code: i32,
    pub(crate) priority: u64,
    pub(super) level: usize,
    pub(super) remaining_us: usize,
    pub(super) blocked_at: usize,
    pub(crate) clear_tid: usize,
    pub(crate) robust: usize,
    pub(crate) signal_mask: u64,
    pub(crate) pending: u64,
    pub(crate) sigreturn: bool,
    pub(crate) directed: u64,
    pub(crate) linux_tid: usize,
    pub(crate) saved: alloc::vec::Vec<crate::syscall::linux::SignalFrame>,
    syscall_seq: usize,
    syscall: Option<(usize, usize)>,
    kwrite_seq: Option<usize>,
}

impl TaskControlBlock {
    pub(super) fn new(
        process: &Arc<ProcessControlBlock>,
        tid: usize,
        trap_va: usize,
        ppn: PhysPageNum,
    ) -> Arc<Self> {
        let kernel_stack = kstack_alloc();
        let task_cx = TaskContext::goto_trap_return(kernel_stack.get_top());
        Arc::new(Self {
            process: Arc::downgrade(process),
            tid,
            trap_va,
            kernel_stack,
            inner: unsafe {
                UPSafeCell::new(TaskControlBlockInner {
                    trap_cx_ppn: ppn,
                    task_cx,
                    task_status: TaskStatus::Ready,
                    exit_code: 0,
                    priority: 16,
                    level: 0,
                    remaining_us: TIME_SLICE_US[0],
                    blocked_at: 0,
                    clear_tid: 0,
                    robust: 0,
                    signal_mask: 0,
                    pending: 0,
                    sigreturn: false,
                    directed: 0,
                    linux_tid: 0,
                    saved: alloc::vec::Vec::new(),
                    syscall_seq: 0,
                    syscall: None,
                    kwrite_seq: None,
                })
            },
        })
    }

    /// Get the mutable reference of the inner TCB.
    pub(crate) fn inner_exclusive_access(&self) -> RefMut<'_, TaskControlBlockInner> {
        self.inner.exclusive_access()
    }

    pub(crate) fn getpid(&self) -> usize {
        self.process.upgrade().unwrap().getpid()
    }

    pub(crate) fn key(&self) -> crate::eval::TaskKey {
        (self.getpid(), self.tid)
    }

    pub(crate) fn begin_syscall(&self, number: usize) {
        let mut inner = self.inner_exclusive_access();
        inner.syscall_seq = inner.syscall_seq.wrapping_add(1);
        inner.syscall = Some((number, inner.syscall_seq));
        inner.kwrite_seq = None;
    }

    pub(crate) fn active_syscall(&self) -> Option<(usize, usize)> {
        self.inner_exclusive_access().syscall
    }

    pub(crate) fn end_syscall(&self) {
        self.inner_exclusive_access().syscall = None;
    }

    pub(crate) fn note_kwrite_cow(&self) -> bool {
        let mut inner = self.inner_exclusive_access();
        let Some((_, sequence)) = inner.syscall else {
            return false;
        };
        inner.kwrite_seq.replace(sequence) != Some(sequence)
    }

    pub(super) fn init_user(&self, entry: usize, sp: usize, arg: usize) {
        let cx = self.inner_exclusive_access().get_trap_cx();
        *cx = TrapContext::app_init_context(
            entry,
            sp,
            KERNEL_SPACE.exclusive_access().token(),
            self.kernel_stack.get_top(),
            trap_handler as usize,
        );
        cx.x[10] = arg;
    }
}

impl TaskControlBlockInner {
    pub(super) fn reset_mlfq_level(&mut self, level: usize) {
        self.level = level;
        self.remaining_us = TIME_SLICE_US[level];
    }

    /// Get the trap context saved for this thread.
    pub(crate) fn get_trap_cx(&self) -> &'static mut TrapContext {
        self.trap_cx_ppn.get_mut()
    }
}

#[derive(Copy, Clone, PartialEq, Eq)]
pub(crate) enum TaskStatus {
    Ready,
    Running,
    Blocked,
    Zombie,
}
