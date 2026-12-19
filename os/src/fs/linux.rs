//! dup 和 fork 共享打开文件的偏移，指定位置的读写不改变偏移。
use super::{durable::FILESYSTEM, File};
use crate::{
    mm::read_user_bytes,
    sync::SleepRwLock,
    task::{current_process, current_user_token},
};
use alloc::{sync::Arc, vec};
use core::sync::atomic::{AtomicUsize, Ordering};
use easy_fs::{DurableFs, IoError};

pub(crate) const O_PATH: usize = 0x200000;
pub(crate) const O_APPEND: usize = 0x400;
pub(crate) const O_NONBLOCK: usize = 0x800;

pub(crate) fn io_error(error: IoError) -> isize {
    match error {
        IoError::NoSpace => -28,
        IoError::Invalid => -22,
        IoError::Unsupported => -95,
        _ => -5,
    }
}

pub(crate) fn storage() -> Result<&'static SleepRwLock<DurableFs>, isize> {
    FILESYSTEM.as_ref().ok_or(-19)
}

// DurableFs 负责类型、链接数和内容。额外的文件属性只在本次启动内有效。
// 按 inode 保存属性，使同一文件的多个硬链接看到相同的变化。
#[derive(Clone, Copy, Default)]
pub(crate) struct Attributes {
    pub mode: Option<u32>,
    pub fifo: bool,
    pub uid: u32,
    pub gid: u32,
    pub times: [[usize; 2]; 3], // access, modification, status change
}

lazy_static::lazy_static! {
    static ref ATTRS: crate::sync::UPSafeCell<alloc::collections::BTreeMap<u32, Attributes>> =
        unsafe { crate::sync::UPSafeCell::new(alloc::collections::BTreeMap::new()) };
}

pub(crate) fn now() -> [usize; 2] {
    let t = crate::syscall::linux::wall();
    [t / 1_000_000, t % 1_000_000 * 1000]
}

/// 睡眠前先检查进程和线程的待处理信号。
/// 设置了 ITIMER_REAL 时，即使管道对端没有活动也要按时唤醒。
pub(crate) fn wait_timeout(mask: Option<u64>) -> Result<Option<usize>, isize> {
    let process = current_process();
    let inner = process.inner_exclusive_access();
    if inner.exiting.is_some() {
        return Err(-4);
    }
    let task = crate::task::current_task().unwrap();
    let thread = task.inner_exclusive_access();
    let mask = mask.unwrap_or(if task.tid == 0 {
        inner.signal_mask
    } else {
        thread.signal_mask
    }) & !((1 << 8) | (1 << 18));
    let ignored = |sig: usize| {
        let handler = inner.actions.get(&sig).map_or(0, |action| action[0]);
        handler == 1 || (handler == 0 && matches!(sig, 17 | 18 | 23 | 28))
    };
    let mut ready = (inner.pending | thread.pending) & !mask;
    while ready != 0 {
        let sig = ready.trailing_zeros() as usize + 1;
        if !ignored(sig) {
            return Err(-4);
        }
        ready &= ready - 1;
    }
    let alarm = inner.timer[0];
    if alarm == 0 || mask & (1 << 13) != 0 || ignored(14) {
        return Ok(None);
    }
    let now = crate::timer::get_time_us();
    if alarm <= now {
        return Err(-4);
    }
    Ok(Some((alarm - now).div_ceil(1000)))
}

pub(crate) fn attrs(inode: u32) -> Option<Attributes> {
    ATTRS.exclusive_access().get(&inode).copied()
}

pub(crate) fn change(inode: u32, f: impl FnOnce(&mut Attributes)) {
    let mut map = ATTRS.exclusive_access();
    f(map.entry(inode).or_default())
}

