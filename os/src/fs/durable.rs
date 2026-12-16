//! 将普通文件和路径系统调用接入持久化 easy-fs。
use super::File;
use crate::{
    disk::device,
    mm::{read_user_bytes, read_user_cstr},
    sync::SleepRwLock,
    task::{current_process, current_user_token},
};
use alloc::sync::Arc;
use easy_fs::{DurableFs, IoError, ReadAhead};
use lazy_static::lazy_static;
use crate::eval::{fs_disk, io_driver};
use core::sync::atomic::{AtomicU32, Ordering};
use easy_fs::{Block, BlockIo};
use virtio_drivers::RequestKind;

struct ObservedDisk {
    disk: Arc<crate::disk::Disk>,
    journal_start: AtomicU32,
}

impl ObservedDisk {
    fn region(&self, sector: u32) -> fs_disk::Region {
        fs_disk::region(Some(self.journal_start.load(Ordering::Relaxed)).filter(|n| *n != 0), sector)
    }
}

impl BlockIo for ObservedDisk {
    fn read_block(&self, sector: u32, data: &mut Block) -> Result<(), IoError> {
        io_driver::begin(RequestKind::Read, sector, 1, false);
        let result = self.disk.read_block(sector, data);
        if sector == 0 && result.is_ok() {
            if let Some(start) = fs_disk::journal_start(data) {
                self.journal_start.store(start, Ordering::Relaxed);
            }
        }
        fs_disk::record_read(sector, self.region(sector), result.is_ok());
        io_driver::end(false, result.is_ok());
        result
    }

    fn write_block(&self, sector: u32, data: &Block) -> Result<(), IoError> {
        io_driver::begin(RequestKind::Write, sector, 1, false);
        let result = self.disk.write_block(sector, data);
        fs_disk::record_write(sector, data, self.region(sector), result.is_ok());
        io_driver::end(false, result.is_ok());
        result
    }

    fn write_blocks(&self, blocks: &[(u32, Block)]) -> Result<(), IoError> {
        let first = blocks.first().map_or(0, |(sector, _)| *sector);
        io_driver::begin(RequestKind::Write, first, blocks.len(), true);
        let result = self.disk.write_blocks(blocks);
        if result.is_ok() {
            for (sector, block) in blocks {
                fs_disk::record_write(*sector, block, self.region(*sector), true);
            }
        }
        fs_disk::record_batch(blocks.len(), if result.is_ok() { blocks.len() } else { 0 }, result.is_ok());
        io_driver::end(true, result.is_ok());
        result
    }

    fn flush(&self) -> Result<(), IoError> {
        io_driver::begin(RequestKind::Flush, 0, 1, false);
        let result = self.disk.flush();
        fs_disk::record_flush(result.is_ok());
        io_driver::end(false, result.is_ok());
        result
    }
}

const READ_WRITE: usize = 2;
const WRITE_ONLY: usize = 1;
const CREATE: usize = 1 << 9;

lazy_static! {
    pub(crate) static ref FILESYSTEM: Option<SleepRwLock<DurableFs>> = {
        let mounted = device().ok_or(IoError::Unsupported)
            .and_then(|disk| DurableFs::mount_with_yield(Arc::new(ObservedDisk { disk, journal_start: AtomicU32::new(0) }), io_driver::transaction_yield));
        mounted.ok().map(SleepRwLock::new)
    };
}

pub(crate) fn mount_at_boot() { let _ = FILESYSTEM.as_ref(); }

#[derive(Default)]
struct FileCursor {
    offset: usize,
    read_ahead: ReadAhead,
}

struct OpenFile {
    inode: u32,
    _pin: Arc<()>,
    cursor: SleepRwLock<FileCursor>,
    readable: bool,
    writable: bool,
}

impl File for OpenFile {
    fn is_disk_file(&self) -> bool { true }

    fn read(&self, addr: usize, len: usize) -> isize {
        let Some(fs) = FILESYSTEM.as_ref().filter(|_| self.readable) else { return -1; };
        self.cursor.write(|cursor| {
            let mut done = 0;
            let mut buffer = [0; 512];
            while done < len {
                let Some(start) = addr.checked_add(done) else { break; };
                let chunk = (len - done).min(buffer.len());
                let result = fs.read(|fs| {
                    cursor.read_ahead.read_at(fs, self.inode, cursor.offset, &mut buffer[..chunk])
                });
                let count = match result {
                    Ok(0) => return done as isize,
                    Ok(count) => count,
                    Err(_) => return partial(done),
                };
                if !current_process().inner_exclusive_access().memory_set.copy_to_user(start, &buffer[..count]) {
                    return partial(done);
                }
                cursor.offset += count;
                done += count;
            }
            if done == len { done as isize } else { partial(done) }
        })
    }

