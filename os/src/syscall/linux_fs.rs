//! 仅处理使用 Linux ABI 的 RV64 文件系统调用。
use crate::fs::{
    linux::{attrs, change, created, modified, now},
    File,
};
use super::linux_identity::{current, Credentials};
use alloc::sync::Arc;

pub(crate) fn mapping_file(fd: usize, writable: bool) -> Result<Arc<dyn File>, isize> {
    let file = super::fs::file(fd).ok_or(-9isize)?;
    if file.flags() & 0x200000 != 0 || file.flags() & 3 == 1 || writable && file.flags() & 3 != 2 {
        return Err(-13);
    }
    file.len()?;
    Ok(file)
}

use crate::{
    fs::linux::{io_error, storage, LinuxFile, Source, O_NONBLOCK, O_PATH},
    loader::{asset, asset_paths},
    mm::{read_user_bytes, read_user_cstr},
    task::{current_process, current_user_token},
};
use alloc::{string::String, vec::Vec};
use easy_fs::{DurableFs, IoError, Lookup};

type Res<T> = Result<T, isize>;
const CWD: usize = -100isize as usize;
const O_CREAT: usize = 0x40;
const O_EXCL: usize = 0x80;
const O_TRUNC: usize = 0x200;
const O_DIRECTORY: usize = 0x10000;
const O_NOFOLLOW: usize = 0x20000;
const O_CLOEXEC: usize = 0x80000;
const FD_LIMIT: usize = 1024;
const ASSET_BASE: usize = 1 << 32;
const ASSET_COOKIE: usize = 1 << 30;

fn get(fd: usize) -> Res<Arc<dyn File>> {
    super::fs::file(fd).ok_or(-9)
}
fn put(addr: usize, data: &[u8]) -> Res<()> {
    if current_process()
        .inner_exclusive_access()
        .memory_set
        .copy_to_user(addr, data)
    {
        Ok(())
    } else {
        Err(-14)
    }
}
fn user_str(addr: usize) -> Res<String> {
    let token = current_user_token();
    if let Some(path) = read_user_cstr(token, addr as *const u8, 4096) {
        if path.split('/').any(|piece| piece.len() > 255) {
            return Err(-36);
        }
        return Ok(path);
    }
    let mut bytes = alloc::vec![0u8;4096];
    if read_user_bytes(token, addr, &mut bytes) && !bytes.contains(&0) {
        Err(-36)
    } else {
        Err(-14)
    }
}

fn normalize(base: &str, path: &str) -> String {
    let mut parts = Vec::new();
    for part in base.split('/').chain(path.split('/')) {
        match part {
            "" | "." => (),
            ".." => {
                parts.pop();
            }
            _ => parts.push(part),
        }
    }
    let mut result = String::from("/");
    result.push_str(&parts.join("/"));
    result
}

// 国赛输入区可以没有对应的磁盘目录项，但已存在的上级目录仍需允许搜索。
// 在规范化之前检查，避免提前消去 "受限目录/.."。
pub(crate) fn check_search(path: &str) -> Res<()> {
    let cred = current();
    if cred.uid.fs == 0 {
        return Ok(());
    }
    let cwd = current_process().inner_exclusive_access().cwd;
    match storage()?.read(|fs| lookup(fs, cwd, path, true, &cred)) {
        Ok(_) | Err(-2) => Ok(()),
        Err(error) => Err(error),
    }
}

pub(crate) fn absolute(path: &str) -> Res<String> {
    if path.is_empty() {
        return Err(-2);
    }
    check_search(path)?;
    if path.starts_with('/') {
        return Ok(normalize("", path));
    }
    let cwd = current_process().inner_exclusive_access().cwd;
    storage()?
        .read(|fs| fs.directory_path(cwd))
        .map_err(missing)
        .map(|base| normalize(&base, path))
}

/// 从来宾工作盘打开可执行文件并保留 inode 引用。
/// 可执行格式由调用方检查，原始字节直接交给程序加载器。
pub(crate) fn executable(path: &str) -> Res<(Vec<u8>, Arc<(u32, Arc<()>)>)> {
    let cwd = current_process().inner_exclusive_access().cwd;
    storage()?.read(|fs| {
        let cred = current();
        let inode = lookup(fs, cwd, path, true, &cred)?;
        let stat = Stat::disk(fs, inode)?;
        if stat.mode & 0o170000 != 0o100000 {
            return Err(-13);
        }
        stat.access(&cred, 1)?;
        let mut data = Vec::new();
        data.try_reserve_exact(stat.size).map_err(|_| -12isize)?;
        data.resize(stat.size, 0);
        if fs.read_at(inode, 0, &mut data).map_err(io_error)? != stat.size {
            return Err(-5);
        }
        let pin = Arc::new((inode, fs.pin_file(inode).map_err(io_error)?));
        let mut texts = EXECUTING.exclusive_access();
        texts.retain(|t| t.strong_count() != 0);
        texts.push(Arc::downgrade(&pin));
        Ok((data, pin))
    })
}

lazy_static::lazy_static! {
    static ref EXECUTING:crate::sync::UPSafeCell<Vec<alloc::sync::Weak<(u32,Arc<()>)>>>=unsafe{crate::sync::UPSafeCell::new(Vec::new())};
}

fn missing(e: IoError) -> isize {
    if e == IoError::Invalid {
        -2
    } else {
        io_error(e)
    }
}

fn lookup(fs: &DurableFs, base: u32, path: &str, follow: bool, cred: &Credentials) -> Res<u32> {
    let result = fs.lookup_checked(base, path, follow, |dir| cred.directory(dir, 1));
    match result.map_err(missing)? {
        Lookup::Denied => Err(-13),
        Lookup::Node(id) => Ok(id),
        Lookup::Missing => Err(-2),
        Lookup::NotDirectory => Err(-20),
        Lookup::TooManyLinks => Err(-40),
    }
}

fn directory(fd: usize) -> Res<u32> {
    if fd as i32 == -100 {
        return Ok(current_process().inner_exclusive_access().cwd);
    }
    let file = get(fd)?;
    let Source::Disk { inode, .. } = file.linux().ok_or(-20isize)?.source else {
        return Err(-20);
    };
    if storage()?.read(|fs| fs.is_dir(inode)).map_err(io_error)? {
        Ok(inode)
    } else {
        Err(-20)
    }
}

// 共享内存目录只在本次启动内有效，长名称保存在兼容层。
// 目录项中的短名仍遵守 DurableFs 的 27 字节上限。
// 原名若使用保留前缀，也要转换，避免两个名字指向同一目录项。
lazy_static::lazy_static! {
    static ref SHM_NAMES:crate::sync::UPSafeCell<Vec<String>>=unsafe{crate::sync::UPSafeCell::new(Vec::new())};
}
fn shm_component(name: &str) -> Res<String> {
    if name.len() <= 27 && !name.starts_with(".__shm_") {
        return Ok(name.into());
    }
    let mut names = SHM_NAMES.exclusive_access();
    let id = if let Some(i) = names.iter().position(|s| s == name) {
        i
    } else {
        if names.len() >= 4096 {
            return Err(-28);
        }
        names.push(name.into());
        names.len() - 1
    };
    Ok(alloc::format!(".__shm_{id}"))
}
fn shm_name(stored: String) -> String {
    if let Some(i) = stored
        .strip_prefix(".__shm_")
        .and_then(|n| n.parse::<usize>().ok())
    {
        if let Some(original) = SHM_NAMES.exclusive_access().get(i) {
            return original.clone();
        }
    }
    stored
}
struct At {
    cred: Credentials,
    base: u32,
    path: String,
}

impl At {
    fn new(fd: usize, path: String, cred: Credentials) -> Res<Self> {
        if path.is_empty() {
            return Err(-2);
        }
        let base = if path.starts_with('/') {
            0
        } else {
            directory(fd)?
        };
        let path = if let Some(name) = path.strip_prefix("/dev/shm/").filter(|s| !s.contains('/')) {
            alloc::format!("/dev/shm/{}", shm_component(name)?)
        } else if !path.contains('/')
            && (path.len() > 27 || path.starts_with(".__shm_"))
            && storage()?
                .read(|fs| fs.directory_path(base))
                .map_err(missing)?
                == "/dev/shm"
        {
            shm_component(&path)?
        } else {
            path
        };
        Ok(Self { cred, base, path })
    }

