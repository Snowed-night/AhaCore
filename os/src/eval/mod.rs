//! Trusted guest-side observation for the Lab 4 OJ ABI and inherited regressions.

mod fault;
mod feed;
pub(crate) mod fs_disk;
pub(crate) mod fs_trace;
pub(crate) mod io_driver;
mod ipc_stat;
pub(crate) mod pipe_fd;
pub(crate) mod sched_stat;
pub(crate) mod thread_trace;
mod trace;

use crate::mm::{PTEFlags, PageTable, VirtAddr};
use crate::task::{current_process, current_task, current_user_token};
use core::arch::asm;

pub(crate) use fault::{check_frame_failure, is_test_image, with_shm_map_fault};
pub(crate) use feed::poll_due;
pub(crate) use ipc_stat::{pipe_bytes, pipe_call, shm_map_ok};
pub(crate) use mem_stat::{observe_cow_fault, on_alloc, on_dealloc};
use sched_stat::{FetchBenchResult, TaskSchedStat};
mod mem_stat;

/// Kernel thread identity for the observation ledger.
pub(crate) type TaskKey = (usize, usize);

/// 允许 U 态直接执行 `rdcycle` / `rdtime` / `rdinstret`。
///
/// 内核在启动阶段把 `scounteren` 的 `CY`/`TM`/`IR` 三位置 1；若 RustSBI 的
/// M 态 `mcounteren` 仍然拦截，U 态会收到 `IllegalInstruction`，此时微基准
/// 应改用 S 态 `eval` 读取（本模块的 [`read_instret`] / [`read_cycle`]）。
pub(crate) fn init_counters() {
    unsafe {
        asm!("csrw scounteren, {0}", in(reg) 0b111usize, options(nomem, nostack));
    }
}

/// S 态读取已执行指令数（`rdinstret`）。
#[inline]
pub(crate) fn read_instret() -> u64 {
    let value: u64;
    unsafe {
        asm!("rdinstret {0}", out(reg) value, options(nomem, nostack));
    }
    value
}

/// S 态读取周期数（`rdcycle`）。
#[inline]
pub(crate) fn read_cycle() -> u64 {
    let value: u64;
    unsafe {
        asm!("rdcycle {0}", out(reg) value, options(nomem, nostack));
    }
    value
}

/// S 态读取 10MHz 硬件时钟（`rdtime`）。
#[inline]
pub(crate) fn read_time() -> u64 {
    crate::timer::get_time() as u64
}

fn copy_slice_out<T: Copy>(ptr: usize, values: &[T]) -> bool {
    if ptr == 0 {
        return false;
    }
    let bytes = unsafe {
        core::slice::from_raw_parts(values.as_ptr().cast::<u8>(), core::mem::size_of_val(values))
    };
    current_process()
        .inner_exclusive_access()
        .memory_set
        .copy_to_user(ptr, bytes)
}

fn copy_out<T: Copy>(ptr: usize, value: &T) -> bool {
    copy_slice_out(ptr, core::slice::from_ref(value))
}

fn writable_range(ptr: usize, len: usize) -> bool {
    use crate::config::PAGE_SIZE;
    let Some(end) = ptr.checked_add(len) else {
        return false;
    };
    if ptr == 0 || end > 1 << 38 {
        return false;
    }
    let table = PageTable::from_token(current_user_token());
    let mut addr = ptr;
    while addr < end {
        let Some(pte) = table.translate(VirtAddr::from(addr).floor()) else {
            return false;
        };
        let flags = pte.flags();
        if !flags.contains(PTEFlags::V | PTEFlags::U)
            || !flags.intersects(PTEFlags::W | PTEFlags::COW)
        {
            return false;
        }
        addr = (addr & !(PAGE_SIZE - 1)) + PAGE_SIZE;
    }
    true
}

/// Kernel-write COW accounting is attributed to the executing syscall only.
pub(crate) fn mark_kwrite_cow() {
    if current_task().is_some_and(|task| task.note_kwrite_cow()) {
        mem_stat::on_kwrite_cow();
    }
}

