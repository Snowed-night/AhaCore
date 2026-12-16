//! 阻塞管道。等待读写条件时释放缓冲区借用，端点关闭时唤醒对端。
use super::linux::O_NONBLOCK;
use super::File;
use crate::{
    mm::read_user_bytes,
    sync::UPSafeCell,
    task::{
        block_current_and_run_next, current_is_exiting, current_process, current_user_token,
        WaitQueue,
    },
};
use alloc::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Weak},
    vec::Vec,
};
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

const CAPACITY: usize = 512;
const ATOMIC_WRITE: usize = 64;
const PIPE_BUF: usize = 4096;
const LINUX_CAPACITY: usize = 16 * PIPE_BUF;
pub(crate) const O_DIRECT: usize = 0x4000;

struct PipeState {
    id: usize,
    data: Vec<u8>,
    capacity: usize,
    linux: bool,
    packets: Option<VecDeque<usize>>,
    head: usize,
    len: usize,
    read_open: usize,
    write_open: usize,
    readers: WaitQueue,
    writers: WaitQueue,
}

impl PipeState {
    fn space(&self) -> usize {
        match &self.packets {
            Some(q) => self.capacity - q.len() * PIPE_BUF,
            None => self.capacity - self.len,
        }
    }

    // 首次读写时才分配管道缓冲区。
    // 空管道只需保存端点和等待队列。
    fn resize(&mut self, capacity: usize) -> Result<(), isize> {
        let mut data = Vec::new();
        data.try_reserve_exact(capacity).map_err(|_| -12isize)?;
        data.resize(capacity, 0);
        if self.len != 0 {
            let first = self.len.min(self.capacity - self.head);
            data[..first].copy_from_slice(&self.data[self.head..self.head + first]);
            data[first..self.len].copy_from_slice(&self.data[..self.len - first]);
        }
        self.data = data;
        self.capacity = capacity;
        self.head = 0;
        Ok(())
    }
}

/// IPC pipe
pub struct Pipe {
    reader: bool,
    writer: bool,
    named: Option<(u32, Arc<()>)>,
    nonblock: AtomicBool,
    state: Arc<UPSafeCell<PipeState>>,
}

fn channel(linux: bool, packet: bool) -> Arc<UPSafeCell<PipeState>> {
    static NEXT: AtomicUsize = AtomicUsize::new(1);
    Arc::new(unsafe {
        UPSafeCell::new(PipeState {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            data: Vec::new(),
            capacity: if linux { LINUX_CAPACITY } else { CAPACITY },
            linux,
            packets: packet.then(VecDeque::new),
            head: 0,
            len: 0,
            read_open: 0,
            write_open: 0,
            readers: WaitQueue::new(),
            writers: WaitQueue::new(),
        })
    })
}

/// 依次返回读端和写端。
pub fn make_pipe() -> (Arc<Pipe>, Arc<Pipe>) {
    let state = channel(false, false);
    let reader = Pipe::endpoint(state.clone(), 0, None);
    let writer = Pipe::endpoint(state, 1, None);
    crate::eval::pipe_fd::register(&reader, &writer);
    (reader, writer)
}

pub(crate) fn make_linux_pipe(flags: usize) -> (Arc<Pipe>, Arc<Pipe>) {
    let state = channel(true, flags & O_DIRECT != 0);
    (
        Pipe::endpoint(state.clone(), flags, None),
        Pipe::endpoint(state, flags | 1, None),
    )
}

lazy_static::lazy_static! {
    // 只由打开的端点持有队列，全部关闭后再次打开从空队列开始。
    static ref NAMED: UPSafeCell<BTreeMap<u32,Weak<UPSafeCell<PipeState>>>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
}

pub(crate) fn open_fifo(id: u32, pin: Arc<()>, flags: usize) -> Result<Arc<Pipe>, isize> {
    let state = {
        let mut map = NAMED.exclusive_access();
        map.retain(|_, weak| weak.strong_count() != 0);
        let state = map
            .get(&id)
            .and_then(Weak::upgrade)
            .unwrap_or_else(|| channel(true, false));
        map.insert(id, Arc::downgrade(&state));
        state
    };
    let endpoint = Pipe::endpoint(state.clone(), flags, Some((id, pin)));
    let state = state.exclusive_access();
    if flags & O_NONBLOCK != 0 {
        if state.read_open == 0 {
            drop(state);
            return Err(-6);
        }
    } else if state.read_open == 0 || state.write_open == 0 {
        endpoint.wait(state, endpoint.reader, 0)?;
    }
    Ok(endpoint)
}