    fn user(fd: usize, addr: usize) -> Res<Self> {
        Self::new(fd, user_str(addr)?, current())
    }

    fn full(&self, fs: &DurableFs) -> Res<String> {
        Ok(normalize(
            &fs.directory_path(self.base).map_err(missing)?,
            &self.path,
        ))
    }

    fn parent<'a>(&'a self, fs: &DurableFs) -> Res<(u32, &'a str)> {
        let path = self.path.trim_end_matches('/');
        let (id, leaf) = match path.rsplit_once('/') {
            Some(("", name)) => (0, name),
            Some((parent, name)) => (lookup(fs, self.base, parent, true, &self.cred)?, name),
            None => (self.base, path),
        };
        if !fs.is_dir(id).map_err(io_error)? {
            return Err(-20);
        }
        if !self.cred.directory(id, 1) {
            return Err(-13);
        }
        if leaf.is_empty() {
            return Err(-16);
        }
        if leaf.len() > 27 {
            return Err(-36);
        }
        Ok((id, leaf))
    }

    // 黏滞目录中的条目仅允许目录属主、条目属主或 root 删除或替换。
    fn may_remove(&self, dir: u32, inode: u32) -> Res<()> {
        let uid = self.cred.uid.fs;
        if uid != 0 {
            let parent = attrs(dir).unwrap_or_default();
            if parent.mode.unwrap_or(0) & 0o1000 != 0
                && uid != parent.uid && uid != attrs(inode).unwrap_or_default().uid
            {
                return Err(-1);
            }
        }
        Ok(())
    }

    fn node(&self, fs: &DurableFs, follow: bool) -> Res<u32> {
        lookup(fs, self.base, &self.path, follow, &self.cred)
    }

    fn source(&self, fs: &DurableFs, follow: bool) -> Res<Source> {
        match self.node(fs, follow) {
            Ok(inode) => Ok(Source::Disk {
                inode,
                _pin: fs.pin_node(inode).map_err(io_error)?,
            }),
            Err(-2) => {
                let path = self.full(fs)?;
                let source = match path.as_str() {
                    "/proc/mounts" | "/proc/self/mounts" => {
                        // 总线 0 是交换盘，工作盘位于总线 1，国赛镜像位于总线 2。
                        Source::Snapshot(1, b"/dev/vdb / easy-fs rw 0 0\n".to_vec())
                    }
                    "/proc/cpuinfo" => {
                        // 来宾使用单核 QEMU virt 和 RV64GC 内核。
                        Source::Snapshot(
                            8,
                            b"processor\t: 0\nhart\t\t: 0\nisa\t\t: rv64imafdc\nmmu\t\t: sv39\n"
                                .to_vec(),
                        )
                    }
                    "/proc/meminfo" => {
                        let total = (crate::config::MEMORY_END - 0x80000000) / 1024;
                        let free =
                            crate::mm::available_frames() * (crate::config::PAGE_SIZE / 1024);
                        let cached = fs.cached_blocks() * easy_fs::BLOCK_SZ / 1024;
                        Source::Snapshot(2,alloc::format!(
                            "MemTotal: {total} kB\nMemFree: {free} kB\nMemAvailable: {free} kB\nCached: {cached} kB\nSReclaimable: 0 kB\nSwapTotal: 0 kB\nSwapFree: 0 kB\n"
                        ).into_bytes())
                    }
                    "/proc/sysvipc/shm" => Source::Snapshot(10, super::linux_mm::sysvipc_shm()),
                    "/proc/sys/kernel/shmmni" => Source::Snapshot(
                        11,
                        alloc::format!("{}\n", super::linux_mm::SHMMNI).into_bytes(),
                    ),
                    "/proc/sys/kernel/pid_max" => {
                        // Linux 线程号使用低 30 位，与 futex 所有者字段一致。
                        Source::Snapshot(3, alloc::format!("{}\n", 0x4000_0000u32).into_bytes())
                    }
                    name if name.len() > 11
                        && name.starts_with("/proc/")
                        && name.ends_with("/task") =>
                    {
                        let process = process_for_stat(&name[6..name.len() - 5])?;
                        Source::TaskDirectory(process.getpid(), Arc::downgrade(&process))
                    }
                    name if name.len() > 11
                        && name.starts_with("/proc/")
                        && name.ends_with("/stat") =>
                    {
                        let id = &name[6..name.len() - 5];
                        let (id, thread) = match id.split_once("/task/") {
                            Some((group, tid)) => {
                                (group, Some(tid.parse::<usize>().map_err(|_| -2isize)?))
                            }
                            None => (id, None),
                        };
                        let process = process_for_stat(id)?;
                        let inner = process.inner_exclusive_access();
                        let pid = thread.unwrap_or_else(|| process.getpid());
                        let ppid = inner
                            .parent
                            .as_ref()
                            .and_then(|p| p.upgrade())
                            .map_or(0, |p| p.getpid());
                        let task = if thread.is_some() {
                            Some(
                                inner
                                    .threads
                                    .values()
                                    .find(|task| super::linux_thread::linux_tid(task) == pid)
                                    .ok_or(-2isize)?,
                            )
                        } else {
                            inner.threads.get(&0)
                        };
                        let state = match task.map(|task| task.inner_exclusive_access().task_status)
                        {
                            Some(
                                crate::task::TaskStatus::Ready | crate::task::TaskStatus::Running,
                            ) => "R",
                            Some(crate::task::TaskStatus::Blocked) => "S",
                            _ => "Z",
                        };
                        let name = inner
                            .exec_path
                            .rsplit('/')
                            .next()
                            .filter(|name| !name.is_empty())
                            .unwrap_or("native");
                        // 进程信息的第 1 至 6 项由进程树提供。
                        Source::Snapshot(
                            64 + pid,
                            alloc::format!(
                                "{} ({}) {} {} {} {}\n",
                                pid,
                                name,
                                state,
                                ppid,
                                inner.pgid,
                                inner.sid
                            )
                            .into_bytes(),
                        )
                    }
                    "/proc/self/maps" => {
                        let process = current_process();
                        let inner = process.inner_exclusive_access();
                        Source::Snapshot(
                            7,
                            inner.memory_set.linux_maps(&inner.exec_path).into_bytes(),
                        )
                    }
                    "/proc/self/status" => {
                        let process = current_process();
                        let inner = process.inner_exclusive_access();
                        let pid = process.getpid();
                        let ppid = inner
                            .parent
                            .as_ref()
                            .and_then(|p| p.upgrade())
                            .map_or(0, |p| p.getpid());
                        let name = inner.exec_path.rsplit('/').next().unwrap_or("");
                        let threads = inner.running_threads();
                        let uid = inner.credentials.uid;
                        let gid = inner.credentials.gid;
                        Source::Snapshot(4,alloc::format!(
                            "Name:\t{name}\nTgid:\t{pid}\nPid:\t{pid}\nPPid:\t{ppid}\nUid:\t{}\t{}\t{}\t{}\nGid:\t{}\t{}\t{}\t{}\nThreads:\t{threads}\n",
                            uid.real, uid.effective, uid.saved, uid.fs,
                            gid.real, gid.effective, gid.saved, gid.fs
                        ).into_bytes())
                    }
                    // 独立测试环境自带的只读本地账户表，不读取宿主机账户或改写国赛镜像。
                    "/etc/passwd" => Source::Snapshot(5,
                        b"root:x:0:0:root:/:/bin/sh\nnobody:x:65534:65534:nobody:/nonexistent:/usr/sbin/nologin\n".to_vec()),
                    "/etc/group" => Source::Snapshot(6, b"root:x:0:\nnogroup:x:65534:\n".to_vec()),
                    "/dev/rtc" | "/dev/rtc0" | "/dev/misc/rtc" => Source::Device(135),
                    "/dev/null" => Source::Device(3),
                    "/dev/zero" => Source::Device(5),
                    "/dev/random" => Source::Device(8),
                    "/dev/urandom" => Source::Device(9),
                    _ => {
                        let data = asset(&path).ok_or(-2isize)?;
                        let index = asset_paths().position(|p| p == path).ok_or(-2isize)?;
                        Source::Asset(index, data)
                    }
                };
                if self.path.ends_with('/') && !matches!(source, Source::TaskDirectory(..)) {
                    return Err(-20);
                }
                Ok(source)
            }
            Err(error) => Err(error),
        }
    }
}

