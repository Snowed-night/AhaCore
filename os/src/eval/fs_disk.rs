//! Counts completed VirtIO device operations and successful filesystem syscalls.

use crate::sync::UPSafeCell;
use easy_fs::Block;
use lazy_static::lazy_static;

const FS_MAGIC: u32 = 0x3b80_0001;
const JOURNAL_MAGIC: u32 = 0x3154_5557;
const JOURNAL_SLOTS: u32 = 24;

#[derive(Clone, Copy, Default)]
#[repr(C)]
struct FsDiskMetrics {
    dev_read_blocks: u64,
    dev_write_blocks: u64,
    dev_write_batches: u64,
    dev_flushes: u64,
    journal_header_writes: u64,
    journal_data_writes: u64,
    data_area_writes: u64,
    fs_open_cnt: u64,
    fs_mkdir_cnt: u64,
    fs_chdir_cnt: u64,
    fs_link_cnt: u64,
    fs_symlink_cnt: u64,
    fs_unlink_cnt: u64,
    cache_mode: u64,
    wal_mode: u64,
}

const _: () = assert!(core::mem::size_of::<FsDiskMetrics>() == 120);

lazy_static! {
    static ref METRICS: UPSafeCell<FsDiskMetrics> =
        unsafe { UPSafeCell::new(FsDiskMetrics::default()) };
}

#[derive(Clone, Copy)]
pub(crate) enum Region {
    Home,
    Header,
    Journal,
    Other,
    None,
}

impl Region {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Home => "home",
            Self::Header => "header",
            Self::Journal => "journal",
            Self::Other => "other",
            Self::None => "na",
        }
    }
}

pub(super) enum Header {
    Commit {
        targets: [u32; JOURNAL_SLOTS as usize],
        len: usize,
    },
    Clear,
    Other,
    None,
}

impl Header {
    pub(super) fn name(&self) -> &'static str {
        match self {
            Self::Commit { .. } => "commit",
            Self::Clear => "clear",
            Self::Other => "other",
            Self::None => "na",
        }
    }
}

pub(crate) enum Operation {
    Open,
    Mkdir,
    Chdir,
    Link,
    Symlink,
    Unlink,
}

fn word(block: &Block, offset: usize) -> u32 {
    u32::from_le_bytes(block[offset..offset + 4].try_into().unwrap())
}

/// Extract the journal location from a real read of the protected on-disk format.
pub(crate) fn journal_start(block: &Block) -> Option<u32> {
    if word(block, 0) != FS_MAGIC {
        return None;
    }
    let end = word(block, 4);
    end.checked_add(JOURNAL_SLOTS)?;
    let data_start = 1u32
        .checked_add(word(block, 8))?
        .checked_add(word(block, 12))?
        .checked_add(word(block, 16))?;
    (data_start < end && data_start.checked_add(word(block, 20))? == end).then_some(end)
}

pub(crate) fn region(journal_start: Option<u32>, block: u32) -> Region {
    match journal_start {
        Some(start) if block < start => Region::Home,
        Some(start) if block == start => Region::Header,
        Some(start) if block - start <= JOURNAL_SLOTS => Region::Journal,
        _ => Region::Other,
    }
}

fn decode_header(block: &Block, start: u32) -> Header {
    if block.iter().all(|&byte| byte == 0) {
        return Header::Clear;
    }
    let len = word(block, 4) as usize;
    let mut targets = [0; JOURNAL_SLOTS as usize];
    if word(block, 0) != JOURNAL_MAGIC || !(1..=targets.len()).contains(&len) {
        return Header::Other;
    }
    for i in 0..len {
        let id = word(block, 8 + 4 * i);
        if id == 0 || id >= start || targets[..i].contains(&id) {
            return Header::Other;
        }
        targets[i] = id;
    }
    Header::Commit { targets, len }
}

pub(crate) fn record_read(block: u32, region: Region, ok: bool) {
    if ok {
        METRICS.exclusive_access().dev_read_blocks += 1;
    }
    super::fs_trace::disk(
        "read",
        Some(block),
        region,
        Header::None,
        1,
        usize::from(ok),
        ok,
        None,
    );
}

pub(crate) fn record_write(id: u32, block: &Block, region: Region, ok: bool) {
    let header = if matches!(region, Region::Header) {
        decode_header(block, id)
    } else {
        Header::None
    };
    if ok {
        let mut metrics = METRICS.exclusive_access();
        metrics.dev_write_blocks += 1;
        match region {
            Region::Home => metrics.data_area_writes += 1,
            Region::Journal => metrics.journal_data_writes += 1,
            Region::Header if matches!(header, Header::Commit { .. }) => {
                metrics.journal_header_writes += 1;
            }
            _ => {}
        }
    }
    super::fs_trace::disk(
        "write",
        Some(id),
        region,
        header,
        1,
        usize::from(ok),
        ok,
        Some(block),
    );
}

pub(crate) fn record_batch(count: usize, completed: usize, ok: bool) {
    if ok {
        METRICS.exclusive_access().dev_write_batches += 1;
    }
    super::fs_trace::disk(
        "batch",
        None,
        Region::None,
        Header::None,
        count,
        completed,
        ok,
        None,
    );
}

pub(crate) fn record_flush(ok: bool) {
    if ok {
        METRICS.exclusive_access().dev_flushes += 1;
    }
    super::fs_trace::disk(
        "flush",
        None,
        Region::None,
        Header::None,
        1,
        usize::from(ok),
        ok,
        None,
    );
}

pub(crate) fn record_operation(operation: Operation) {
    let mut metrics = METRICS.exclusive_access();
    match operation {
        Operation::Open => metrics.fs_open_cnt += 1,
        Operation::Mkdir => metrics.fs_mkdir_cnt += 1,
        Operation::Chdir => metrics.fs_chdir_cnt += 1,
        Operation::Link => metrics.fs_link_cnt += 1,
        Operation::Symlink => metrics.fs_symlink_cnt += 1,
        Operation::Unlink => metrics.fs_unlink_cnt += 1,
    }
}

pub(crate) fn syscall(args: [usize; 5]) -> isize {
    match args {
        [0, ptr, 0, 0, 0] => {
            let mut stat = *METRICS.exclusive_access();
            stat.cache_mode = u64::from(!cfg!(fs_cache = "fifo"));
            stat.wal_mode = u64::from(!cfg!(fs_wal = "off"));
            if super::copy_out(ptr, &stat) {
                0
            } else {
                -1
            }
        }
        [1, 0, 0, 0, 0] => {
            *METRICS.exclusive_access() = FsDiskMetrics::default();
            0
        }
        _ => -1,
    }
}
