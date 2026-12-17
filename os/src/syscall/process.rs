//! Process management syscalls
//! 提供进程、匿名内存映射和调度优先级的系统调用。
use crate::{
    loader::get_app_data_by_name,
    mm::read_user_cstr,
    task::{
        current_process, current_task, current_user_token, exit_current_and_run_next,
        suspend_current_and_run_next, ProcessControlBlock,
    },
};

#[repr(C)]
#[derive(Debug)]
pub struct TimeVal {
    pub sec: usize,
    pub usec: usize,
}

/// Maximum bytes to scan for a program name, including the NUL terminator.
const MAX_PATH_LEN: usize = 256;

/// task exits and submit an exit code
pub fn sys_exit(exit_code: i32) -> ! {
    trace!("kernel:pid[{}] sys_exit", current_task().unwrap().getpid());
    exit_current_and_run_next(exit_code)
}

/// current task gives up resources for other tasks
pub fn sys_yield() -> isize {
    trace!("kernel:pid[{}] sys_yield", current_task().unwrap().getpid());
    suspend_current_and_run_next();
    0
}

pub fn sys_getpid() -> isize {
    trace!(
        "kernel: sys_getpid pid:{}",
        current_task().unwrap().getpid()
    );
    current_task().unwrap().getpid() as isize
}

pub fn sys_fork(child_stack: usize) -> isize {
    let Some(child) = current_process().fork(child_stack) else {
        return -1;
    };
    child.start();
    child.getpid() as isize
}

pub fn sys_exec(path: *const u8, argv: usize, env: usize) -> isize {
    let linux = current_process().inner_exclusive_access().linux_abi;
    let Some(name) = read_user_cstr(current_user_token(), path, MAX_PATH_LEN) else {
        return if linux { -14 } else { -1 };
    };
    if !linux {
        if let Some(data) = get_app_data_by_name(name.as_str()) {
            return if current_process().exec(data, None).is_ok() {
                0
            } else {
                -1
            };
        }
        if !cfg!(oscomp_runner) {
            return -1;
        }
    }
    let path = match super::linux_fs::absolute(&name) {
        Ok(path) => path,
        Err(e) => return e,
    };
    if option_env!("OSCOMP_TRACE").is_some() {
        println!("[exec] {}", path);
    }
    crate::loader::exec_linux(&path, argv, env)
        .err()
        .unwrap_or(0)
}

/// If there is not a child process whose pid is same as given, return -1.
/// 目标仍在运行时阻塞，直到退出状态发生变化。
pub fn sys_waitpid(pid: isize, exit_code_ptr: *mut i32, nonblock: bool) -> isize {
    wait_child(pid, exit_code_ptr, nonblock, false)
}

pub(super) fn wait_child(
    pid: isize,
    exit_code_ptr: *mut i32,
    nonblock: bool,
    untraced: bool,
) -> isize {
    loop {
        let process = current_process();
        let mut inner = process.inner_exclusive_access();
        let by_group = inner.linux_abi && pid <= 0 && pid != -1;
        let group = if pid == 0 {
            inner.pgid
        } else {
            pid.unsigned_abs()
        };
        let matches = |child: &ProcessControlBlock| {
            pid == -1
                || child.getpid() == pid as usize
                || (by_group && child.inner_exclusive_access().pgid == group)
        };
        if inner.exiting.is_some() || !inner.children.iter().any(|p| matches(p)) {
            return if inner.linux_abi { -10 } else { -1 };
        }
        if untraced {
            let stopped = inner
                .children
                .iter()
                .find(|child| matches(child) && child.inner_exclusive_access().stop_notice)
                .cloned();
            if let Some(child) = stopped {
                let status = (19_i32 << 8) | 0x7f;
                if !exit_code_ptr.is_null()
                    && !inner
                        .memory_set
                        .copy_to_user(exit_code_ptr as usize, &status.to_ne_bytes())
                {
                    return -14;
                }
                child.inner_exclusive_access().stop_notice = false;
                return child.getpid() as isize;
            }
        }
        let result = inner.children.iter().enumerate().find_map(|(idx, child)| {
            if matches(child) {
                child
                    .inner_exclusive_access()
                    .exit_code
                    .map(|code| (idx, code))
            } else {
                None
            }
        });
        if let Some((idx, code)) = result {
            let status = if !inner.linux_abi {
                code
            } else if code < 0 {
                let dumped = inner.children[idx].inner_exclusive_access().core_dumped;
                crate::task::linux_term_signal(code) | ((dumped as i32) << 7)
            } else {
                (code & 0xff) << 8
            };
            if !(inner.linux_abi && exit_code_ptr.is_null())
                && !inner
                    .memory_set
                    .copy_to_user(exit_code_ptr as usize, &status.to_ne_bytes())
            {
                return -1;
            }
            let child = inner.children.remove(idx);
            let c = child.inner_exclusive_access().ticks;
            inner.ticks[2] += c[0] + c[2];
            inner.ticks[3] += c[1] + c[3];
            return child.getpid() as isize;
        }
        if nonblock {
            return 0;
        }
        inner
            .wait_children
            .register(if by_group { usize::MAX } else { pid as usize });
        drop(inner);
        drop(process);
        crate::task::block_current_and_run_next();
    }
}