fn install(file: Arc<dyn File>, min: usize, cloexec: bool) -> Res<usize> {
    let p = current_process();
    let mut inner = p.inner_exclusive_access();
    let limit = inner.nofile[0].min(FD_LIMIT);
    if min >= limit {
        return Err(if min == 0 { -24 } else { -22 });
    }
    let fd = (min..limit)
        .find(|&fd| inner.fd_table.get(fd).map_or(true, Option::is_none))
        .ok_or(-24isize)?;
    if fd >= inner.fd_table.len() {
        inner.fd_table.resize(fd + 1, None);
    }
    inner.fd_table[fd] = Some(file);
    if cloexec {
        inner.cloexec.insert(fd);
    } else {
        inner.cloexec.remove(&fd);
    }
    Ok(fd)
}

fn openat(dir: usize, addr: usize, flags: usize, mode: usize) -> Res<usize> {
    let path = At::user(dir, addr)?;
    let flags = if flags & O_PATH != 0 {
        flags & (O_PATH | O_CLOEXEC | O_NOFOLLOW | O_DIRECTORY)
    } else {
        flags
    };
    if flags & 3 == 3 || flags & !0x3fffff != 0 {
        return Err(-22);
    }
    let create = flags & O_CREAT != 0;
    let exclusive = create && flags & O_EXCL != 0;
    let resolve = |fs: &DurableFs| -> Res<Source> {
        let mut new = false;
        let source = match path.source(fs, flags & O_NOFOLLOW == 0 && !exclusive) {
            Ok(_) if exclusive => return Err(-17),
            Ok(source) => source,
            Err(-2) if create && flags & O_DIRECTORY == 0 => {
                path.parent(fs)?;
                let inode = fs.open_or_create_checked(path.base, &path.path, |parent| {
                    path.cred.directory(parent, 3)
                }).map_err(missing)?.ok_or(-13isize)?;
                created(inode, mode);
                new = true;
                Source::Disk {
                    inode,
                    _pin: fs.pin_file(inode).map_err(io_error)?,
                }
            }
            Err(e) => return Err(e),
        };
        let kind = match source {
            Source::Disk { inode, .. } => fs.metadata(inode).map_err(io_error)?.0,
            Source::Asset(..) | Source::Snapshot(..) => 8,
            Source::Device(_) => 2,
            Source::TaskDirectory(..) => 4,
        };
        if kind == 10 && flags & O_PATH == 0 {
            return Err(-40);
        }
        if kind != 4 && flags & O_DIRECTORY != 0 {
            return Err(-20);
        }
        // 创建者取得这次打开的权限，后续打开再受 mode 和 umask 限制。
        if !new && flags & O_PATH == 0 && path.cred.uid.fs != 0 {
            if let Source::Disk { inode, .. } = source {
                let mut want = [4, 2, 6][flags & 3];
                if flags & O_TRUNC != 0 {
                    want |= 2;
                }
                Stat::disk(fs, inode)?.access(&path.cred, want)?;
            }
        }
        if flags & (3 | O_TRUNC) != 0 {
            if kind == 4 {
                return Err(-21);
            }
            match source {
                Source::Asset(..) | Source::Snapshot(..) => return Err(-30),
                Source::Disk { inode, .. }
                    if EXECUTING
                        .exclusive_access()
                        .iter()
                        .any(|w| w.upgrade().is_some_and(|p| p.0 == inode)) =>
                {
                    return Err(-26)
                }
                Source::Disk { inode, .. } if flags & O_TRUNC != 0 => {
                    fs.truncate(inode, 0).map_err(io_error)?;
                    modified(inode);
                }
                _ => (),
            }
        }
        Ok(source)
    };
    let fs = storage()?;
    let source = if create || flags & O_TRUNC != 0 {
        fs.write(|fs| resolve(fs))?
    } else {
        fs.read(resolve)?
    };
    if flags & O_PATH == 0 {
        if let Source::Disk { inode, ref _pin } = source {
            if attrs(inode).is_some_and(|meta| meta.fifo) {
                let fifo = crate::fs::open_fifo(inode, _pin.clone(), flags)?;
                return install(fifo, 0, flags & O_CLOEXEC != 0);
            }
        }
    }
    let status = flags & !(O_CLOEXEC | O_CREAT | O_EXCL | O_TRUNC);
    install(
        Arc::new(LinuxFile::new(source, status)),
        0,
        flags & O_CLOEXEC != 0,
    )
}

fn getcwd(addr: usize, size: usize) -> Res<usize> {
    let cwd = current_process().inner_exclusive_access().cwd;
    let mut path = storage()?
        .read(|fs| fs.directory_path(cwd))
        .map_err(missing)?;
    path.push('\0');
    if path.len() > size {
        return Err(-34);
    }
    put(addr, path.as_bytes())?;
    Ok(path.len())
}

fn collect_dirents(
    addr: usize,
    size: usize,
    pos: &mut usize,
    mut next_entry: impl FnMut(usize) -> Res<Option<(usize, usize, u8, String)>>,
) -> Res<usize> {
    let mut done = 0;
    while let Some((next, ino, kind, name)) = next_entry(*pos)? {
        let len = (20 + name.len() + 7) & !7;
        if len > size - done {
            return if done == 0 { Err(-22) } else { Ok(done) };
        }
        let mut record = alloc::vec![0;len];
        record[..8].copy_from_slice(&ino.to_le_bytes());
        record[8..16].copy_from_slice(&next.to_le_bytes());
        record[16..18].copy_from_slice(&(len as u16).to_le_bytes());
        record[18] = kind;
        record[19..19 + name.len()].copy_from_slice(name.as_bytes());
        if put(addr.checked_add(done).ok_or(-14isize)?, &record).is_err() {
            return if done == 0 { Err(-14) } else { Ok(done) };
        }
        *pos = next;
        done += len;
    }
    Ok(done)
}

fn getdents(fd: usize, addr: usize, size: usize) -> Res<usize> {
    let file = get(fd)?;
    let handle = file.linux().ok_or(-20isize)?;
    if file.flags() & O_PATH != 0 {
        return Err(-9);
    }
    if let Source::TaskDirectory(pid, ref owner) = handle.source {
        let owner = owner.upgrade().ok_or(-2isize)?;
        let tids: Vec<_> = owner
            .inner_exclusive_access()
            .threads
            .values()
            .map(|task| super::linux_thread::linux_tid(task))
            .collect();
        return handle.cursor.write(|pos| {
            collect_dirents(addr, size, pos, |index| {
                let (ino, name) = match index {
                    0 => ((3usize << 32) + pid, String::from(".")),
                    1 => ((4usize << 32) + pid, String::from("..")),
                    _ => {
                        let Some(&tid) = tids.get(index - 2) else {
                            return Ok(None);
                        };
                        ((5usize << 32) + tid, alloc::format!("{tid}"))
                    }
                };
                Ok(Some((index + 1, ino, 4, name)))
            })
        });
    }
    let Source::Disk { inode, .. } = handle.source else {
        return Err(-20);
    };
    handle.cursor.write(|pos| {
        storage()?.read(|fs| {
            if !fs.is_dir(inode).map_err(io_error)? {
                return Err(-20);
            }
            let base = fs.directory_path(inode).map_err(missing)?;
            let mut assets = asset_paths()
                .enumerate()
                .skip(pos.saturating_sub(ASSET_COOKIE));
            collect_dirents(addr, size, pos, |pos| {
                let disk = if pos < ASSET_COOKIE {
                    fs.next_entry(inode, pos).map_err(io_error)?
                } else {
                    None
                };
                let (next, ino, kind, name) = if let Some((next, id, kind, name)) = disk {
                    let kind = if attrs(id).is_some_and(|a| a.fifo) {
                        1
                    } else {
                        kind
                    };
                    let name = if base == "/dev/shm" {
                        shm_name(name)
                    } else {
                        name
                    };
                    (next, id as usize + 1, kind, name)
                } else if base == "/proc/self/fd" {
                    let process = current_process();
                    let inner = process.inner_exclusive_access();
                    let start = pos.saturating_sub(ASSET_COOKIE);
                    let Some(index) =
                        (start..inner.fd_table.len()).find(|&i| inner.fd_table[i].is_some())
                    else {
                        return Ok(None);
                    };
                    (
                        ASSET_COOKIE + index + 1,
                        (2usize << 32) + index,
                        10,
                        alloc::format!("{index}"),
                    )
                } else {
                    let Some((index, name)) = assets.find_map(|(i, path)| {
                        let (parent, name) = path.rsplit_once('/')?;
                        if !(parent == base || (parent.is_empty() && base == "/"))
                            || name.is_empty()
                            || fs.lookup_nofollow(inode, name).is_ok()
                        {
                            return None;
                        }
                        Some((i, name))
                    }) else {
                        return Ok(None);
                    };
                    (
                        ASSET_COOKIE + index + 1,
                        ASSET_BASE + index,
                        8,
                        String::from(name),
                    )
                };
                Ok(Some((next, ino, kind, name)))
            })
        })
    })
}

