//! 处理 RV64 内存系统调用。在文件读写前释放进程控制块的借用。
use crate::config::PAGE_SIZE;
use crate::mm::{available_frames, frame_alloc};
use crate::task::current_process;
use alloc::{sync::Arc, vec::Vec};

const ENOMEM: isize = -12;
const EINVAL: isize = -22;
const MAP_PRIVATE: usize = 2;
const MAP_FIXED: usize = 0x10;
const MAP_ANONYMOUS: usize = 0x20;
const MAP_FIXED_NOREPLACE: usize = 0x100000;

pub(super) fn dispatch(id: usize, a: [usize; 6]) -> Option<isize> {
    let result = match id {
        194 => shmget(a[0] as i32, a[1], a[2]),
        195 => shmctl(a[0], a[1], a[2]),
        196 => shmat(a[0], a[1], a[2]),
        197 => current_process()
            .inner_exclusive_access()
            .memory_set
            .linux_shmdt(a[0]),
        214 => return Some(current_process().linux_brk(a[0])),
        215 => unmap(a[0], a[1]),
        216 => remap(a),
        222 => mmap(a),
        226 => current_process()
            .inner_exclusive_access()
            .memory_set
            .linux_protect(a[0], a[1], a[2]),
        227 => msync(a[0], a[1], a[2]),
        // Linux 映射不进入课程匿名页置换队列，锁定时先为零页分配私有页帧。
        228 => lock(a[0], a[1], 0),
        229 => lock(a[0], a[1], 1),
        230 if a[0] & !7 != 0 || a[0] & 3 == 0 => Err(EINVAL),
        230 | 231 => current_process()
            .inner_exclusive_access()
            .memory_set
            .linux_lock_all(if id == 230 { a[0] } else { 0 }),
        232 => mincore(a[0], a[1], a[2]),
        233 => advise(a[0], a[1], a[2]),
        284 => lock(a[0], a[1], a[2]),
        _ => return None,
    };
    Some(result.map(|n| n as isize).unwrap_or_else(|e| e))
}

fn page_len(len: usize) -> Result<usize, isize> {
    if len == 0 {
        return Err(EINVAL);
    }
    len.checked_add(PAGE_SIZE - 1)
        .map(|n| n & !(PAGE_SIZE - 1))
        .ok_or(ENOMEM)
}

fn mmap([hint, len, prot, flags, fd, offset]: [usize; 6]) -> Result<usize, isize> {
    if offset % PAGE_SIZE != 0 {
        return Err(EINVAL);
    }
    let shared = flags & 3 != MAP_PRIVATE;
    // 先解析文件描述符，再检查映射长度。
    // 映射参数有效后才检查文件访问权限。
    if flags & MAP_ANONYMOUS == 0 && super::fs::file(fd).is_none() {
        return Err(-9);
    }
    let len = page_len(len)?;
    if prot & !7 != 0 || flags & 3 == 0 {
        return Err(EINVAL);
    }
    let file = if flags & MAP_ANONYMOUS == 0 {
        Some(super::linux_fs::mapping_file(fd, shared && prot & 2 != 0)?)
    } else {
        None
    };
    if file.is_some()
        && offset
            .checked_add(len)
            .filter(|end| *end <= isize::MAX as usize)
            .is_none()
    {
        return Err(-75);
    }
    let fixed = flags & (MAP_FIXED | MAP_FIXED_NOREPLACE) != 0;
    let process = current_process();
    let addr = process.inner_exclusive_access().memory_set.linux_map_addr(
        hint,
        len,
        fixed,
        flags & MAP_FIXED_NOREPLACE != 0,
    )?;
    if fixed {
        flush(addr, len)?;
    }
    let count = len / PAGE_SIZE;
    if count > available_frames() {
        return Err(ENOMEM);
    }
    {
        let mut inner = process.inner_exclusive_access();
        inner
            .memory_set
            .linux_check_mapping(addr, len, 0, inner.as_limit[0])?;
        if !shared && file.is_none() && flags & (0x2000 | 0x8000) == 0 {
            if let Some(zero) = inner.memory_set.linux_zero() {
                return inner.memory_set.linux_install(
                    addr,
                    prot,
                    false,
                    None,
                    0,
                    alloc::vec![zero; count],
                );
            }
        }
    }
    // exec 后重新打开文件时，仍需找到原有的共享物理页。
    // 跨进程等待和唤醒也使用这个物理页标识。
    let shared_inode = if shared {
        file.as_ref()
            .and_then(|f| f.linux())
            .and_then(|f| match &f.source {
                crate::fs::linux::Source::Disk { inode, .. } => Some(*inode),
                _ => None,
            })
    } else {
        None
    };
    if shared_inode.is_some() {
        SHARED_FILE
            .exclusive_access()
            .retain(|_, page| page.strong_count() > 0);
    }
    let mut frames = Vec::with_capacity(count);
    for i in 0..count {
        let key = shared_inode.map(|id| (id, offset + i * PAGE_SIZE));
        if let Some(page) = key.and_then(|k| {
            SHARED_FILE
                .exclusive_access()
                .get(&k)
                .and_then(|w| w.upgrade())
        }) {
            frames.push(page);
            continue;
        }
        let frame = frame_alloc().ok_or(ENOMEM)?;
        if let Some(f) = &file {
            let mut dest = frame.ppn.get_bytes_array();
            let mut pos = offset + i * PAGE_SIZE;
            while !dest.is_empty() {
                let n = f.pread(pos, dest)?;
                if n == 0 {
                    break;
                }
                pos += n;
                dest = &mut dest[n..];
            }
        }
        let mut frame = Arc::new(frame);
        if let Some(k) = key {
            let mut pages = SHARED_FILE.exclusive_access();
            if let Some(found) = pages.get(&k).and_then(|p| p.upgrade()) {
                frame = found;
            } else {
                pages.insert(k, Arc::downgrade(&frame));
            }
        }
        frames.push(frame);
    }
    let mut inner = process.inner_exclusive_access();
    // 文件 I/O 可能阻塞，恢复时同进程其他线程可能已改变映射或限额。
    inner
        .memory_set
        .linux_check_mapping(addr, len, 0, inner.as_limit[0])?;
    inner
        .memory_set
        .linux_install(addr, prot, shared, file, offset, frames)
}

