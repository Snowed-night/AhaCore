//! File and filesystem-related syscalls
use crate::mm::read_user_bytes;
use crate::sbi::console_getchar;
use crate::task::{current_task, current_user_token, suspend_current_and_run_next};

const FD_STDIN: usize = 0;
const FD_STDOUT: usize = 1;

/// write buf of length `len`  to a file with `fd`
pub fn sys_write(fd: usize, buf: *const u8, len: usize) -> isize {
    trace!("kernel:pid[{}] sys_write", current_task().unwrap().pid.0);
    match fd {
        FD_STDOUT => {
            let mut done = 0;
            let mut buffer = [0u8; 256];
            while done < len {
                let count = (len - done).min(buffer.len());
                let Some(addr) = (buf as usize).checked_add(done) else { return -1; };
                if !read_user_bytes(current_user_token(), addr, &mut buffer[..count]) { return -1; }
                for &byte in &buffer[..count] {
                    crate::sbi::console_putchar(byte as usize);
                }
                done += count;
            }
            len as isize
        }
        _ => {
            panic!("Unsupported fd in sys_write!");
        }
    }
}

pub fn sys_read(fd: usize, buf: *const u8, len: usize) -> isize {
    trace!("kernel:pid[{}] sys_read", current_task().unwrap().pid.0);
    match fd {
        FD_STDIN => {
            assert_eq!(len, 1, "Only support len = 1 in sys_read!");
            let mut c: usize;
            loop {
                c = console_getchar();
                if c == 0 {
                    suspend_current_and_run_next();
                    continue;
                } else {
                    break;
                }
            }
            let ch = c as u8;
            if current_task().unwrap().inner_exclusive_access().memory_set.copy_to_user(buf as usize, &[ch]) {
                1
            } else {
                -1
            }
        }
        _ => {
            panic!("Unsupported fd in sys_read!");
        }
    }
}