struct Stat {
    dev: usize,
    ino: usize,
    mode: u32,
    links: u32,
    rdev: usize,
    size: usize,
    blocks: usize,
}

impl Stat {
    fn disk(fs: &DurableFs, inode: u32) -> Res<Self> {
        let (kind, size, links) = fs.metadata(inode).map_err(io_error)?;
        let kind = if attrs(inode).is_some_and(|a| a.fifo) {
            1
        } else {
            kind
        };
        let access = attrs(inode)
            .and_then(|meta| meta.mode)
            .unwrap_or(if kind == 8 { 0o666 } else { 0o777 });
        let mode = (u32::from(kind) << 12) | access;
        Ok(Self {
            dev: 1,
            ino: inode as usize + 1,
            mode,
            links,
            rdev: 0,
            size,
            blocks: fs.allocated_blocks(inode).map_err(io_error)?,
        })
    }
    fn from_source(fs: &DurableFs, source: &Source) -> Res<Self> {
        match source {
            Source::Disk { inode, .. } => Self::disk(fs, *inode),
            Source::Asset(index, bytes) => Ok(Self {
                dev: 2,
                ino: ASSET_BASE + index,
                mode: if asset_paths()
                    .nth(*index)
                    .is_some_and(crate::loader::asset_executable)
                {
                    0o100555
                } else {
                    0o100444
                },
                links: 1,
                rdev: 0,
                size: bytes.len(),
                blocks: bytes.len().div_ceil(512),
            }),
            Source::TaskDirectory(pid, _) => Ok(Self {
                dev: 5,
                ino: (3usize << 32) + pid,
                mode: 0o040555,
                links: 2,
                rdev: 0,
                size: 0,
                blocks: 0,
            }),
            Source::Snapshot(ino, _) => Ok(Self {
                dev: 5,
                ino: *ino,
                mode: 0o100444,
                links: 1,
                rdev: 0,
                size: 0,
                blocks: 0,
            }),
            Source::Device(minor) => Ok(Self {
                dev: 3,
                ino: *minor,
                mode: 0o20666,
                links: 1,
                rdev: if *minor == 135 { 0xa87 } else { 0x100 + minor },
                size: 0,
                blocks: 0,
            }),
        }
    }
    fn fd(fd: usize) -> Res<Self> {
        let f = get(fd)?;
        if let Some(file) = f.linux() {
            return storage()?.read(|fs| Self::from_source(fs, &file.source));
        }
        if let Some(id) = f.pipe().and_then(|p| p.inode()) {
            return storage()?.read(|fs| Self::disk(fs, id));
        }
        let (dev, mode, rdev) = if f.pipe().is_some() {
            (4, 0o10600, 0)
        } else {
            (3, 0o20666, 0x501)
        };
        Ok(Self {
            dev,
            ino: f.pipe().map_or(1, |p| p.pipe_id()),
            mode,
            links: 1,
            rdev,
            size: 0,
            blocks: 0,
        })
    }
    fn access(&self, cred: &Credentials, want: u32) -> Res<()> {
        if self.dev == 1 {
            if !cred.permits((self.ino - 1) as u32, self.mode, want) {
                return Err(-13);
            }
        } else {
            if want & 2 != 0 && matches!(self.dev, 2 | 5) {
                return Err(-30);
            }
            if want & 1 != 0 && self.mode & 0o111 == 0 {
                return Err(-13);
            }
        }
        Ok(())
    }

    fn at(fd: usize, ptr: usize, flags: usize) -> Res<Self> {
        Self::at_as(fd, ptr, flags, current())
    }

    fn at_as(fd: usize, ptr: usize, flags: usize, cred: Credentials) -> Res<Self> {
        let path = user_str(ptr)?;
        if path.is_empty() && flags & 0x1000 != 0 {
            if fd as i32 != -100 {
                return Self::fd(fd);
            }
            let cwd = directory(fd)?;
            return storage()?.read(|fs| Self::disk(fs, cwd));
        }
        let at = At::new(fd, path, cred)?;
        storage()?.read(|fs| {
            let source = at.source(fs, flags & 0x100 == 0)?;
            Self::from_source(fs, &source)
        })
    }
    fn store(&self, ptr: usize, extended: bool) -> Res<usize> {
        let mut out = [0u8; 256];
        let blocks = self.blocks;
        let mut mask = 0x71fu32;
        if self.dev == 1 {
            if let Some(meta) = attrs((self.ino - 1) as u32) {
                let owner = if extended { 20 } else { 24 };
                out[owner..owner + 4].copy_from_slice(&meta.uid.to_le_bytes());
                out[owner + 4..owner + 8].copy_from_slice(&meta.gid.to_le_bytes());
                let offsets = if extended {
                    [64, 112, 96]
                } else {
                    [72, 88, 104]
                };
                for (pos, [s, nanos]) in offsets.into_iter().zip(meta.times) {
                    out[pos..pos + 8].copy_from_slice(&s.to_le_bytes());
                    out[pos + 8..pos + 16].copy_from_slice(&nanos.to_le_bytes());
                }
                mask |= 0xe0;
            }
        }
        if extended {
            out[0..4].copy_from_slice(&mask.to_le_bytes());
            out[4..8].copy_from_slice(&512u32.to_le_bytes());
            out[16..20].copy_from_slice(&self.links.to_le_bytes());
            out[28..30].copy_from_slice(&(self.mode as u16).to_le_bytes());
            out[32..40].copy_from_slice(&self.ino.to_le_bytes());
            out[40..48].copy_from_slice(&self.size.to_le_bytes());
            out[48..56].copy_from_slice(&blocks.to_le_bytes());
            out[128..132].copy_from_slice(&((self.rdev >> 8) as u32).to_le_bytes());
            out[132..136].copy_from_slice(&((self.rdev & 255) as u32).to_le_bytes());
            out[140..144].copy_from_slice(&(self.dev as u32).to_le_bytes());
            put(ptr, &out)?;
        } else {
            out[..8].copy_from_slice(&self.dev.to_le_bytes());
            out[8..16].copy_from_slice(&self.ino.to_le_bytes());
            out[16..20].copy_from_slice(&self.mode.to_le_bytes());
            out[20..24].copy_from_slice(&self.links.to_le_bytes());
            out[32..40].copy_from_slice(&self.rdev.to_le_bytes());
            out[48..56].copy_from_slice(&self.size.to_le_bytes());
            out[56..60].copy_from_slice(&512u32.to_le_bytes());
            out[64..72].copy_from_slice(&blocks.to_le_bytes());
            put(ptr, &out[..128])?;
        }
        Ok(0)
    }
}

