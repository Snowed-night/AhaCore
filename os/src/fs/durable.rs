//! 将普通文件和路径系统调用接入持久化 easy-fs。
use super::File;
use crate::{
    disk::device,
    mm::{read_user_bytes, read_user_cstr},
    sync::SleepRwLock,
    task::{current_process, current_user_token},
};
use alloc::sync::Arc;
use easy_fs::{DurableFs, IoError};
use lazy_static::lazy_static;

const READ_WRITE: usize = 2;
const WRITE_ONLY: usize = 1;
const CREATE: usize = 1 << 9;

lazy_static! {
    static ref FILESYSTEM: Option<SleepRwLock<DurableFs>> = {
        let mounted = device()
            .ok_or(IoError::Unsupported)
            .and_then(|disk| DurableFs::mount(disk));
        mounted.ok().map(SleepRwLock::new)
    };
}

pub(crate) fn mount_at_boot() {
    let _ = FILESYSTEM.as_ref();
}

struct OpenFile {
    inode: u32,
    offset: SleepRwLock<usize>,
    readable: bool,
    writable: bool,
}

impl File for OpenFile {
    fn read(&self, addr: usize, len: usize) -> isize {
        let Some(fs) = FILESYSTEM.as_ref().filter(|_| self.readable) else {
            return -1;
        };
        self.offset.write(|offset| {
            let mut done = 0;
            let mut buffer = [0; 512];
            while done < len {
                let Some(start) = addr.checked_add(done) else {
                    break;
                };
                let chunk = (len - done).min(buffer.len());
                let result = fs.read(|fs| fs.read_at(self.inode, *offset, &mut buffer[..chunk]));
                let count = match result {
                    Ok(0) => return done as isize,
                    Ok(count) => count,
                    Err(_) => return partial(done),
                };
                if !current_process()
                    .inner_exclusive_access()
                    .memory_set
                    .copy_to_user(start, &buffer[..count])
                {
                    return partial(done);
                }
                *offset += count;
                done += count;
            }
            if done == len {
                done as isize
            } else {
                partial(done)
            }
        })
    }

    fn write(&self, addr: usize, len: usize) -> isize {
        let Some(fs) = FILESYSTEM.as_ref().filter(|_| self.writable) else {
            return -1;
        };
        self.offset.write(|offset| {
            let mut done = 0;
            let mut buffer = alloc::vec![0; 4096];
            while done < len {
                let Some(start) = addr.checked_add(done) else {
                    break;
                };
                let count = (len - done).min(buffer.len());
                if !read_user_bytes(current_user_token(), start, &mut buffer[..count]) {
                    break;
                }
                if fs
                    .write(|fs| fs.write_at(self.inode, *offset, &buffer[..count]))
                    .is_err()
                {
                    break;
                }
                *offset += count;
                done += count;
            }
            if done == len {
                done as isize
            } else {
                partial(done)
            }
        })
    }
}

fn partial(done: usize) -> isize {
    if done == 0 {
        -1
    } else {
        done as isize
    }
}

fn parent_name(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some(("", name)) => ("/", name),
        Some(pair) => pair,
        None => (".", path),
    }
}

pub(crate) fn open(addr: usize, flags: usize) -> isize {
    let Some(fs) = FILESYSTEM.as_ref() else {
        return -1;
    };
    if flags & !(WRITE_ONLY | READ_WRITE | CREATE) != 0 || flags & 3 == 3 {
        return -1;
    }
    let Some(name) = read_user_cstr(current_user_token(), addr as *const u8, 256) else {
        return -1;
    };
    let cwd = current_process().inner_exclusive_access().cwd;
    let inode = if flags & CREATE != 0 {
        fs.write(|fs| match fs.lookup(cwd, &name) {
            Ok(id) => Ok(id),
            Err(IoError::Invalid) => {
                let (parent, leaf) = parent_name(&name);
                let id = fs.lookup(cwd, parent)?;
                fs.create(id, leaf, false)
            }
            Err(err) => Err(err),
        })
    } else {
        fs.read(|fs| fs.lookup(cwd, &name))
    };
    let Ok(inode) = inode else {
        return -1;
    };
    if fs.read(|fs| fs.is_dir(inode)) != Ok(false) {
        return -1;
    }
    let file = Arc::new(OpenFile {
        inode,
        offset: SleepRwLock::new(0),
        readable: flags & WRITE_ONLY == 0,
        writable: flags & (WRITE_ONLY | READ_WRITE) != 0,
    });
    current_process().inner_exclusive_access().add_file(file) as isize
}

pub(crate) fn mkdir(addr: usize) -> isize {
    let Some(fs) = FILESYSTEM.as_ref() else {
        return -1;
    };
    let Some(name) = read_user_cstr(current_user_token(), addr as *const u8, 256) else {
        return -1;
    };
    let cwd = current_process().inner_exclusive_access().cwd;
    let (parent, leaf) = parent_name(&name);
    let result = fs.write(|fs| {
        let id = fs.lookup(cwd, parent)?;
        fs.create(id, leaf, true)
    });
    if result.is_ok() {
        0
    } else {
        -1
    }
}

pub(crate) fn chdir(addr: usize) -> isize {
    let Some(fs) = FILESYSTEM.as_ref() else {
        return -1;
    };
    let Some(name) = read_user_cstr(current_user_token(), addr as *const u8, 256) else {
        return -1;
    };
    let cwd = current_process().inner_exclusive_access().cwd;
    let result = fs.read(|fs| {
        let id = fs.lookup(cwd, &name)?;
        if fs.is_dir(id)? {
            Ok(id)
        } else {
            Err(IoError::Invalid)
        }
    });
    if let Ok(id) = result {
        current_process().inner_exclusive_access().cwd = id;
        0
    } else {
        -1
    }
}
