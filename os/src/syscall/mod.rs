//! Implementation of syscalls
//!
//! The single entry point to all system calls, [`syscall()`], is called
//! whenever userspace wishes to perform a system call using the `ecall`
//! instruction. In this case, the processor raises an 'Environment call from
//! U-mode' exception, which is handled as one of the cases in
//! [`crate::trap::trap_handler`].
//!
//! For clarity, each single syscall is implemented as its own function, named
//! `sys_` then the name of the syscall. You can find functions like this in
//! submodules, and you should also implement syscalls this way.
/// read syscall
const SYSCALL_READ: usize = 63;
/// write syscall
const SYSCALL_WRITE: usize = 64;
/// exit syscall
const SYSCALL_EXIT: usize = 93;
/// yield syscall
const SYSCALL_YIELD: usize = 124;
/// setpriority syscall
const SYSCALL_SET_PRIORITY: usize = 140;
/// gettime syscall
const SYSCALL_GET_TIME: usize = 169;
/// getpid syscall
const SYSCALL_GETPID: usize = 172;
/// sbrk syscall
const SYSCALL_SBRK: usize = 214;
/// munmap syscall
const SYSCALL_MUNMAP: usize = 215;
/// fork syscall
const SYSCALL_FORK: usize = 220;
/// exec syscall
const SYSCALL_EXEC: usize = 221;
/// mmap syscall
const SYSCALL_MMAP: usize = 222;
/// waitpid syscall
const SYSCALL_WAITPID: usize = 260;
/// spawn syscall
const SYSCALL_SPAWN: usize = 400;
/// dup syscall
const SYSCALL_DUP: usize = 24;
/// close syscall
const SYSCALL_CLOSE: usize = 57;
/// pipe syscall
const SYSCALL_PIPE: usize = 59;
/// sleep syscall
const SYSCALL_SLEEP: usize = 101;
/// gettid syscall
const SYSCALL_GETTID: usize = 178;
/// thread_create syscall
const SYSCALL_THREAD_CREATE: usize = 460;
/// waittid syscall
const SYSCALL_WAITTID: usize = 462;
/// mutex create syscall
const SYSCALL_MUTEX_CREATE: usize = 463;
/// mutex lock syscall
const SYSCALL_MUTEX_LOCK: usize = 464;
/// mutex unlock syscall
const SYSCALL_MUTEX_UNLOCK: usize = 466;
/// semaphore create syscall
const SYSCALL_SEMAPHORE_CREATE: usize = 467;
/// semaphore up syscall,V
const SYSCALL_SEMAPHORE_UP: usize = 468;
/// semaphore down syscall,P
const SYSCALL_SEMAPHORE_DOWN: usize = 470;
/// condvar create syscall
const SYSCALL_CONDVAR_CREATE: usize = 471;
/// condvar signal syscall
const SYSCALL_CONDVAR_SIGNAL: usize = 472;
/// condvar wait syscall
const SYSCALL_CONDVAR_WAIT: usize = 473;

const SYSCALL_WAITPID_STAT: usize = 410;
const SYSCALL_SCHED_METRICS: usize = 411;
const SYSCALL_MEM_STAT: usize = 412;
const SYSCALL_IPC_METRICS: usize = 413;
const SYSCALL_FS_METRICS: usize = 414;
const SYSCALL_IO_METRICS: usize = 415;
const SYSCALL_SHM_MAP: usize = 480;
const SYSCALL_MKDIRAT: usize = 34;
const SYSCALL_UNLINKAT: usize = 35;
const SYSCALL_SYMLINKAT: usize = 36;
const SYSCALL_LINKAT: usize = 37;
const SYSCALL_CHDIR: usize = 49;
const SYSCALL_OPENAT: usize = 56;
const AT_FDCWD: usize = -100isize as usize;

const SYSCALL_VM_STAT: usize = 481;

mod fs;
pub(crate) mod linux;
pub(crate) mod linux_fs;
pub(crate) mod linux_identity;
pub(crate) mod linux_mm;
pub(crate) mod linux_thread;
mod process;
mod thread;