fn statfs(addr: usize) -> Res<usize> {
    let (blocks, free, nodes, unused) = storage()?.read(|fs| fs.space()).map_err(io_error)?;
    let fields = [
        0x3b800001usize,
        512,
        blocks as usize,
        free as usize,
        free as usize,
        nodes as usize,
        unused as usize,
        1,
        27,
        512,
        0x20,
        0,
        0,
        0,
        0,
    ];
    let mut data = [0u8; 120];
    for (word, value) in data.chunks_exact_mut(8).zip(fields) {
        word.copy_from_slice(&value.to_le_bytes());
    }
    put(addr, &data)?;
    Ok(0)
}

fn readlink(fd: usize, path: usize, addr: usize, len: usize) -> Res<usize> {
    if len == 0 {
        return Err(-22);
    }
    let path = user_str(path)?;
    if path.is_empty() {
        let file = get(fd)?;
        let Source::Disk { inode, .. } = file.linux().ok_or(-2isize)?.source else {
            return Err(-2);
        };
        let target = storage()?.read(|fs| fs.read_link(inode)).map_err(missing)?;
        let n = target.len().min(len);
        put(addr, &target[..n])?;
        return Ok(n);
    }
    let path = At::new(fd, path, current())?;
    let target = if let Some(value) = path.path.strip_prefix("/proc/self/fd/") {
        let slot = value.parse::<usize>().map_err(|_| -2isize)?;
        let file = get(slot).map_err(|_| -2isize)?;
        match file.linux().map(|f| &f.source) {
            Some(Source::Disk { inode, .. }) => storage()?
                .read(|fs| fs.directory_path(*inode))
                .map_err(missing)?
                .into_bytes(),
            Some(Source::Asset(index, _)) => asset_paths()
                .nth(*index)
                .ok_or(-2isize)?
                .as_bytes()
                .to_vec(),
            Some(Source::TaskDirectory(pid, _)) => alloc::format!("/proc/{pid}/task").into_bytes(),
            Some(Source::Device(3)) => b"/dev/null".to_vec(),
            Some(Source::Device(5)) => b"/dev/zero".to_vec(),
            Some(Source::Device(8)) => b"/dev/random".to_vec(),
            Some(Source::Device(9)) => b"/dev/urandom".to_vec(),
            Some(Source::Device(135)) => b"/dev/rtc".to_vec(),
            None if file.pipe().is_some() => {
                alloc::format!("pipe:[{}]", file.pipe().unwrap().pipe_id()).into_bytes()
            }
            None => b"/dev/console".to_vec(),
            _ => return Err(-2),
        }
    } else if path.path == "/proc/self/cwd" {
        let cwd = current_process().inner_exclusive_access().cwd;
        storage()?
            .read(|fs| fs.directory_path(cwd))
            .map_err(missing)?
            .into_bytes()
    } else if path.path == "/proc/self/exe" {
        current_process()
            .inner_exclusive_access()
            .exec_path
            .clone()
            .into_bytes()
    } else {
        storage()?.read(|fs| fs.read_link(path.node(fs, false)?).map_err(io_error))?
    };
    let count = target.len().min(len);
    put(addr, &target[..count])?;
    Ok(count)
}

fn mutate(id: usize, a: [usize; 6]) -> Res<usize> {
    let [fd, addr, b, c, d, _] = a;
    let path = if id == 36 {
        At::user(addr, b)?
    } else {
        At::user(fd, addr)?
    };
    let second = if matches!(id, 37 | 38 | 276) {
        Some(At::user(b, c)?)
    } else {
        None
    };
    let symbolic = if id == 36 { Some(user_str(fd)?) } else { None };
    storage()?.write(|fs| {
        if matches!(id, 33 | 34 | 36) {
            match path.source(fs, false) {
                Ok(_) => return Err(-17),
                Err(-2) => (),
                Err(e) => return Err(e),
            }
        }
        let (parent, leaf) = path.parent(fs)?;
        if id != 37 && !path.cred.directory(parent, 2) {
            return Err(-13);
        }
        match id {
            33 | 34 | 36 => {
                if id == 33 {
                    let kind = b & 0o170000;
                    if !matches!(kind, 0 | 0o010000 | 0o100000) {
                        return Err(-95);
                    }
                    let inode = fs.create(parent, leaf, false).map_err(io_error)?;
                    created(inode, b);
                    if kind == 0o010000 {
                        change(inode, |meta| meta.fifo = true);
                    }
                } else if let Some(target) = symbolic {
                    fs.symlink(&target, parent, leaf).map_err(io_error)?;
                    let id = path.node(fs, false)?;
                    created(id, 0o777);
                    change(id, |attr| attr.mode = Some(0o777));
                } else {
                    let id = fs.create(parent, leaf, true).map_err(io_error)?;
                    created(id, b);
                }
            }
            35 => {
                if b & !0x200 != 0 {
                    return Err(-22);
                }
                let inode = path.node(fs, false)?;
                path.may_remove(parent, inode)?;
                if fs.is_dir(inode).map_err(io_error)? {
                    if b == 0 {
                        return Err(-21);
                    }
                    if fs.next_entry(inode, 2).map_err(io_error)?.is_some() {
                        return Err(-39);
                    }
                    fs.rmdir(parent, leaf).map_err(io_error)?;
                } else {
                    if b != 0 {
                        return Err(-20);
                    }
                    fs.unlink(parent, leaf).map_err(io_error)?;
                }
            }
            _ => {
                let target = second.as_ref().ok_or(-22isize)?;
                let (to, name) = target.parent(fs)?;
                if !target.cred.directory(to, 2) {
                    return Err(-13);
                }
                if id == 276 && d & !1 != 0 || id == 37 && d & !0x400 != 0 {
                    return Err(-22);
                }
                let inode = path.node(fs, false)?;
                if id != 37 {
                    path.may_remove(parent, inode)?;
                }
                if let Ok(existing) = target.source(fs, false) {
                    if id == 37 || (id == 276 && d & 1 != 0) {
                        return Err(-17);
                    }
                    let Source::Disk { inode: other, .. } = existing else {
                        return Err(-30);
                    };
                    target.may_remove(to, other)?;
                    let dest_dir = fs.is_dir(other).map_err(io_error)?;
                    if fs.is_dir(inode).map_err(io_error)? != dest_dir {
                        return Err(if dest_dir { -21 } else { -20 });
                    }
                    if dest_dir && fs.next_entry(other, 2).map_err(io_error)?.is_some() {
                        return Err(-39);
                    }
                }
                if id == 37 {
                    if fs.is_dir(inode).map_err(io_error)? {
                        return Err(-1);
                    }
                    if d & 0x400 != 0 && fs.metadata(inode).map_err(io_error)?.0 == 10 {
                        return Err(-95);
                    }
                    fs.link(path.base, &path.path, to, name).map_err(io_error)?;
                } else {
                    fs.rename(parent, leaf, to, name).map_err(io_error)?;
                }
            }
        }
        Ok(0)
    })
}

fn dup3(old: usize, new: usize, flags: usize) -> Res<usize> {
    if old == new || flags & !O_CLOEXEC != 0 {
        return Err(-22);
    }
    if new >= current_process().inner_exclusive_access().nofile[0].min(FD_LIMIT) {
        return Err(-9);
    }
    let src = get(old)?;
    let p = current_process();
    let mut inner = p.inner_exclusive_access();
    if inner.fd_table.len() <= new {
        inner.fd_table.resize(new + 1, None);
    }
    let prior = inner.fd_table[new].replace(src);
    if flags & O_CLOEXEC != 0 {
        inner.cloexec.insert(new);
    } else {
        inner.cloexec.remove(&new);
    }
    drop(inner);
    if let Some(old) = &prior {
        release_locks(old);
    }
    let disk = prior.as_ref().is_some_and(|f| f.is_disk_file());
    drop(prior);
    if disk && crate::fs::durable::reap_closed() < 0 {
        return Err(-5);
    }
    Ok(new)
}