pub(crate) fn sys_shm_map(start: usize, len: usize) -> isize {
    if current_process()
        .inner_exclusive_access()
        .memory_set
        .shm_map(start, len)
    {
        0
    } else {
        -1
    }
}

/// Write seconds and microseconds to user memory.
pub fn sys_get_time(ts: *mut TimeVal, _tz: usize) -> isize {
    let micros = crate::timer::get_time_us();
    let mut bytes = [0; core::mem::size_of::<TimeVal>()];
    let word = core::mem::size_of::<usize>();
    bytes[..word].copy_from_slice(&(micros / 1_000_000).to_ne_bytes());
    bytes[word..].copy_from_slice(&(micros % 1_000_000).to_ne_bytes());

    let task = current_process();
    if task
        .inner_exclusive_access()
        .memory_set
        .copy_to_user(ts as usize, &bytes)
    {
        0
    } else {
        -1
    }
}

/// Map anonymous user pages.
/// 在指定的空闲虚拟地址范围建立映射，并指定读、写、执行权限。
pub fn sys_mmap(start: usize, len: usize, prot: usize) -> isize {
    let task = current_process();
    let mut inner = task.inner_exclusive_access();
    if inner.memory_set.mmap(start, len, prot) {
        0
    } else {
        -1
    }
}

/// Unmap anonymous user pages.
pub fn sys_munmap(start: usize, len: usize) -> isize {
    let task = current_process();
    let mut inner = task.inner_exclusive_access();
    if inner.memory_set.munmap(start, len) {
        0
    } else {
        -1
    }
}

/// change data segment size
pub fn sys_sbrk(size: i32) -> isize {
    trace!("kernel:pid[{}] sys_sbrk", current_task().unwrap().getpid());
    if let Some(old_brk) = current_process().change_program_brk(size) {
        old_brk as isize
    } else {
        -1
    }
}

/// Create a child process from an embedded executable.
/// 从内置 ELF 创建子进程并加入进程运行就绪队列。
pub fn sys_spawn(path: *const u8) -> isize {
    let Some(name) = read_user_cstr(current_user_token(), path, MAX_PATH_LEN) else {
        return -1;
    };
    let Some(elf) = get_app_data_by_name(&name) else {
        return -1;
    };

    let parent = current_process();
    let child = ProcessControlBlock::new(elf);
    parent.attach_child(&child);
    child.start();
    child.getpid() as isize
}

/// 写入当前进程的原 Stride 权重，保留系统调用接口。
/// MLFQ 按队列层级和剩余配额调度。
pub fn sys_set_priority(priority: isize) -> isize {
    if priority < 2 {
        return -1;
    }
    current_task().unwrap().inner_exclusive_access().priority = priority as u64;
    priority
}

pub(crate) fn linux_getppid() -> isize {
    let process = current_process();
    let inner = process.inner_exclusive_access();
    inner
        .parent
        .as_ref()
        .and_then(|p| p.upgrade())
        .map_or(0, |p| p.getpid() as isize)
}