use crate::{eval, task::current_task};
use fs::*;
use process::*;
use thread::*;
/// handle syscall exception with `syscall_id` and other arguments
pub fn syscall(syscall_id: usize, args: [usize; 6]) -> isize {
    current_task().unwrap().begin_syscall(syscall_id);
    eval::fs_trace::syscall_enter(syscall_id);
    // exec 时记录程序使用的 ABI。同号调用的参数和返回值由各自的分发表解释。
    let linux = crate::task::current_process()
        .inner_exclusive_access()
        .linux_abi;
    let result = if linux {
        let ans = linux_fs::dispatch(syscall_id, args)
            .or_else(|| linux_mm::dispatch(syscall_id, args))
            .unwrap_or_else(|| linux::dispatch(syscall_id, args));
        if option_env!("OSCOMP_TRACE").is_some() {
            println!(
                "[sc {}] {} {:x?} -> {}",
                crate::task::current_process().getpid(),
                syscall_id,
                args,
                ans
            );
        }
        ans
    } else {
        match syscall_id {
            SYSCALL_VM_STAT => crate::task::current_process()
                .inner_exclusive_access().memory_set.vm_stat(args[0]),
            1000 if cfg!(oscomp_runner) => linux::runner_config(args[0], args[1]),
            SYSCALL_WAITPID_STAT => eval::sys_waitpid_stat(args[0] as isize, args[1], args[2]),
            SYSCALL_SCHED_METRICS => eval::sys_sched_metrics(args[0], args[1], args[2]),
            SYSCALL_MEM_STAT => eval::sys_mem_stat(args[0], args[1], args[2]),
            SYSCALL_IPC_METRICS => eval::sys_ipc_metrics(args[0], args[1], args[2]),
            SYSCALL_FS_METRICS => eval::fs_disk::syscall(args[..5].try_into().unwrap()),
            SYSCALL_IO_METRICS if args[3] == 0 && args[4] == 0 => {
                eval::io_driver::syscall(args[0], args[1], args[2])
            }
            SYSCALL_OPENAT => crate::fs::durable::open(args[1], args[2]),
            SYSCALL_MKDIRAT => crate::fs::durable::mkdir(args[1]),
            SYSCALL_CHDIR => crate::fs::durable::chdir(args[0]),
            SYSCALL_UNLINKAT if args[0] == AT_FDCWD && args[2] == 0 => {
                crate::fs::durable::unlink(args[1])
            }
            SYSCALL_SYMLINKAT if args[1] == AT_FDCWD => {
                crate::fs::durable::add_link(args[0], args[2], true)
            }
            SYSCALL_LINKAT if args[0] == AT_FDCWD && args[2] == AT_FDCWD && args[4] == 0 => {
                crate::fs::durable::add_link(args[1], args[3], false)
            }
            SYSCALL_SHM_MAP => {
                let result =
                    eval::with_shm_map_fault(args[0], args[1], || sys_shm_map(args[0], args[1]));
                if result == 0 {
                    eval::shm_map_ok();
                }
                result
            }
            SYSCALL_DUP => sys_dup(args[0]),
            SYSCALL_CLOSE => sys_close(args[0]),
            SYSCALL_PIPE => sys_pipe(args[0]),
            SYSCALL_SLEEP => {
                crate::timer::sleep(args[0]);
                0
            }
            SYSCALL_GETTID => crate::task::current_task().unwrap().tid as isize,
            SYSCALL_THREAD_CREATE => sys_thread_create(args[0], args[1]),
            SYSCALL_WAITTID => sys_waittid(args[0]),
            SYSCALL_MUTEX_CREATE => sys_mutex_create(args[0] != 0),
            SYSCALL_MUTEX_LOCK => sys_mutex_lock(args[0]),
            SYSCALL_MUTEX_UNLOCK => sys_mutex_unlock(args[0]),
            SYSCALL_SEMAPHORE_CREATE => sys_semaphore_create(args[0]),
            SYSCALL_SEMAPHORE_UP => sys_semaphore_up(args[0]),
            SYSCALL_SEMAPHORE_DOWN => sys_semaphore_down(args[0]),
            SYSCALL_CONDVAR_CREATE => sys_condvar_create(),
            SYSCALL_CONDVAR_SIGNAL => sys_condvar_signal(args[0]),
            SYSCALL_CONDVAR_WAIT => sys_condvar_wait(args[0], args[1]),
            SYSCALL_READ => eval::pipe_fd::observe(args[0], true, || {
                sys_read(args[0], args[1] as *const u8, args[2])
            }),
            SYSCALL_WRITE => eval::pipe_fd::observe(args[0], false, || {
                sys_write(args[0], args[1] as *const u8, args[2])
            }),
            SYSCALL_EXIT => sys_exit(args[0] as i32),
            SYSCALL_YIELD => sys_yield(),
            SYSCALL_GETPID => sys_getpid(),
            SYSCALL_FORK => sys_fork(0),
            SYSCALL_EXEC => sys_exec(args[0] as *const u8, args[1], args[2]),
            SYSCALL_WAITPID => sys_waitpid(args[0] as isize, args[1] as *mut i32, false),
            SYSCALL_GET_TIME => sys_get_time(args[0] as *mut TimeVal, args[1]),
            SYSCALL_MMAP => sys_mmap(args[0], args[1], args[2]),
            SYSCALL_MUNMAP => sys_munmap(args[0], args[1]),
            SYSCALL_SBRK => sys_sbrk(args[0] as i32),
            SYSCALL_SPAWN => sys_spawn(args[0] as *const u8),
            SYSCALL_SET_PRIORITY => sys_set_priority(args[0] as isize),
            _ => -1,
        }
    };
    let operation = match syscall_id {
        SYSCALL_OPENAT if result >= 0 => Some(eval::fs_disk::Operation::Open),
        SYSCALL_MKDIRAT if result == 0 => Some(eval::fs_disk::Operation::Mkdir),
        SYSCALL_CHDIR if result == 0 => Some(eval::fs_disk::Operation::Chdir),
        SYSCALL_LINKAT if result == 0 => Some(eval::fs_disk::Operation::Link),
        SYSCALL_SYMLINKAT if result == 0 => Some(eval::fs_disk::Operation::Symlink),
        SYSCALL_UNLINKAT if result == 0 => Some(eval::fs_disk::Operation::Unlink),
        _ => None,
    };
    if let Some(operation) = operation {
        eval::fs_disk::record_operation(operation);
    }
    eval::fs_trace::syscall_exit(syscall_id, result);
    current_task().unwrap().end_syscall();
    result
}