fn fcntl(fd: usize, cmd: usize, arg: usize) -> Res<usize> {
    let f = get(fd)?;
    match cmd {
        0 | 1030 => install(f, arg, cmd == 1030),
        1 => Ok(usize::from(
            current_process()
                .inner_exclusive_access()
                .cloexec
                .contains(&fd),
        )),
        2 => {
            let p = current_process();
            let mut inner = p.inner_exclusive_access();
            if arg & 1 != 0 {
                inner.cloexec.insert(fd);
            } else {
                inner.cloexec.remove(&fd);
            }
            Ok(0)
        }
        3 => Ok(f.flags()),
        1031 => f.pipe().ok_or(-9isize)?.set_capacity(arg),
        1032 => Ok(f.pipe().ok_or(-9isize)?.status().2),
        5..=7 => record_lock(&f, cmd, arg),
        // 仍有可写打开者时不能取得读租约。
        // 当前卷不提供租约中断通知。
        1024 if arg == 0
            && f.flags() & 3 != 0
            && f.linux()
                .is_some_and(|file| matches!(file.source, Source::Disk { .. })) =>
        {
            Err(-11)
        }
        1024 => Err(-95),
        4 => {
            if let Some(file) = f.linux() {
                file.set_flags(arg);
            } else if let Some(pipe) = f.pipe() {
                pipe.set_flags(arg)?;
            } else if arg & O_NONBLOCK != f.flags() & O_NONBLOCK {
                return Err(-95);
            }
            Ok(0)
        }
        _ => Err(-22),
    }
}

fn pipe(addr: usize, flags: usize) -> Res<usize> {
    if flags & !(O_CLOEXEC | O_NONBLOCK | crate::fs::O_DIRECT) != 0 {
        return Err(-22);
    }
    let (read, write) = crate::fs::make_linux_pipe(flags);
    let read = install(read, 0, flags & O_CLOEXEC != 0)?;
    let write = match install(write, 0, flags & O_CLOEXEC != 0) {
        Ok(fd) => fd,
        Err(e) => {
            close(read)?;
            return Err(e);
        }
    };
    let mut out = [0u8; 8];
    out[..4].copy_from_slice(&(read as i32).to_le_bytes());
    out[4..].copy_from_slice(&(write as i32).to_le_bytes());
    if let Err(e) = put(addr, &out) {
        close(read)?;
        close(write)?;
        return Err(e);
    }
    Ok(0)
}

fn close(fd: usize) -> Res<usize> {
    release_locks(&get(fd)?);
    current_process()
        .inner_exclusive_access()
        .cloexec
        .remove(&fd);
    if super::fs::sys_close(fd) < 0 {
        Err(-9)
    } else {
        Ok(0)
    }
}

fn io(id: usize, a: [usize; 6]) -> Res<usize> {
    let [fd, addr, len, lo, hi, _] = a;
    let file = get(fd)?;
    let write = id % 2 == 0;
    let vector = matches!(id, 65 | 66 | 69 | 70);
    let positioned = id >= 67;
    let mut offset = if id >= 69 { lo | (hi << 32) } else { lo };
    let flags = file.flags();
    if flags & O_PATH != 0 || write && flags & 3 == 0 || !write && flags & 3 == 1 {
        return Err(-9);
    }
    if positioned && offset > isize::MAX as usize {
        return Err(-22);
    }
    if vector && len > 1024 {
        return Err(-22);
    }
    let mut done = 0;
    let result = (|| -> Res<()> {
        for i in 0..if vector { len } else { 1 } {
            let (ptr, size) = if vector {
                let mut buf = [0u8; 16];
                if !read_user_bytes(
                    current_user_token(),
                    addr.checked_add(i * 16).ok_or(-14isize)?,
                    &mut buf,
                ) {
                    return Err(-14);
                }
                (
                    usize::from_le_bytes(buf[..8].try_into().unwrap()),
                    usize::from_le_bytes(buf[8..].try_into().unwrap()),
                )
            } else {
                (addr, len)
            };
            if size == 0 {
                continue;
            }
            if size > isize::MAX as usize - done {
                return Err(-22);
            }
            let n = if positioned {
                file.linux()
                    .ok_or(-29isize)?
                    .transfer(ptr, size, &mut offset, write)
            } else if write {
                super::fs::sys_write(fd, ptr as *const u8, size)
            } else {
                super::fs::sys_read(fd, ptr as *const u8, size)
            };
            if n < 0 {
                return Err(if n == -1 { -14 } else { n });
            }
            done += n as usize;
            if (n as usize) < size {
                break;
            }
        }
        Ok(())
    })();
    if done == 0 {
        result?;
    }
    Ok(done)
}

fn chown(id: usize, fd: usize, a: usize, b: usize, c: usize, d: usize) -> Res<usize> {
    let (stat, uid, gid) = if id == 54 {
        if d & !0x1100 != 0 {
            return Err(-22);
        }
        (Stat::at(fd, a, d)?, b as u32, c as u32)
    } else {
        if get(fd)?.flags() & O_PATH != 0 {
            return Err(-9);
        }
        (Stat::fd(fd)?, a as u32, b as u32)
    };
    if stat.dev != 1 {
        return Err(-30);
    }
    let node = (stat.ino - 1) as u32;
    let cred = current();
    let old = attrs(node).unwrap_or_default();
    if cred.uid.fs != 0 && (old.uid != cred.uid.fs
        || (uid != u32::MAX && uid != old.uid)
        || (gid != u32::MAX && gid != old.gid && !cred.in_group(gid)))
    {
        return Err(-1);
    }
    change(node, |meta| {
        if uid != u32::MAX {
            meta.uid = uid;
        }
        if gid != u32::MAX {
            meta.gid = gid;
        }
        meta.times[2] = now();
    });
    Ok(0)
}