pub(crate) fn created(inode: u32, mode: usize) {
    let (mask, uid, gid) = {
        let process = current_process();
        let inner = process.inner_exclusive_access();
        (inner.umask, inner.credentials.uid.fs, inner.credentials.gid.fs)
    };
    let mode = (mode & !mask & 0o7777) as u32;
    change(inode, |meta| {
        meta.times = [now(); 3];
        meta.mode = Some(mode);
        meta.fifo = false;
        meta.uid = uid;
        meta.gid = gid;
    });
}

pub(crate) fn modified(inode: u32) {
    let t = now();
    change(inode, |meta| {
        meta.times[1] = t;
        meta.times[2] = t;
    });
}

pub(crate) enum Source {
    Disk { inode: u32, _pin: Arc<()> },
    Asset(usize, &'static [u8]),
    Device(usize),
    TaskDirectory(usize, alloc::sync::Weak<crate::task::ProcessControlBlock>),
    Snapshot(usize, alloc::vec::Vec<u8>),
}

/// 同一个打开文件对象的所有描述符共享读写位置。
pub struct LinuxFile {
    pub(crate) source: Source,
    pub(crate) cursor: SleepRwLock<usize>,
    flags: AtomicUsize,
}

impl LinuxFile {
    pub(crate) fn new(source: Source, flags: usize) -> Self {
        Self {
            source,
            cursor: SleepRwLock::new(0),
            flags: AtomicUsize::new(flags),
        }
    }

    pub(crate) fn set_flags(&self, flags: usize) {
        let change = O_APPEND | O_NONBLOCK;
        self.flags.store(
            (self.flags() & !change) | (flags & change),
            Ordering::Relaxed,
        );
    }

    pub(crate) fn seek(&self, offset: isize, whence: usize) -> Result<usize, isize> {
        if self.flags() & O_PATH != 0 {
            return Err(-9);
        }
        if let Source::Device(_) = self.source {
            return Ok(0);
        }
        self.cursor.write(|pos| {
            if whence == 3 || whence == 4 {
                let offset = usize::try_from(offset).map_err(|_| -6isize)?;
                let data = whence == 3;
                *pos = if let Source::Disk { inode, .. } = self.source {
                    storage()?
                        .read(|fs| fs.seek_extent(inode, offset, data))
                        .map_err(io_error)?
                        .ok_or(-6isize)?
                } else {
                    // 只读资源由连续的字节数组提供，末尾为唯一空洞。
                    let len = self.len()?;
                    if offset >= len {
                        return Err(-6);
                    }
                    if data { offset } else { len }
                };
                return Ok(*pos);
            }
            let base = match whence {
                0 => 0,
                1 => *pos,
                2 => self.len()?,
                _ => return Err(-22),
            };
            let next = base
                .checked_add_signed(offset)
                .filter(|x| *x <= isize::MAX as usize)
                .ok_or(-22isize)?;
            *pos = next;
            Ok(next)
        })
    }

    pub(crate) fn transfer(
        &self,
        addr: usize,
        len: usize,
        offset: &mut usize,
        write: bool,
    ) -> isize {
        if len == 0 {
            return 0;
        }
        if write && matches!(self.source, Source::Device(3 | 5)) {
            return len as isize;
        }
        let mut buf = vec![0u8; len.min(4096)];
        let mut done = 0;
        let result = (|| -> Result<(), isize> {
            while done < len {
                let count = (len - done).min(buf.len());
                let start = addr.checked_add(done).ok_or(-14isize)?;
                let n = if write {
                    if !read_user_bytes(current_user_token(), start, &mut buf[..count]) {
                        return Err(-14);
                    }
                    self.write_at(offset, &buf[..count])?
                } else {
                    let n = self.pread(*offset, &mut buf[..count])?;
                    if n != 0
                        && !current_process()
                            .inner_exclusive_access()
                            .memory_set
                            .copy_to_user(start, &buf[..n])
                    {
                        return Err(-14);
                    }
                    n
                };
                done += n;
                *offset += n;
                if n < count {
                    break;
                }
            }
            Ok(())
        })();
        if done == 0 {
            result.err().unwrap_or(0)
        } else {
            done as isize
        }
    }