fn unmap(addr: usize, len: usize) -> Result<usize, isize> {
    let len = page_len(len)?;
    flush(addr, len)?;
    current_process()
        .inner_exclusive_access()
        .memory_set
        .linux_unmap(addr, len)
}

fn msync(addr: usize, len: usize, flags: usize) -> Result<usize, isize> {
    if flags & !7 != 0 || flags & 5 == 5 {
        return Err(EINVAL);
    }
    current_process()
        .inner_exclusive_access()
        .memory_set
        .linux_mapped(addr, len)?;
    flush(addr, len)?;
    Ok(0)
}

fn flush(addr: usize, len: usize) -> Result<(), isize> {
    let process = current_process();
    let dirty = process
        .inner_exclusive_access()
        .memory_set
        .linux_dirty(addr, len)?;
    if dirty.is_empty() {
        return Ok(());
    }
    for (file, pos, frame) in dirty {
        let count = file.len()?.saturating_sub(pos).min(PAGE_SIZE);
        let mut done = 0;
        while done < count {
            let n = file.pwrite(pos + done, &frame.ppn.get_bytes_array()[done..count])?;
            if n == 0 {
                return Err(-5);
            }
            done += n;
        }
    }
    process
        .inner_exclusive_access()
        .memory_set
        .linux_clean(addr, len);
    Ok(())
}

pub(crate) fn flush_all() {
    if let Err(errno) = flush(0, 1usize << 38) {
        warn!("MAP_SHARED writeback failed: {}", errno);
    }
}

fn remap([addr, old, len, flags, target, _]: [usize; 6]) -> Result<usize, isize> {
    if flags & !3 != 0 || flags == 2 || addr % PAGE_SIZE != 0 {
        return Err(EINVAL);
    }
    let old = page_len(old)?;
    let len = page_len(len)?;
    if flags & 2 != 0 {
        flush(target, len)?;
    }
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let limit = inner.as_limit[0];
    inner
        .memory_set
        .linux_remap(addr, old, len, flags, target, limit)
}

fn lock(addr: usize, len: usize, flags: usize) -> Result<usize, isize> {
    if flags & !1 != 0 {
        return Err(EINVAL);
    }
    if len != 0 {
        let start = addr & !(PAGE_SIZE - 1);
        let size = len.checked_add(addr - start).ok_or(EINVAL)?;
        let process = current_process();
        let mut inner = process.inner_exclusive_access();
        inner.memory_set.linux_mapped(start, size)?;
        if flags == 0 {
            inner.memory_set.linux_populate(start, size)?;
        }
    }
    Ok(0)
}

fn mincore(addr: usize, len: usize, dest: usize) -> Result<usize, isize> {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    let status = inner.memory_set.linux_mincore(addr, len)?;
    if !status.is_empty() && !inner.memory_set.copy_to_user(dest, &status) {
        return Err(-14);
    }
    Ok(0)
}

fn advise(addr: usize, len: usize, advice: usize) -> Result<usize, isize> {
    let process = current_process();
    let mut inner = process.inner_exclusive_access();
    inner.memory_set.linux_mapped(addr, len)?;
    match advice {
        0..=2 => Ok(0), // Access-pattern hints.
        3 => inner.memory_set.linux_populate(addr, len),
        4 if len == 0 => Ok(0),
        4 => inner.memory_set.linux_discard(addr, len),
        _ => Err(EINVAL),
    }
}

// System V 共享段与匿名共享映射共用页帧引用和 SHARED 标记。
// IPC_RMID 删除段标识，已经建立的映射继续有效。
use crate::{mm::FrameTracker, sync::UPSafeCell};
use alloc::collections::BTreeMap;
use core::sync::atomic::{AtomicUsize, Ordering};

struct Segment {
    key: i32,
    size: usize,
    mode: usize,
    creator: usize,
    frames: Vec<Arc<FrameTracker>>,
}

