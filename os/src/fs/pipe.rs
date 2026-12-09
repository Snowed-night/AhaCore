//! 阻塞管道。等待读写条件时释放缓冲区借用，端点关闭时唤醒对端。
use super::File;
use crate::{
    mm::read_user_bytes,
    sync::UPSafeCell,
    task::{
        block_current_and_run_next, current_is_exiting, current_process, current_user_token,
        suspend_current_and_run_next, WaitQueue,
    },
};
use alloc::sync::Arc;

const CAPACITY: usize = 512;
const ATOMIC_WRITE: usize = 64;

struct PipeState {
    data: [u8; CAPACITY],
    head: usize,
    len: usize,
    read_open: bool,
    write_open: bool,
    readers: WaitQueue,
    writers: WaitQueue,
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
            readers: WaitQueue::new(),
            writers: WaitQueue::new(),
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
            state.writers.wake_all();
        } else {
            state.write_open = false;
            state.readers.wake_all();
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
                if cfg!(pipe_mode = "poll") {
                    drop(state);
                    suspend_current_and_run_next();
                } else {
                    state.readers.register(0);
                    drop(state);
                    block_current_and_run_next();
                }
                continue;
            }
            let count = state.len.min(len - done);
            let mut data = [0; CAPACITY];
            if cfg!(pipe_copy = "byte") {
                for (offset, dest) in data[..count].iter_mut().enumerate() {
                    *dest = state.data[(state.head + offset) % CAPACITY];
                }
            } else {
                let first = count.min(CAPACITY - state.head);
                data[..first].copy_from_slice(&state.data[state.head..state.head + first]);
                data[first..count].copy_from_slice(&state.data[..count - first]);
            }
            let Some(start) = addr.checked_add(done) else {
                break;
            };
            if !current_process()
                .inner_exclusive_access()
                .memory_set
                .copy_to_user(start, &data[..count])
            {
                state.readers.wake_one();
                return if done == 0 { -1 } else { done as isize };
            }
            state.head = (state.head + count) % CAPACITY;
            state.len -= count;
            let free = CAPACITY - state.len;
            state.writers.wake_fitting(free);
            if state.len != 0 {
                state.readers.wake_one();
            }
            done += count;
        }
        done as isize
    }

    fn write(&self, addr: usize, len: usize) -> isize {
        if self.reader {
            return -1;
        }
        let needed = if len <= ATOMIC_WRITE { len } else { 1 };
        let mut done = 0;
        while done < len {
            if current_is_exiting() {
                return -1;
            }
            let mut state = self.state.exclusive_access();
            if !state.read_open {
                break;
            }
            let free = CAPACITY - state.len;
            if free < needed {
                if cfg!(pipe_mode = "poll") {
                    drop(state);
                    suspend_current_and_run_next();
                } else {
                    state.writers.register(needed);
                    drop(state);
                    block_current_and_run_next();
                }
                continue;
            }
            let count = (len - done).min(free);
            let mut data = [0; CAPACITY];
            let Some(start) = addr.checked_add(done) else {
                break;
            };
            if !read_user_bytes(current_user_token(), start, &mut data[..count]) {
                state.writers.wake_fitting(free);
                break;
            }
            let tail = (state.head + state.len) % CAPACITY;
            if cfg!(pipe_copy = "byte") {
                for (offset, source) in data[..count].iter().enumerate() {
                    state.data[(tail + offset) % CAPACITY] = *source;
                }
            } else {
                let first = count.min(CAPACITY - tail);
                state.data[tail..tail + first].copy_from_slice(&data[..first]);
                state.data[..count - first].copy_from_slice(&data[first..count]);
            }
            state.len += count;
            done += count;
            state.readers.wake_one();
            if done == len {
                state.writers.wake_fitting(free - count);
            }
        }
        if len != 0 && done == 0 {
            -1
        } else {
            done as isize
        }
    }
}
