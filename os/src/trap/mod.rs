//! Trap handling functionality
//!
//! For rCore, we have a single trap entry point, namely `__alltraps`. At
//! initialization in [`init()`], we set the `stvec` CSR to point to it.
//!
//! All traps go through `__alltraps`, which is defined in `trap.S`. The
//! assembly language code does just enough work restore the kernel space
//! context, ensuring that Rust code safely runs, and transfers control to
//! [`trap_handler()`].
//!
//! It then calls different functionality based on what exactly the exception
//! was. For example, timer interrupts trigger task preemption, and syscalls go
//! to [`syscall()`].

mod context;

use crate::config::TRAMPOLINE;
use crate::syscall::syscall;
use crate::task::{
    current_trap_cx, current_user_token, exit_current_and_run_next, reschedule_current,
    RescheduleReason,
};
use crate::timer::set_next_trigger;
use core::arch::{asm, global_asm};
use riscv::register::{
    mtvec::TrapMode,
    scause::{self, Exception, Interrupt, Trap},
    sie, stval, stvec,
};

global_asm!(include_str!("trap.S"));

/// Initialize trap handling
pub fn init() {
    set_kernel_trap_entry();
}

fn set_kernel_trap_entry() {
    extern "C" {
        fn __trap_from_kernel();
    }
    unsafe {
        stvec::write(__trap_from_kernel as usize, TrapMode::Direct);
    }
}

fn set_user_trap_entry() {
    unsafe {
        stvec::write(TRAMPOLINE as usize, TrapMode::Direct);
    }
}

/// enable timer interrupt in supervisor mode
pub fn enable_timer_interrupt() {
    unsafe {
        sie::set_stimer();
    }
}

/// trap handler
#[no_mangle]
pub fn trap_handler() -> ! {
    set_kernel_trap_entry();
    crate::task::account_transition(false);
    let scause = scause::read();
    let stval = stval::read();
    // trace!("into {:?}", scause.cause());
    match scause.cause() {
        Trap::Exception(Exception::UserEnvCall) => {
            // jump to next instruction anyway
            let mut cx = current_trap_cx();
            cx.sepc += 4;
            // get system call return value
            let result = syscall(
                cx.x[17],
                [cx.x[10], cx.x[11], cx.x[12], cx.x[13], cx.x[14], cx.x[15]],
            );
            // cx is changed during sys_exec, so we have to call it again
            cx = current_trap_cx();
            cx.x[10] = result as usize;
        }
        Trap::Exception(fault @ (Exception::StorePageFault | Exception::LoadPageFault | Exception::InstructionPageFault)) => {
            use crate::mm::PTEFlags;
            let access = match fault {
                Exception::StorePageFault => PTEFlags::W,
                Exception::LoadPageFault => PTEFlags::R,
                _ => PTEFlags::X,
            };
            let repaired = crate::task::current_process().inner_exclusive_access().memory_set.resolve_fault(stval, access);
            // 惰性分配、换入和 COW 优先由实验内核处理，失败后才尝试投递信号。
            if !repaired && !crate::syscall::linux::user_fault() {
                exit_current_and_run_next(-2);
            }
        }
        Trap::Exception(Exception::StoreFault)
        | Trap::Exception(Exception::InstructionFault)
        | Trap::Exception(Exception::LoadFault) => {
            if crate::syscall::linux::user_fault() {
                trap_return();
            }
            println!(
                "[kernel] trap_handler:  {:?} in application, bad addr = {:#x}, bad instruction = {:#x}, kernel killed it.",
                scause.cause(),
                stval,
                current_trap_cx().sepc,
            );
            // page fault exit code
            exit_current_and_run_next(-2);
        }
        Trap::Exception(Exception::Breakpoint) => exit_current_and_run_next(-5),
        Trap::Exception(Exception::IllegalInstruction) => {
            println!(
                "[kernel] IllegalInstruction pc={:#x} tval={:#x}",
                current_trap_cx().sepc,
                stval
            );
            // illegal instruction exit code
            exit_current_and_run_next(-3);
        }
        Trap::Interrupt(Interrupt::SupervisorTimer) => {
            timer_observation();
            // 定期检查当前任务的配额和调度优先级。
            reschedule_current(RescheduleReason::Timer);
        }
        Trap::Interrupt(Interrupt::SupervisorExternal) => service_block_irq(),
        _ => {
            panic!(
                "Unsupported trap {:?}, stval = {:#x}!",
                scause.cause(),
                stval
            );
        }
    }
    //println!("before trap_return");
    trap_return();
}

#[no_mangle]
/// return to user space
/// set the new addr of __restore asm function in TRAMPOLINE page,
/// set the reg a0 = trap_cx_ptr, reg a1 = phy addr of usr page table,
/// finally, jump to new addr of __restore asm function
pub fn trap_return() -> ! {
    if crate::task::current_is_exiting() {
        exit_current_and_run_next(-1);
    }
    if cfg!(oscomp_runner) {
        crate::syscall::linux::deliver();
    }
    crate::task::account_transition(true);
    set_user_trap_entry();
    let trap_cx_ptr = crate::task::current_task().unwrap().trap_va;
    let user_satp = current_user_token();
    extern "C" {
        fn __alltraps();
        fn __restore();
    }
    let restore_va = __restore as usize - __alltraps as usize + TRAMPOLINE;
    // trace!("[kernel] trap_return: ..before return");
    unsafe {
        asm!(
            "fence.i",
            "jr {restore_va}",         // jump to new addr of __restore asm function
            restore_va = in(reg) restore_va,
            in("a0") trap_cx_ptr,      // a0 = virt addr of Trap Context
            in("a1") user_satp,        // a1 = phy addr of usr page table
            options(noreturn)
        );
    }
}

#[no_mangle]
/// handle trap from kernel
/// Unimplement: traps/interrupts/exceptions from kernel mode
/// Todo: Chapter 9: I/O device
pub extern "C" fn trap_from_kernel() {
    match scause::read().cause() {
        Trap::Interrupt(Interrupt::SupervisorExternal) => {
            service_block_irq();
            return;
        }
        Trap::Interrupt(Interrupt::SupervisorTimer) => {
            // Advance the MLFQ boost epoch before waking tasks from an idle hart.
            crate::task::boost_ready_tasks(crate::timer::get_time_us());
            timer_observation();
            return;
        }
        _ => {}
    }
    use riscv::register::sepc;
    trace!("stval = {:#x}, sepc = {:#x}", stval::read(), sepc::read());
    panic!("a trap {:?} from kernel!", scause::read().cause());
}

/// Account for the PLIC handler in both traps and the idle scheduler.
pub(crate) fn service_block_irq() {
    let start = crate::eval::read_time();
    crate::disk::service_interrupt();
    crate::eval::io_driver::irq(crate::eval::read_time().saturating_sub(start));
}

fn timer_observation() {
    let start = crate::eval::read_time();
    set_next_trigger();
    crate::timer::wake_expired();
    crate::timer::rearm_sleepers();
    crate::eval::poll_due(crate::timer::get_time_us());
    crate::eval::io_driver::scheduler_poll();
    crate::eval::sched_stat::on_timer_irq(crate::eval::read_time().saturating_sub(start));
}

pub use context::TrapContext;