lazy_static::lazy_static! {
    static ref SHARED_FILE:UPSafeCell<BTreeMap<(u32,usize),alloc::sync::Weak<FrameTracker>>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
    static ref SEGMENTS: UPSafeCell<BTreeMap<usize,Segment>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
}

pub(super) const SHMMNI: usize = 4096;

pub(super) fn sysvipc_shm() -> Vec<u8> {
    use core::fmt::Write;
    let mut data = alloc::string::String::from(
        "key shmid perms size cpid lpid nattch uid gid cuid cgid atime dtime ctime rss swap\n",
    );
    let segments = SEGMENTS.exclusive_access();
    for (&id, s) in segments.iter() {
        let n = Arc::strong_count(&s.frames[0]) - 1;
        let _ = writeln!(
            data,
            "{} {} {:o} {} {} 0 {} 0 0 0 0 0 0 0 {} 0",
            s.key,
            id,
            s.mode,
            s.size,
            s.creator,
            n,
            s.frames.len() * PAGE_SIZE
        );
    }
    data.into_bytes()
}

fn shmget(key: i32, size: usize, flags: usize) -> Result<usize, isize> {
    const IPC_CREAT: usize = 0o1000;
    const IPC_EXCL: usize = 0o2000;
    static NEXT_ID: AtomicUsize = AtomicUsize::new(1);
    let mut table = SEGMENTS.exclusive_access();
    if key != 0 {
        if let Some((&id, segment)) = table.iter().find(|(_, seg)| seg.key == key) {
            if flags & (IPC_CREAT | IPC_EXCL) == (IPC_CREAT | IPC_EXCL) {
                return Err(-17);
            }
            if size > segment.size {
                return Err(EINVAL);
            }
            return Ok(id);
        }
        if flags & IPC_CREAT == 0 {
            return Err(-2);
        }
    }
    if table.len() >= SHMMNI {
        return Err(-28);
    }
    if flags & 0o4000 != 0 {
        return Err(-95);
    } // No huge pages.
    let count = page_len(size)? / PAGE_SIZE;
    if count > available_frames() {
        return Err(ENOMEM);
    }
    let mut frames = Vec::with_capacity(count);
    for _ in 0..count {
        frames.push(Arc::new(frame_alloc().ok_or(ENOMEM)?));
    }
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    table.insert(
        id,
        Segment {
            key,
            size,
            mode: flags & 0o777,
            creator: current_process().getpid(),
            frames,
        },
    );
    Ok(id)
}

fn shmat(id: usize, addr: usize, flags: usize) -> Result<usize, isize> {
    const SHM_RDONLY: usize = 0x1000;
    const SHM_RND: usize = 0x2000;
    const SHM_REMAP: usize = 0x4000;
    const SHM_EXEC: usize = 0x8000;
    if flags & !0xf000 != 0 || addr == 0 && flags & SHM_REMAP != 0 {
        return Err(EINVAL);
    }
    let frames = SEGMENTS
        .exclusive_access()
        .get(&id)
        .ok_or(EINVAL)?
        .frames
        .clone();
    let len = frames.len() * PAGE_SIZE;
    let hint = if flags & SHM_RND != 0 {
        addr & !(PAGE_SIZE - 1)
    } else {
        addr
    };
    let process = current_process();
    let start = process
        .inner_exclusive_access()
        .memory_set
        .linux_map_addr(hint, len, addr != 0, flags & SHM_REMAP == 0)
        .map_err(|e| if e == -17 { EINVAL } else { e })?;
    if flags & SHM_REMAP != 0 {
        flush(start, len)?;
    }
    let mut prot = if flags & SHM_RDONLY != 0 { 1 } else { 3 };
    if flags & SHM_EXEC != 0 {
        prot |= 4;
    }
    let mut inner = process.inner_exclusive_access();
    inner
        .memory_set
        .linux_check_mapping(start, len, 0, inner.as_limit[0])?;
    inner.memory_set.linux_shmat(start, prot, frames)
}

fn shmctl(id: usize, cmd: usize, buf: usize) -> Result<usize, isize> {
    let mut table = SEGMENTS.exclusive_access();
    match cmd & !0x100 {
        0 => {
            table.remove(&id).ok_or(EINVAL)?;
        } // IPC_RMID
        2 => {
            // 按 RV64 的 shmid_ds 布局写回共享段信息。
            let seg = table.get(&id).ok_or(EINVAL)?;
            let mut data = [0u8; 112];
            data[0..4].copy_from_slice(&seg.key.to_le_bytes());
            data[20..24].copy_from_slice(&(seg.mode as u32).to_le_bytes());
            data[48..56].copy_from_slice(&seg.size.to_le_bytes());
            data[80..84].copy_from_slice(&(seg.creator as u32).to_le_bytes());
            let attachments = Arc::strong_count(&seg.frames[0]) - 1;
            data[88..96].copy_from_slice(&attachments.to_le_bytes());
            if !current_process()
                .inner_exclusive_access()
                .memory_set
                .copy_to_user(buf, &data)
            {
                return Err(-14);
            }
        }
        _ => return Err(EINVAL),
    }
    Ok(0)
}
