//! 有界管道环形缓冲区与端点生命周期。轮询实现参考 LearningOS ch7。
use super::File;
use crate::{
    mm::read_user_bytes,
    sync::UPSafeCell,
    task::{current_is_exiting, current_process, current_user_token, suspend_current_and_run_next},
};
use alloc::sync::Arc;

const CAPACITY: usize = 512;

struct PipeState {
    data: [u8; CAPACITY],
    head: usize,
    len: usize,
    read_open: bool,
    write_open: bool,
}

/// IPC pipe
pub struct Pipe {
    reader: bool,
    state: Arc<UPSafeCell<PipeState>>,
}

/// Return (read_end, write_end).
pub fn make_pipe() -> (Arc<Pipe>, Arc<Pipe>) {
    let state = Arc::new(unsafe {
        UPSafeCell::new(PipeState {
            data: [0; CAPACITY],
            head: 0,
            len: 0,
            read_open: true,
            write_open: true,
        })
    });
    (
        Arc::new(Pipe {
            reader: true,
            state: Arc::clone(&state),
        }),
        Arc::new(Pipe {
            reader: false,
            state,
        }),
    )
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let mut state = self.state.exclusive_access();
        if self.reader {
            state.read_open = false;
        } else {
            state.write_open = false;
        }
    }
}

impl File for Pipe {
    fn read(&self, addr: usize, len: usize) -> isize {
        if !self.reader {
            return -1;
        }
        let mut done = 0;
        while done < len {
            if current_is_exiting() {
                return -1;
            }
            let mut state = self.state.exclusive_access();
            if state.len == 0 {
                if !state.write_open {
                    break;
                }
                drop(state);
                suspend_current_and_run_next();
                continue;
            }
            let count = state.len.min(len - done);
            let mut data = [0; CAPACITY];
            for (i, byte) in data[..count].iter_mut().enumerate() {
                *byte = state.data[(state.head + i) % CAPACITY];
            }
            let Some(start) = addr.checked_add(done) else {
                break;
            };
            if !current_process()
                .inner_exclusive_access()
                .memory_set
                .copy_to_user(start, &data[..count])
            {
                return if done == 0 { -1 } else { done as isize };
            }
            state.head = (state.head + count) % CAPACITY;
            state.len -= count;
            done += count;
        }
        done as isize
    }

    fn write(&self, addr: usize, len: usize) -> isize {
        if self.reader {
            return -1;
        }
        let mut done = 0;
        while done < len {
            if current_is_exiting() {
                return -1;
            }
            let mut state = self.state.exclusive_access();
            if !state.read_open {
                break;
            }
            let count = (len - done).min(CAPACITY - state.len);
            if count == 0 {
                drop(state);
                suspend_current_and_run_next();
                continue;
            }
            let mut data = [0; CAPACITY];
            let Some(start) = addr.checked_add(done) else {
                break;
            };
            if !read_user_bytes(current_user_token(), start, &mut data[..count]) {
                break;
            }
            let tail = (state.head + state.len) % CAPACITY;
            for (i, &byte) in data[..count].iter().enumerate() {
                state.data[(tail + i) % CAPACITY] = byte;
            }
            state.len += count;
            done += count;
        }
        if len != 0 && done == 0 {
            -1
        } else {
            done as isize
        }
    }
}