/// Wait for an already-exited child and write back its main thread's scheduling statistics.
pub(crate) fn sys_waitpid_stat(pid: isize, exit_ptr: usize, stat_ptr: usize) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let matches =
        |child: &crate::task::ProcessControlBlock| pid == -1 || child.getpid() == pid as usize;
    if !inner.children.iter().any(|child| matches(child)) {
        return -1;
    }
    let found = inner
        .children
        .iter()
        .enumerate()
        .find_map(|(index, child)| {
            if matches(child) {
                child
                    .inner_exclusive_access()
                    .exit_code
                    .map(|code| (index, child.getpid(), code))
            } else {
                None
            }
        });
    let Some((index, child_pid, code)) = found else {
        return -2;
    };
    let mut stat = sched_stat::exit_sched((child_pid, 0)).unwrap_or(TaskSchedStat {
        pid: child_pid as u64,
        ..TaskSchedStat::default()
    });
    stat.exit_code = code as i64;
    let bytes = unsafe {
        core::slice::from_raw_parts(
            (&stat as *const TaskSchedStat).cast::<u8>(),
            core::mem::size_of_val(&stat),
        )
    };
    if !inner.memory_set.copy_to_user(exit_ptr, &code.to_ne_bytes())
        || !inner.memory_set.copy_to_user(stat_ptr, bytes)
    {
        return -1;
    }
    inner.children.remove(index);
    child_pid as isize
}

/// Scheduler metrics, test feed, traces, and realtime self-accounting.
pub(crate) fn sys_sched_metrics(cmd: usize, arg1: usize, arg2: usize) -> isize {
    match cmd {
        0 => {
            if copy_out(arg1, &sched_stat::read_global()) {
                0
            } else {
                -1
            }
        }
        1 => {
            sched_stat::reset_global();
            0
        }
        2 => {
            let n = arg1.clamp(1, 4096);
            let iters = 10_000;
            let (instret, cycles) = crate::task::bench_fetch(n, iters);
            let result = FetchBenchResult {
                algo: 2,
                n: n as u64,
                iters: iters as u64,
                total_instret: instret,
                avg_instret: instret / iters as u64,
                total_cycles: cycles,
                avg_cycles: cycles / iters as u64,
            };
            if copy_out(arg2, &result) {
                0
            } else {
                -1
            }
        }
        3 => feed::feed_from_user(arg1),
        4 => {
            feed::feed_stop();
            0
        }
        6 => match (arg1, arg2) {
            (4, 0) => crate::task::last_boost_us() as isize,
            (6, _) => fs_trace::start(arg2),
            (7, 0) => fs_trace::stop_and_dump(),
            (8, case_id) => io_driver::trace_start(case_id),
            (9, 0) => io_driver::trace_dump(),
            (5, 0) => current_process()
                .inner_exclusive_access()
                .last_feed_pid
                .map_or(-1, |pid| pid as isize),
            (0..=3, _) => {
                trace::control(arg1, arg2);
                thread_trace::control(arg1, arg2);
                0
            }
            _ => -1,
        },
        7 if arg1 == 0 && arg2 == 0 => thread_trace::dump(),
        7 => trace::read_out(arg1, arg2),
        8 => {
            let Some(stat) = current_task().and_then(|task| sched_stat::self_sched(task.key()))
            else {
                return -1;
            };
            if arg1 == 0 {
                stat.total_run_us as isize
            } else if copy_out(arg1, &stat) {
                0
            } else {
                -1
            }
        }
        _ => -1,
    }
}

/// Frame/COW metrics and the official shared-memory failure test.
pub(crate) fn sys_mem_stat(cmd: usize, arg1: usize, arg2: usize) -> isize {
    match cmd {
        0 => {
            if copy_out(arg1, &mem_stat::read()) {
                0
            } else {
                -1
            }
        }
        1 => {
            mem_stat::reset();
            0
        }
        2 => fault::arm(arg1, arg2),
        3 if arg1 == 0 && arg2 == 0 => fault::hit(),
        _ => -1,
    }
}

/// IPC metrics, per-thread wait counters, and ordered wake latency samples.
pub(crate) fn sys_ipc_metrics(cmd: usize, arg1: usize, arg2: usize) -> isize {
    ipc_stat::syscall(cmd, arg1, arg2)
}