impl Pipe {
    fn endpoint(
        state: Arc<UPSafeCell<PipeState>>,
        flags: usize,
        named: Option<(u32, Arc<()>)>,
    ) -> Arc<Self> {
        let reader = flags & 3 != 1;
        let writer = flags & 3 != 0;
        {
            let mut inner = state.exclusive_access();
            if reader {
                inner.read_open += 1;
                inner.writers.wake_all();
            }
            if writer {
                inner.write_open += 1;
                inner.readers.wake_all();
            }
        }
        Arc::new(Self {
            reader,
            writer,
            state,
            named,
            nonblock: AtomicBool::new(flags & O_NONBLOCK != 0),
        })
    }

    fn wait(
        &self,
        mut state: core::cell::RefMut<'_, PipeState>,
        read: bool,
        need: usize,
    ) -> Result<(), isize> {
        let linux = state.linux;
        let alarm = if linux {
            super::linux::wait_timeout(None)?
        } else {
            None
        };
        if read {
            state.readers.register(need);
        } else {
            state.writers.register(need);
        }
        drop(state);
        if let Some(ms) = alarm {
            crate::timer::sleep(ms);
        } else {
            block_current_and_run_next();
        }
        if linux {
            // 信号或定时器可能先于管道对端唤醒本线程。
            let mut state = self.state.exclusive_access();
            if read {
                state.readers.unregister_current();
            } else {
                state.writers.unregister_current();
            }
            super::linux::wait_timeout(None)?;
        }
        Ok(())
    }

    pub(crate) fn pipe_id(&self) -> usize {
        self.state.exclusive_access().id
    }

    pub(crate) fn inode(&self) -> Option<u32> {
        self.named.as_ref().map(|f| f.0)
    }

    pub(crate) fn set_flags(&self, flags: usize) -> Result<(), isize> {
        let mut state = self.state.exclusive_access();
        let packets = flags & O_DIRECT != 0;
        if self.writer && packets != state.packets.is_some() {
            if state.len != 0 {
                return Err(-16);
            }
            state.packets = packets.then(VecDeque::new);
        }
        self.nonblock
            .store(flags & O_NONBLOCK != 0, Ordering::Relaxed);
        Ok(())
    }

    pub(crate) fn set_capacity(&self, size: usize) -> Result<usize, isize> {
        if size > (1 << 20) {
            return Err(-1);
        }
        let size = size.max(PIPE_BUF).next_power_of_two();
        let mut state = self.state.exclusive_access();
        if size < state.capacity - state.space() {
            return Err(-16);
        }
        if size != state.capacity {
            state.resize(size)?;
            let free = state.space();
            state.writers.wake_fitting(free);
        }
        Ok(size)
    }

    pub(crate) fn status(&self) -> (u16, usize, usize) {
        let state = self.state.exclusive_access();
        let mut ready = 0;
        if self.reader && state.len > 0 {
            ready |= 1;
        }
        if self.writer && state.space() != 0 {
            ready |= 4;
        }
        if self.reader && state.write_open == 0 {
            ready |= 16;
        }
        if self.writer && state.read_open == 0 {
            ready |= 8;
        }
        (ready, state.len, state.capacity)
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let mut state = self.state.exclusive_access();
        if self.reader {
            state.read_open -= 1;
            if state.read_open == 0 {
                state.writers.wake_all();
            }
        }
        if self.writer {
            state.write_open -= 1;
            if state.write_open == 0 {
                state.readers.wake_all();
            }
        }
    }
}

impl File for Pipe {
    fn pipe(&self) -> Option<&Self> {
        Some(self)
    }

    fn is_disk_file(&self) -> bool {
        self.named.is_some()
    }

