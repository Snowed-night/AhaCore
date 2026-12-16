//! 文件描述符共享打开对象，读写接口接收用户地址和长度。
pub(crate) mod durable;
mod pipe;
pub(crate) mod linux;
use crate::{
    mm::read_user_bytes,
    sbi::console_getchar,
    task::{current_is_exiting, current_process, current_user_token, suspend_current_and_run_next},
};
pub use pipe::make_pipe;
pub(crate) use pipe::{make_linux_pipe, open_fifo, O_DIRECT};

/// File operations shared by console streams and pipe endpoints.
pub trait File: Send + Sync {
    /// 取得 Linux 打开文件对象，原生描述符仍使用原有方法。
    fn linux(&self) -> Option<&linux::LinuxFile> { None }
    /// 返回访问方式和共享的文件状态标志。
    fn flags(&self) -> usize { 0 }
    /// 查询管道端点的状态，不消耗管道数据。
    fn pipe(&self) -> Option<&pipe::Pipe> { None }
    /// 从指定位置读取，不改变共享偏移。
    fn pread(&self, _offset: usize, _dst: &mut [u8]) -> Result<usize,isize> { Err(-29) }
    /// 从指定位置写入，不改变共享偏移。
    fn pwrite(&self, _offset: usize, _src: &[u8]) -> Result<usize,isize> { Err(-29) }
    /// 取得可映射文件当前的字节长度。
    fn len(&self) -> Result<usize,isize> { Err(-19) }
    fn is_disk_file(&self) -> bool {
        false
    }
    /// Read into the user buffer and return the number of bytes read or a negative error.
    fn read(&self, _addr: usize, _len: usize) -> isize {
        -1
    }
    /// Write from the user buffer and return the number of bytes written or a negative error.
    fn write(&self, _addr: usize, _len: usize) -> isize {
        -1
    }
}

pub struct Stdin;
pub struct Stdout;

impl File for Stdin {
    fn read(&self, addr: usize, len: usize) -> isize {
        if len == 0 {
            return 0;
        }
        while !current_is_exiting() {
            let ch = console_getchar();
            if ch != 0 {
                let ok = current_process()
                    .inner_exclusive_access()
                    .memory_set
                    .copy_to_user(addr, &[ch as u8]);
                return if ok { 1 } else { -1 };
            }
            suspend_current_and_run_next();
        }
        -1
    }
}

impl File for Stdout {
    fn flags(&self) -> usize { 1 }

    fn write(&self, addr: usize, len: usize) -> isize {
        let token = current_user_token();
        let mut done = 0;
        let mut buffer = [0; 256];
        while done < len {
            let count = (len - done).min(buffer.len());
            let Some(start) = addr.checked_add(done) else {
                return -1;
            };
            if !read_user_bytes(token, start, &mut buffer[..count]) {
                return if done == 0 { -1 } else { done as isize };
            }
            for &ch in &buffer[..count] {
                crate::sbi::console_putchar(ch as usize);
            }
            done += count;
        }
        done as isize
    }
}
