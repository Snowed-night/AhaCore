//! 文件描述符系统调用与管道端点安装。
use crate::task::current_process;
use alloc::sync::Arc;

fn file(fd: usize) -> Option<Arc<dyn crate::fs::File>> {
    current_process()
        .inner_exclusive_access()
        .fd_table
        .get(fd)?
        .clone()
}

/// read syscall
pub(crate) fn sys_read(fd: usize, buf: *const u8, len: usize) -> isize {
    file(fd).map_or(-1, |file| file.read(buf as usize, len))
}

/// write syscall
pub(crate) fn sys_write(fd: usize, buf: *const u8, len: usize) -> isize {
    file(fd).map_or(-1, |file| file.write(buf as usize, len))
}

/// close syscall
pub(crate) fn sys_close(fd: usize) -> isize {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let Some(Some(_)) = inner.fd_table.get(fd) else {
        return -1;
    };
    let file = inner.fd_table[fd].take();
    drop(inner);
    let disk_file = file.as_ref().is_some_and(|file| file.is_disk_file());
    drop(file);
    if disk_file {
        crate::fs::durable::reap_closed()
    } else {
        0
    }
}

/// dup syscall
pub(crate) fn sys_dup(fd: usize) -> isize {
    let Some(file) = file(fd) else {
        return -1;
    };
    current_process().inner_exclusive_access().add_file(file) as isize
}

/// create a pipe and write its two file descriptors to user space
pub(crate) fn sys_pipe(out: usize) -> isize {
    let (read, write) = crate::fs::make_pipe();
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let read_fd = inner.add_file(read);
    let write_fd = inner.add_file(write);
    let mut bytes = [0; 2 * core::mem::size_of::<usize>()];
    let (a, b) = bytes.split_at_mut(core::mem::size_of::<usize>());
    a.copy_from_slice(&read_fd.to_ne_bytes());
    b.copy_from_slice(&write_fd.to_ne_bytes());
    if inner.memory_set.copy_to_user(out, &bytes) {
        return 0;
    }
    let read = inner.fd_table[read_fd].take();
    let write = inner.fd_table[write_fd].take();
    drop(inner);
    drop((read, write));
    -1
}