    fn write_at(&self, offset: &mut usize, src: &[u8]) -> Result<usize, isize> {
        if self.flags() & O_PATH != 0 || self.flags() & 3 == 0 {
            return Err(-9);
        }
        let inode = match self.source {
            Source::Disk { inode, .. } => inode,
            Source::Asset(..) | Source::Snapshot(..) => return Err(-30),
            Source::TaskDirectory(..) => return Err(-21),
            Source::Device(3 | 5) => return Ok(src.len()),
            Source::Device(_) => return Err(-95),
        };
        storage()?.write(|fs| {
            let (kind, size, _) = fs.metadata(inode).map_err(io_error)?;
            if kind != 8 {
                return Err(-21);
            }
            if self.flags() & O_APPEND != 0 {
                *offset = size;
            }
            // 跨过 EOF 时，空洞、目标数据和文件长度在同一笔日志中提交。
            let n = fs.write_at(inode, *offset, src).map_err(io_error)?;
            if n > 0 {
                modified(inode);
            }
            Ok(n)
        })
    }
}

impl File for LinuxFile {
    fn linux(&self) -> Option<&Self> {
        Some(self)
    }
    fn flags(&self) -> usize {
        self.flags.load(Ordering::Relaxed)
    }
    fn is_disk_file(&self) -> bool {
        matches!(self.source, Source::Disk { .. })
    }
    fn len(&self) -> Result<usize, isize> {
        match self.source {
            Source::Disk { inode, .. } => {
                let (kind, len, _) = storage()?.read(|fs| fs.metadata(inode)).map_err(io_error)?;
                if kind != 8 {
                    return Err(-19);
                }
                Ok(len)
            }
            Source::Asset(_, bytes) => Ok(bytes.len()),
            Source::Device(_) | Source::Snapshot(..) | Source::TaskDirectory(..) => Err(-19),
        }
    }
    fn pread(&self, offset: usize, dst: &mut [u8]) -> Result<usize, isize> {
        if self.flags() & O_PATH != 0 || self.flags() & 3 == 1 {
            return Err(-9);
        }
        match self.source {
            Source::Disk { inode, .. } => storage()?.read(|fs| {
                let n = fs.read_at(inode, offset, dst).map_err(|error| {
                    if error == IoError::Invalid {
                        -21
                    } else {
                        io_error(error)
                    }
                })?;
                if n != 0 {
                    change(inode, |meta| meta.times[0] = now());
                }
                Ok(n)
            }),
            Source::TaskDirectory(..) => Err(-21),
            Source::Snapshot(_, ref bytes) => {
                let rest = bytes.get(offset..).unwrap_or_default();
                let n = dst.len().min(rest.len());
                dst[..n].copy_from_slice(&rest[..n]);
                Ok(n)
            }
            Source::Asset(_, bytes) => {
                if offset >= bytes.len() {
                    return Ok(0);
                }
                let n = (bytes.len() - offset).min(dst.len());
                dst[..n].copy_from_slice(&bytes[offset..offset + n]);
                Ok(n)
            }
            Source::Device(5) => {
                dst.fill(0);
                Ok(dst.len())
            }
            Source::Device(3) => Ok(0),
            Source::Device(8 | 9) => {
                // 与 getrandom 共用本次启动的随机字节池。
                let bytes = crate::loader::random_bytes(dst.len()).ok_or(-11isize)?;
                dst.copy_from_slice(bytes);
                Ok(bytes.len())
            }
            Source::Device(_) => Err(-95),
        }
    }
    fn pwrite(&self, mut offset: usize, src: &[u8]) -> Result<usize, isize> {
        self.write_at(&mut offset, src)
    }
    fn read(&self, addr: usize, len: usize) -> isize {
        self.cursor
            .write(|pos| self.transfer(addr, len, pos, false))
    }
    fn write(&self, addr: usize, len: usize) -> isize {
        self.cursor.write(|pos| self.transfer(addr, len, pos, true))
    }
}
