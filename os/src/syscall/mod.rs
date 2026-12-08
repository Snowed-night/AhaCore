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
/// mkdirat syscall
const SYSCALL_MKDIRAT: usize = 34;
/// unlinkat syscall
const SYSCALL_UNLINKAT: usize = 35;
/// symlinkat syscall
const SYSCALL_SYMLINKAT: usize = 36;
/// linkat syscall
const SYSCALL_LINKAT: usize = 37;
/// chdir syscall
const SYSCALL_CHDIR: usize = 49;
/// openat syscall
const SYSCALL_OPENAT: usize = 56;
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
/// anonymous shared-memory mapping syscall
const SYSCALL_SHM_MAP: usize = 480;

mod fs;
mod process;
mod thread;

use fs::*;
use process::*;
use thread::*;
/// handle syscall exception with `syscall_id` and other arguments
pub fn syscall(syscall_id: usize, args: [usize; 5]) -> isize {
    const AT_FDCWD: usize = -100isize as usize;
    match syscall_id {
        SYSCALL_DUP => sys_dup(args[0]),
        SYSCALL_MKDIRAT => crate::fs::durable::mkdir(args[1]),
        SYSCALL_UNLINKAT if args[0] == AT_FDCWD && args[2] == 0 => {
            crate::fs::durable::unlink(args[1])
        }
        SYSCALL_SYMLINKAT if args[1] == AT_FDCWD => {
            crate::fs::durable::add_link(args[0], args[2], true)
        }
        SYSCALL_LINKAT if args[0] == AT_FDCWD && args[2] == AT_FDCWD && args[4] == 0 => {
            crate::fs::durable::add_link(args[1], args[3], false)
        }
        SYSCALL_CHDIR => crate::fs::durable::chdir(args[0]),
        SYSCALL_OPENAT => crate::fs::durable::open(args[1], args[2]),
        SYSCALL_CLOSE => sys_close(args[0]),
        SYSCALL_PIPE => sys_pipe(args[0]),
        SYSCALL_SLEEP => {
            crate::timer::sleep(args[0]);
            0
        }
        SYSCALL_GETTID => crate::task::current_task().unwrap().tid as isize,
        SYSCALL_SHM_MAP => sys_shm_map(args[0], args[1]),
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
        SYSCALL_READ => sys_read(args[0], args[1] as *const u8, args[2]),
        SYSCALL_WRITE => sys_write(args[0], args[1] as *const u8, args[2]),
        SYSCALL_EXIT => sys_exit(args[0] as i32),
        SYSCALL_YIELD => sys_yield(),
        SYSCALL_GETPID => sys_getpid(),
        SYSCALL_FORK => sys_fork(),
        SYSCALL_EXEC => sys_exec(args[0] as *const u8),
        SYSCALL_WAITPID => sys_waitpid(args[0] as isize, args[1] as *mut i32),
        SYSCALL_GET_TIME => sys_get_time(args[0] as *mut TimeVal, args[1]),
        SYSCALL_MMAP => sys_mmap(args[0], args[1], args[2]),
        SYSCALL_MUNMAP => sys_munmap(args[0], args[1]),
        SYSCALL_SBRK => sys_sbrk(args[0] as i32),
        SYSCALL_SPAWN => sys_spawn(args[0] as *const u8),
        SYSCALL_SET_PRIORITY => sys_set_priority(args[0] as isize),
        _ => -1,
    }
}