    fn flags(&self) -> usize {
        let access = if self.reader && self.writer {
            2
        } else {
            usize::from(!self.reader)
        };
        let direct = if self.writer && self.state.exclusive_access().packets.is_some() {
            O_DIRECT
        } else {
            0
        };
        access
            | direct
            | if self.nonblock.load(Ordering::Relaxed) {
                O_NONBLOCK
            } else {
                0
            }
    }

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
                // Linux 读端取走已有数据即可返回，不等待写端关闭。
                if state.write_open == 0 || (done != 0 && state.linux) {
                    break;
                }
                if self.nonblock.load(Ordering::Relaxed) {
                    return if done == 0 { -11 } else { done as isize };
                }
                if let Err(e) = self.wait(state, true, 0) {
                    return if done == 0 { e } else { done as isize };
                }
                continue;
            }
            let packet = state.packets.as_ref().and_then(|q| q.front().copied());
            let count = packet.unwrap_or(state.len).min(len - done);
            let first = count.min(state.capacity - state.head);
            let Some(start) = addr.checked_add(done) else {
                break;
            };
            let Some(next) = start.checked_add(first) else {
                break;
            };
            let copied = {
                let p = current_process();
                let mut inner = p.inner_exclusive_access();
                let mem = &mut inner.memory_set;
                mem.copy_to_user(start, &state.data[state.head..state.head + first])
                    && (count == first || mem.copy_to_user(next, &state.data[..count - first]))
            };
            if !copied {
                state.readers.wake_one();
                return if done == 0 {
                    if state.linux {
                        -14
                    } else {
                        -1
                    }
                } else {
                    done as isize
                };
            }
            // 按包读取时，丢弃当前包中未读完的字节。
            let consumed = packet.unwrap_or(count);
            if let Some(queue) = state.packets.as_mut() {
                queue.pop_front();
            }
            state.head = (state.head + consumed) % state.capacity;
            state.len -= consumed;
            let free = state.space();
            state.writers.wake_fitting(free);
            if state.len != 0 {
                state.readers.wake_one();
            }
            done += count;
            if packet.is_some() {
                break;
            }
        }
        done as isize
    }

    fn write(&self, addr: usize, len: usize) -> isize {
        if !self.writer {
            return -1;
        }
        let mut done = 0;
        while done < len {
            if current_is_exiting() {
                return -1;
            }
            let mut state = self.state.exclusive_access();
            if state.read_open == 0 {
                if done == 0 && state.linux {
                    current_process().inner_exclusive_access().pending |= 1 << 12;
                    return -32;
                }
                break;
            }
            let atomic = if state.linux { PIPE_BUF } else { ATOMIC_WRITE };
            let packet = state.packets.is_some();
            let needed = if packet {
                PIPE_BUF
            } else if len <= atomic {
                len
            } else {
                1
            };
            let free = state.space();
            if free < needed {
                if self.nonblock.load(Ordering::Relaxed) {
                    return if done == 0 { -11 } else { done as isize };
                }
                if let Err(e) = self.wait(state, false, needed) {
                    return if done == 0 { e } else { done as isize };
                }
                continue;
            }
            let capacity = state.capacity;
            if state.data.is_empty() && state.resize(capacity).is_err() {
                return if done == 0 { -12 } else { done as isize };
            }
            let count = (len - done).min(if packet { PIPE_BUF } else { free });
            let Some(start) = addr.checked_add(done) else {
                break;
            };
            let tail = (state.head + state.len) % capacity;
            let first = count.min(capacity - tail);
            let Some(next) = start.checked_add(first) else {
                break;
            };
            let token = current_user_token();
            if !read_user_bytes(token, start, &mut state.data[tail..tail + first])
                || (count != first
                    && !read_user_bytes(token, next, &mut state.data[..count - first]))
            {
                state.writers.wake_fitting(free);
                return if done == 0 {
                    if state.linux {
                        -14
                    } else {
                        -1
                    }
                } else {
                    done as isize
                };
            }
            if let Some(queue) = state.packets.as_mut() {
                queue.push_back(count);
            }
            state.len += count;
            done += count;
            state.readers.wake_one();
            if done == len {
                let free = state.space();
                state.writers.wake_fitting(free);
            }
        }
        if len != 0 && done == 0 {
            -1
        } else {
            done as isize
        }
    }
}
