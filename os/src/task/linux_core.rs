//! RV64 Linux 的 ELF64 转储。只保存用户态现场，文件发布后才能报告 WCOREDUMP。
use super::{current_process, current_task, current_user_token};
use crate::{
    config::PAGE_SIZE,
    fs::linux::{attrs, created, storage},
    mm::{read_user_bytes, MemorySet},
};
use alloc::{format, vec, vec::Vec};
use easy_fs::{DurableFs, Lookup};

const EHDR: usize = 64;
const PHDR: usize = 56;
const NOTE_HDR: usize = 20; // Elf64_Nhdr 和按四字节对齐的 "CORE\0"
const PRSTATUS: usize = 376;
const FPREGSET: usize = 264;
const NOTES: usize = 2 * NOTE_HDR + PRSTATUS + FPREGSET;

struct Load {
    start: usize,
    len: usize,
    flags: u32,
}

/// 合并相邻页。额度有限时优先保存从 sp 开始的活动栈，剩余额度记录其他数据。
fn segments(space: &MemorySet, sp: usize, limit: usize) -> Option<Vec<Load>> {
    let mut loads: Vec<Load> = Vec::new();
    for (addr, executable) in space.core_pages() {
        let flags = 6 | u32::from(executable); // PF_R | PF_W，保留执行权限
        if let Some(last) = loads.last_mut() {
            if last.start + last.len == addr && last.flags == flags {
                last.len += PAGE_SIZE;
                continue;
            }
        }
        loads.try_reserve(1).ok()?;
        loads.push(Load {
            start: addr,
            len: PAGE_SIZE,
            flags,
        });
    }
    if let Some(i) = loads
        .iter()
        .position(|s| (s.start..s.start + s.len).contains(&sp))
    {
        loads.swap(0, i);
    }
    let mut left = limit.checked_sub(EHDR + PHDR + NOTES)?;
    let mut count = 0;
    for load in &mut loads {
        if left <= PHDR || count == u16::MAX as usize - 2 {
            break;
        }
        left -= PHDR;
        if load.len > left {
            if (load.start..load.start + load.len).contains(&sp) {
                load.start = sp.min(load.start + load.len - left);
            }
            load.len = left;
        }
        left -= load.len;
        count += 1;
    }
    loads.truncate(count);
    loads.sort_unstable_by_key(|s| s.start);
    Some(loads)
}