fn ioctl(fd: usize, cmd: usize, ptr: usize) -> Res<usize> {
    let f = get(fd)?;
    if f.flags() & O_PATH != 0 {
        return Err(-9);
    }
    if cmd == 0x541b {
        // 查询当前可读字节数。
        let bytes = if let Some(pipe) = f.pipe() {
            pipe.status().1
        } else {
            let file = f.linux().ok_or(-25isize)?;
            let size = file.len()?;
            file.cursor.read(|offset| size.saturating_sub(*offset))
        };
        put(ptr, &(bytes as i32).to_le_bytes())?;
        return Ok(0);
    }
    const RTC_RD_TIME: usize = 0x80247009;
    if (cmd as u32) as usize != RTC_RD_TIME
        || !matches!(f.linux().map(|x| &x.source), Some(Source::Device(135)))
    {
        return Err(-25);
    }
    let sec = crate::syscall::linux::wall() / 1_000_000;
    let mut days = sec / 86400;
    let dow = (days + 4) % 7;
    let mut year = 1970;
    let leap = |y: usize| y % 4 == 0 && (y % 100 != 0 || y % 400 == 0);
    loop {
        let span = 365 + usize::from(leap(year));
        if days < span {
            break;
        }
        days -= span;
        year += 1;
    }
    let yday = days;
    let months = [
        31,
        28 + usize::from(leap(year)),
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    let mut month = 0;
    while days >= months[month] {
        days -= months[month];
        month += 1;
    }
    let mut data = [0u8; 36];
    let fields = [
        sec % 60,
        sec / 60 % 60,
        sec / 3600 % 24,
        days + 1,
        month,
        year - 1900,
        dow,
        yday,
        0,
    ];
    for (dest, value) in data.chunks_exact_mut(4).zip(fields) {
        dest.copy_from_slice(&(value as i32).to_le_bytes());
    }
    put(ptr, &data)?;
    Ok(0)
}

fn setattr(id: usize, fd: usize, path: usize, arg: usize, flags: usize) -> Res<usize> {
    let flags = if id == 88 { flags } else { 0 };
    if flags & !0x1100 != 0 {
        return Err(-22);
    }
    let t = now();
    let mut set = [Some(t); 2];
    let mut both_now = true;
    if id == 88 {
        if arg != 0 {
            let mut raw = [0u8; 32];
            if !read_user_bytes(current_user_token(), arg, &mut raw) {
                return Err(-14);
            }
            for (spec, bytes) in set.iter_mut().zip(raw.chunks_exact(16)) {
                let s = usize::from_le_bytes(bytes[..8].try_into().unwrap());
                let ns = usize::from_le_bytes(bytes[8..].try_into().unwrap());
                both_now &= ns == 0x3fff_ffff;
                *spec = match ns {
                    0x3fff_ffff => Some(t),
                    0x3fff_fffe => None,
                    0..=999_999_999 => Some([s, ns]),
                    _ => return Err(-22),
                };
            }
        }
        if set.iter().all(Option::is_none) {
            return Ok(0);
        }
    }
    let stat = if id == 52 || (id == 88 && path == 0) {
        if get(fd)?.flags() & O_PATH != 0 {
            return Err(-9);
        }
        Stat::fd(fd)?
    } else {
        Stat::at(fd, path, flags)?
    };
    if stat.dev != 1 {
        return Err(-30);
    }
    let node = (stat.ino - 1) as u32;
    let cred = current();
    let owner = attrs(node).unwrap_or_default();
    if cred.uid.fs != 0 && cred.uid.fs != owner.uid {
        if id != 88 || !both_now {
            return Err(-1);
        }
        stat.access(&cred, 2)?;
    }
    if id == 88 {
        change(node, |meta| {
            for (dest, time) in meta.times.iter_mut().zip(set) {
                if let Some(time) = time {
                    *dest = time;
                }
            }
            meta.times[2] = t;
        });
    } else {
        let mut mode = if id == 52 { path } else { arg };
        if cred.uid.fs != 0 && !cred.in_group(owner.gid) {
            mode &= !0o2000;
        }
        change(node, |meta| {
            meta.mode = Some((mode & 0o7777) as u32);
            meta.times[2] = t;
        });
    }
    Ok(0)
}

fn invoke(id: usize, a: [usize; 6]) -> Res<usize> {
    let [x, y, z, w, v, _] = a;
    match id {
        17 => getcwd(x, y),
        23 => install(get(x)?, 0, false),
        24 => dup3(x, y, z),
        25 => fcntl(x, y, z),
        29 => ioctl(x, y, z),
        54 | 55 => chown(id, x, y, z, w, v),
        33..=38 | 276 => mutate(id, a),
        43 | 44 => {
            if id == 43 {
                Stat::at(CWD, x, 0)?;
            } else {
                get(x)?;
            }
            statfs(y)
        }
        45 | 46 => {
            if y > isize::MAX as usize {
                return Err(-22);
            }
            let file;
            let inode = if id == 45 {
                let path = At::user(CWD, x)?;
                storage()?.read(|fs| {
                    let inode = path.node(fs, true)?;
                    Stat::disk(fs, inode)?.access(&path.cred, 2)?;
                    Ok::<_, isize>(inode)
                })?
            } else {
                file = get(x)?;
                if file.flags() & 3 == 0 {
                    return Err(-22);
                }
                let Source::Disk { inode, .. } = file.linux().ok_or(-22isize)?.source else {
                    return Err(-22);
                };
                inode
            };
            storage()?
                .write(|fs| fs.truncate(inode, y))
                .map_err(io_error)?;
            modified(inode);
            Ok(0)
        }
        48 | 439 => {
            if z & !7 != 0 || (id == 439 && w & !0x1300 != 0) {
                return Err(-22);
            }
            let flags = if id == 439 { w } else { 0 };
            // access 默认使用实际身份。AT_EACCESS 则按有效身份搜索路径和检查末级对象。
            let mut cred = current();
            cred.uid.fs = if flags & 0x200 != 0 { cred.uid.effective } else { cred.uid.real };
            cred.gid.fs = if flags & 0x200 != 0 { cred.gid.effective } else { cred.gid.real };
            Stat::at_as(x, y, flags, cred.clone())?.access(&cred, z as u32)?;
            Ok(0)
        }
        49 | 50 => {
            let dir = if id == 49 {
                let path = At::user(CWD, x)?;
                storage()?.read(|fs| {
                    let inode = path.node(fs, true)?;
                    if !fs.is_dir(inode).map_err(io_error)? {
                        return Err(-20);
                    }
                    Ok(inode)
                })?
            } else {
                directory(x)?
            };
            if !current().directory(dir, 1) {
                return Err(-13);
            }
            current_process().inner_exclusive_access().cwd = dir;
            Ok(0)
        }
        52 | 53 | 88 => setattr(id, x, y, z, w),
        166 => Ok(core::mem::replace(
            &mut current_process().inner_exclusive_access().umask,
            x & 0o777,
        )),
        56 => openat(x, y, z, w),
        57 => close(x),
        59 => pipe(x, y),
        61 => getdents(x, y, z),
        62 => get(x)?.linux().ok_or(-29isize)?.seek(y as isize, z),
        63..=70 => io(id, a),
        72 => pselect(a),
        73 => ppoll(a),
        78 => readlink(x, y, z, w),
        79 if w & !0x1900 != 0 => Err(-22),
        79 => Stat::at(x, y, w)?.store(z, false),
        80 => Stat::fd(x)?.store(y, false),
        81..=83 => {
            if id != 81 {
                let file = get(x)?;
                if !file.is_disk_file() {
                    return Err(-22);
                }
            }
            storage()?.read(|fs| fs.sync()).map_err(io_error)?;
            Ok(0)
        }
        291 if z & !0x7900 != 0 || z & 0x6000 == 0x6000 || w & 0x80000000 != 0 => Err(-22),
        291 => Stat::at(x, y, z)?.store(v, true),
        _ => Err(-38),
    }
}

pub(super) fn dispatch(id: usize, a: [usize; 6]) -> Option<isize> {
    if !matches!(id,17|23..=25|29|33..=38|43..=46|48..=50|52..=56|57|59|61..=70|72|73|78..=83|88|166|276|291|439)
    {
        return None;
    }
    Some(invoke(id, a).map_or_else(|e| e, |n| n as isize))
}

fn user_word(ptr: usize) -> Res<usize> {
    let mut bytes = [0u8; 8];
    if !read_user_bytes(current_user_token(), ptr, &mut bytes) {
        return Err(-14);
    }
    Ok(usize::from_le_bytes(bytes))
}

// 普通文件始终可读写，管道则取决于缓冲区使用情况。
// 管道对端关闭时也要重新判断就绪状态。
fn ready(file: &dyn File) -> u16 {
    if file.flags() & O_PATH != 0 {
        return 0x20;
    }
    if let Some(pipe) = file.pipe() {
        return pipe.status().0;
    }
    if file.linux().is_some() {
        return 5;
    }
    if file.flags() & 3 == 1 {
        4
    } else {
        0
    }
}

fn wait_ready(
    timeout: usize,
    mask: usize,
    size: usize,
    mut test: impl FnMut() -> Res<usize>,
) -> Res<usize> {
    use crate::timer::get_time_us;
    let deadline = if timeout == 0 {
        usize::MAX
    } else {
        let s = user_word(timeout)?;
        let ns = user_word(timeout.checked_add(8).ok_or(-14isize)?)?;
        if s > isize::MAX as usize || ns >= 1_000_000_000 {
            return Err(-22);
        }
        get_time_us()
            .saturating_add(s.saturating_mul(1_000_000))
            .saturating_add(ns.div_ceil(1000))
    };
    let temporary_mask = if mask != 0 {
        if size != 8 {
            return Err(-22);
        }
        Some(user_word(mask)? as u64)
    } else {
        None
    };
    loop {
        let count = test()?;
        let time = get_time_us();
        if count != 0 || time >= deadline {
            if timeout != 0 {
                let left = deadline.saturating_sub(time);
                put(timeout, &(left / 1_000_000).to_le_bytes())?;
                put(timeout + 8, &((left % 1_000_000) * 1000).to_le_bytes())?;
            }
            return Ok(count);
        }
        crate::fs::linux::wait_timeout(temporary_mask)?;
        crate::timer::sleep_until_us(deadline.min(time.saturating_add(10_000)));
    }
}

fn ppoll([ptr, count, timeout, mask, size, _]: [usize; 6]) -> Res<usize> {
    if count > current_process().inner_exclusive_access().nofile[0].min(FD_LIMIT) {
        return Err(-22);
    }
    let mut fds = alloc::vec![0u8;count*8];
    if count != 0 && !read_user_bytes(current_user_token(), ptr, &mut fds) {
        return Err(-14);
    }
    let n = wait_ready(timeout, mask, size, || {
        let mut n = 0;
        for row in fds.chunks_exact_mut(8) {
            let fd = i32::from_le_bytes(row[..4].try_into().unwrap());
            let events = u16::from_le_bytes(row[4..6].try_into().unwrap());
            let revents = if fd < 0 {
                0
            } else if let Ok(file) = get(fd as usize) {
                ready(&*file) & (events | 0x38)
            } else {
                0x20
            };
            if revents != 0 {
                n += 1;
            }
            row[6..].copy_from_slice(&revents.to_le_bytes());
        }
        Ok(n)
    })?;
    if count != 0 {
        put(ptr, &fds)?;
    }
    Ok(n)
}

fn pselect([nfds, r, w, x, timeout, sig]: [usize; 6]) -> Res<usize> {
    if nfds > FD_LIMIT {
        return Err(-22);
    }
    let bytes = nfds.div_ceil(64) * 8;
    let mut request = [[0u8; FD_LIMIT / 8]; 3];
    let mut answer = request;
    for (set, ptr) in request.iter_mut().zip([r, w, x]) {
        if bytes != 0 && ptr != 0 && !read_user_bytes(current_user_token(), ptr, &mut set[..bytes])
        {
            return Err(-14);
        }
    }
    let (mask, size) = if sig == 0 {
        (0, 0)
    } else {
        (
            user_word(sig)?,
            user_word(sig.checked_add(8).ok_or(-14isize)?)?,
        )
    };
    let n = wait_ready(timeout, mask, size, || {
        let mut n = 0;
        for fd in 0..nfds {
            let byte = fd / 8;
            let bit = 1u8 << (fd % 8);
            if (request[0][byte] | request[1][byte] | request[2][byte]) & bit == 0 {
                continue;
            }
            let file = get(fd)?;
            let events = ready(&*file);
            if events & 0x20 != 0 {
                return Err(-9);
            }
            for (i, interest) in [0x19, 0x0c, 0x02].into_iter().enumerate() {
                if events & interest != 0 && request[i][byte] & bit != 0 {
                    answer[i][byte] |= bit;
                    n += 1;
                }
            }
        }
        Ok(n)
    })?;
    for (set, ptr) in answer.iter().zip([r, w, x]) {
        if ptr != 0 && bytes != 0 {
            put(ptr, &set[..bytes])?;
        }
    }
    Ok(n)
}

fn process_for_stat(id: &str) -> Res<Arc<crate::task::ProcessControlBlock>> {
    let mut p = current_process();
    if id == "self" {
        return Ok(p);
    }
    let pid = id.parse::<usize>().map_err(|_| -2isize)?;
    loop {
        if pid == p.getpid() {
            return Ok(p);
        }
        let parent = {
            let inner = p.inner_exclusive_access();
            if let Some(child) = inner.children.iter().find(|c| c.getpid() == pid) {
                return Ok(child.clone());
            }
            inner
                .parent
                .as_ref()
                .and_then(|w| w.upgrade())
                .ok_or(-2isize)?
        };
        p = parent;
    }
}

// POSIX 字节范围锁归进程所有，同一进程的多个描述符共享。
// 锁区间左闭右开，长度为零表示锁定到文件末尾及后续扩展部分。
#[derive(Clone)]
struct FileLock {
    inode: u32,
    pid: usize,
    owner: alloc::sync::Weak<crate::task::ProcessControlBlock>,
    start: usize,
    end: usize,
    kind: u16,
}

lazy_static::lazy_static! {
    static ref LOCKS:crate::sync::UPSafeCell<Vec<FileLock>>=unsafe{crate::sync::UPSafeCell::new(Vec::new())};
}

fn release_locks(f: &Arc<dyn File>) {
    if let Some(Source::Disk { inode, .. }) = f.linux().map(|file| &file.source) {
        let pid = current_process().getpid();
        LOCKS
            .exclusive_access()
            .retain(|lock| lock.inode != *inode || lock.pid != pid);
    }
}

fn record_lock(f: &Arc<dyn File>, cmd: usize, addr: usize) -> Res<usize> {
    let mut buf = [0u8; 32];
    if !read_user_bytes(current_user_token(), addr, &mut buf) {
        return Err(-14);
    }
    let kind = u16::from_le_bytes(buf[..2].try_into().unwrap());
    let whence = u16::from_le_bytes(buf[2..4].try_into().unwrap());
    let offset = isize::from_le_bytes(buf[8..16].try_into().unwrap());
    let len = isize::from_le_bytes(buf[16..24].try_into().unwrap());
    if whence > 2 || kind > 2 || cmd == 5 && kind == 2 {
        return Err(-22);
    }
    let file = f.linux().ok_or(-9isize)?;
    let Source::Disk { inode, .. } = file.source else {
        return Err(-95);
    };
    if file.flags() & O_PATH != 0 {
        return Err(-9);
    }
    if cmd != 5 && ((kind == 0 && f.flags() & 3 == 1) || (kind == 1 && f.flags() & 3 == 0)) {
        return Err(-9);
    }
    let base = match whence {
        0 => 0,
        1 => file.cursor.read(|n| *n),
        2 => file.len()?,
        _ => return Err(-22),
    };
    let anchor = base.checked_add_signed(offset).ok_or(-22isize)?;
    let limit = if len == 0 {
        usize::MAX
    } else {
        anchor.checked_add_signed(len).ok_or(-22isize)?
    };
    let (start, end) = if len < 0 {
        (limit, anchor)
    } else {
        (anchor, limit)
    };
    if start > isize::MAX as usize || (len != 0 && end - 1 > isize::MAX as usize) {
        return Err(-75);
    }
    let owner = current_process();
    let pid = owner.getpid();
    loop {
        let mut locks = LOCKS.exclusive_access();
        locks.retain(|lock| {
            lock.owner
                .upgrade()
                .is_some_and(|p| p.inner_exclusive_access().exit_code.is_none())
        });
        let conflict = locks
            .iter()
            .filter(|l| {
                l.inode == inode
                    && l.pid != pid
                    && l.start < end
                    && l.end > start
                    && (l.kind == 1 || kind == 1)
            })
            .min_by_key(|l| l.start);
        if cmd == 5 {
            if let Some(lock) = conflict {
                buf[..2].copy_from_slice(&lock.kind.to_le_bytes());
                buf[2..4].fill(0);
                buf[8..16].copy_from_slice(&lock.start.to_le_bytes());
                let size = if lock.end == usize::MAX {
                    0
                } else {
                    lock.end - lock.start
                };
                buf[16..24].copy_from_slice(&size.to_le_bytes());
                buf[24..28].copy_from_slice(&(lock.pid as i32).to_le_bytes());
            } else {
                buf[..2].copy_from_slice(&2u16.to_le_bytes());
            }
            drop(locks);
            put(addr, &buf)?;
            return Ok(0);
        }
        if kind != 2 && conflict.is_some() {
            drop(locks);
            if cmd == 6 {
                return Err(-11);
            }
            if crate::task::current_is_exiting() {
                return Err(-4);
            }
            crate::timer::sleep(1);
            continue;
        }
        let mut keep = Vec::new();
        locks.retain(|l| {
            if l.inode != inode || l.pid != pid || l.start >= end || l.end <= start {
                return true;
            }
            if l.start < start {
                keep.push(FileLock {
                    end: start,
                    ..l.clone()
                });
            }
            if l.end > end {
                keep.push(FileLock {
                    start: end,
                    ..l.clone()
                });
            }
            false
        });
        locks.extend(keep);
        if kind != 2 {
            locks.push(FileLock {
                inode,
                pid,
                start,
                end,
                kind,
                owner: Arc::downgrade(&owner),
            });
        }
        return Ok(0);
    }
}