    fn write(&self, addr: usize, len: usize) -> isize {
        let Some(fs) = FILESYSTEM.as_ref().filter(|_| self.writable) else { return -1; };
        self.cursor.write(|cursor| {
            let mut done = 0;
            let mut buffer = alloc::vec![0; 4096];
            while done < len {
                let Some(start) = addr.checked_add(done) else { break; };
                let count = (len - done).min(buffer.len());
                if !read_user_bytes(current_user_token(), start, &mut buffer[..count]) { break; }
                // 不同打开文件的写入可同期进入日志，提交由文件系统内部协调。
                if fs.read(|fs| fs.write_at(self.inode, cursor.offset, &buffer[..count])).is_err() { break; }
                cursor.offset += count;
                done += count;
            }
            if done == len { done as isize } else { partial(done) }
        })
    }
}

fn partial(done: usize) -> isize {
    if done == 0 { -1 } else { done as isize }
}

fn parent_name(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some(("", name)) => ("/", name),
        Some(pair) => pair,
        None => (".", path),
    }
}

pub(crate) fn open(addr: usize, flags: usize) -> isize {
    let Some(fs) = FILESYSTEM.as_ref() else { return -1; };
    if flags & !(WRITE_ONLY | READ_WRITE | CREATE) != 0 || flags & 3 == 3 { return -1; }
    let Some(name) = read_user_cstr(current_user_token(), addr as *const u8, 256) else { return -1; };
    let cwd = current_process().inner_exclusive_access().cwd;
    // 共用命名空间读锁让两个打开操作可同时读盘。查找和登记均在摘名之前完成。
    let create = flags & CREATE != 0;
    let resolve_and_pin = |fs: &DurableFs| -> Result<_, IoError> {
        let id = if create {
            fs.open_or_create(cwd, &name)?
        } else {
            fs.lookup(cwd, &name)?
        };
        Ok((id, fs.pin_file(id)?))
    };
    let opened = if create {
        fs.write(|fs| resolve_and_pin(fs))
    } else {
        fs.read(resolve_and_pin)
    };
    let Ok((inode, pin)) = opened else { return -1; };
    let file = Arc::new(OpenFile {
        _pin: pin, inode, cursor: SleepRwLock::new(FileCursor::default()),
        readable: flags & WRITE_ONLY == 0, writable: flags & (WRITE_ONLY | READ_WRITE) != 0,
    });
    current_process().inner_exclusive_access().add_file(file) as isize
}

pub(crate) fn mkdir(addr: usize) -> isize {
    let Some(fs) = FILESYSTEM.as_ref() else { return -1; };
    let Some(name) = read_user_cstr(current_user_token(), addr as *const u8, 256) else { return -1; };
    let cwd = current_process().inner_exclusive_access().cwd;
    let (parent, leaf) = parent_name(&name);
    let result = fs.write(|fs| {
        let id = fs.lookup(cwd, parent)?;
        fs.create(id, leaf, true)
    });
    if result.is_ok() { 0 } else { -1 }
}

pub(crate) fn chdir(addr: usize) -> isize {
    let Some(fs) = FILESYSTEM.as_ref() else { return -1; };
    let Some(name) = read_user_cstr(current_user_token(), addr as *const u8, 256) else { return -1; };
    let cwd = current_process().inner_exclusive_access().cwd;
    let result = fs.read(|fs| {
        let id = fs.lookup(cwd, &name)?;
        if fs.is_dir(id)? { Ok(id) } else { Err(IoError::Invalid) }
    });
    if let Ok(id) = result {
        current_process().inner_exclusive_access().cwd = id;
        0
    } else {
        -1
    }
}


pub(crate) fn reap_closed() -> isize {
    let Some(fs) = FILESYSTEM.as_ref() else { return -1; };
    if fs.read(|fs| fs.reap_closed()).is_ok() { 0 } else { -1 }
}

pub(crate) fn add_link(source: usize, destination: usize, symbolic: bool) -> isize {
    let Some(fs) = FILESYSTEM.as_ref() else { return -1; };
    let token = current_user_token();
    let Some(source) = read_user_cstr(token, source as *const u8, 256) else { return -1; };
    let Some(path) = read_user_cstr(token, destination as *const u8, 256) else { return -1; };
    let cwd = current_process().inner_exclusive_access().cwd;
    let (parent, name) = parent_name(&path);
    let result = fs.write(|fs| {
        let parent = fs.lookup(cwd, parent)?;
        if symbolic { fs.symlink(&source, parent, name) }
        else { fs.link(cwd, &source, parent, name) }
    });
    if result.is_ok() { 0 } else { -1 }
}

pub(crate) fn unlink(addr: usize) -> isize {
    let Some(fs) = FILESYSTEM.as_ref() else { return -1; };
    let Some(path) = read_user_cstr(current_user_token(), addr as *const u8, 256) else { return -1; };
    let cwd = current_process().inner_exclusive_access().cwd;
    let (parent, name) = parent_name(&path);
    let result = fs.write(|fs| fs.unlink(fs.lookup(cwd, parent)?, name));
    if result.is_ok() { 0 } else { -1 }
}