fn put32(dst: &mut [u8], at: usize, v: u32) {
    dst[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

fn put64(dst: &mut [u8], at: usize, v: usize) {
    dst[at..at + 8].copy_from_slice(&v.to_le_bytes());
}

fn note(buf: &mut [u8], kind: u32, size: usize) -> &mut [u8] {
    put32(buf, 0, 5);
    put32(buf, 4, size as u32);
    put32(buf, 8, kind);
    buf[12..16].copy_from_slice(b"CORE");
    &mut buf[NOTE_HDR..NOTE_HDR + size]
}

fn header(loads: &[Load], signal: i32) -> Option<Vec<u8>> {
    let phnum = loads.len() + 1;
    let note_at = EHDR + PHDR * phnum;
    let mut h = Vec::new();
    h.try_reserve_exact(note_at + NOTES).ok()?;
    h.resize(note_at + NOTES, 0);
    h[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    h[16..18].copy_from_slice(&4u16.to_le_bytes()); // ET_CORE
    h[18..20].copy_from_slice(&243u16.to_le_bytes()); // EM_RISCV
    put32(&mut h, 20, 1);
    put64(&mut h, 32, EHDR);
    h[52..54].copy_from_slice(&(EHDR as u16).to_le_bytes());
    h[54..56].copy_from_slice(&(PHDR as u16).to_le_bytes());
    h[56..58].copy_from_slice(&(phnum as u16).to_le_bytes());

    let ph = &mut h[EHDR..];
    put32(ph, 0, 4); // PT_NOTE
    put64(ph, 8, note_at);
    put64(ph, 32, NOTES);
    put64(ph, 48, 4);
    let mut off = note_at + NOTES;
    for (s, ph) in loads.iter().zip(ph[PHDR..].chunks_exact_mut(PHDR)) {
        put32(ph, 0, 1); // PT_LOAD
        put32(ph, 4, s.flags);
        put64(ph, 8, off);
        put64(ph, 16, s.start);
        put64(ph, 32, s.len);
        put64(ph, 40, s.len);
        put64(ph, 48, 1); // 受限转储可以从栈页中间开始
        off += s.len;
    }

    // 逐字段编码，不能复制含内核栈指针、页表和陷入入口的整个 TrapContext。
    let p = current_process();
    let inner = p.inner_exclusive_access();
    let t = current_task()?;
    let ti = t.inner_exclusive_access();
    let cx = ti.get_trap_cx();
    let st = note(&mut h[note_at..], 1, PRSTATUS); // NT_PRSTATUS
    put32(st, 0, signal as u32);
    st[12..14].copy_from_slice(&(signal as u16).to_le_bytes());
    put64(st, 16, (inner.pending | ti.pending) as usize);
    put64(st, 24, inner.signal_mask as usize);
    put32(st, 32, p.getpid() as u32);
    if let Some(parent) = inner.parent.as_ref().and_then(|weak| weak.upgrade()) {
        put32(st, 36, parent.getpid() as u32);
    }
    put32(st, 40, inner.pgid as u32);
    put32(st, 44, inner.sid as u32);
    for (i, us) in inner.ticks.iter().copied().enumerate() {
        put64(st, 48 + i * 16, us / 1_000_000);
        put64(st, 56 + i * 16, us % 1_000_000);
    }
    put64(st, 112, cx.sepc);
    for i in 1..32 {
        put64(st, 112 + i * 8, cx.x[i]);
    }
    put32(st, 368, 1); // pr_fpvalid
    let fp = note(&mut h[note_at + NOTE_HDR + PRSTATUS..], 2, FPREGSET);
    for i in 0..32 {
        put64(fp, i * 8, cx.fp[i]);
    }
    put32(fp, 256, cx.fp[32] as u32);
    Some(h)
}

/// 按页分批提交，文件可能很大，内核只保留段表和一个页缓冲。
fn write_core(fs: &DurableFs, inode: u32, header: &[u8], loads: &[Load]) -> Option<()> {
    let token = current_user_token();
    let mut buf = vec![0u8; PAGE_SIZE];
    let mut offset = 0;
    let mut used = 0;
    let mut write = |bytes: &[u8]| {
        if fs.write_at(inode, offset, bytes).ok()? != bytes.len() {
            return None;
        }
        offset += bytes.len();
        Some(())
    };
    for bytes in header.chunks(PAGE_SIZE) {
        if bytes.len() == PAGE_SIZE {
            write(bytes)?;
        } else {
            used = bytes.len();
            buf[..used].copy_from_slice(bytes);
        }
    }
    for s in loads {
        let mut addr = s.start;
        let end = addr + s.len;
        while addr < end {
            let n = (end - addr).min(PAGE_SIZE - used);
            if !read_user_bytes(token, addr, &mut buf[used..used + n]) {
                return None;
            }
            used += n;
            addr += n;
            if used == PAGE_SIZE {
                write(&buf)?;
                used = 0;
            }
        }
    }
    if used > 0 {
        write(&buf[..used])?;
    }
    fs.sync().ok()
}

fn persist(cwd: u32, pid: usize, header: &[u8], loads: &[Load]) -> Option<()> {
    // 不导出实际身份、有效身份、保存身份或文件访问身份不同的进程。
    let cred = crate::syscall::linux_identity::current();
    let uid = &cred.uid;
    let gid = &cred.gid;
    if [uid.real, uid.effective, uid.saved] != [uid.fs; 3]
        || [gid.real, gid.effective, gid.saved] != [gid.fs; 3]
    {
        return None;
    }
    // 文件系统写锁覆盖检查和发布。新 inode 防止旧文件尾部或已打开的旧描述符泄露数据。
    storage().ok()?.write(|fs| {
        if !cred.directory(cwd, 3) {
            return None;
        }
        match fs.lookup_detailed(cwd, "core", false).ok()? {
            Lookup::Missing => {}
            Lookup::Node(id) => {
                let meta = attrs(id)?;
                if !matches!(fs.metadata(id).ok()?, (8, _, 1))
                    || meta.uid != uid.fs
                    || meta.fifo
                    || meta.mode? & 0o200 == 0
                {
                    return None;
                }
            }
            _ => return None,
        }
        let temp = format!(".core.{}", pid);
        let inode = fs.create(cwd, &temp, false).ok()?;
        created(inode, 0o600);
        // 日志事务同步提交改名。I/O 失败时不发布部分文件，也不报告转储成功。
        if write_core(fs, inode, header, loads).is_some()
            && fs.rename(cwd, &temp, cwd, "core").is_ok()
        {
            Some(())
        } else {
            if let Err(err) = fs.unlink(cwd, &temp) {
                warn!("core: {} cleanup failed: {:?}", temp, err);
            }
            None
        }
    })
}

pub(super) fn dump(signal: i32) -> bool {
    // Linux 默认动作包含转储的信号。正常退出、普通致命信号都不触碰工作目录。
    if !matches!(signal, 3 | 4 | 5 | 6 | 7 | 8 | 11 | 24 | 25 | 31) {
        return false;
    }
    let p = current_process();
    let inner = p.inner_exclusive_access();
    let limit = inner.core_limit[0];
    // 尚有其他活动线程时无法保证写盘期间地址空间稳定。
    if limit < PAGE_SIZE || inner.exiting.is_some() || inner.running_threads() != 1 {
        return false;
    }
    let cwd = inner.cwd;
    let sp = super::current_trap_cx().x[2];
    let loads = segments(&inner.memory_set, sp, limit);
    drop(inner);
    let Some(loads) = loads else { return false };
    let Some(h) = header(&loads, signal) else {
        return false;
    };
    persist(cwd, p.getpid(), &h, &loads).is_some()
}
