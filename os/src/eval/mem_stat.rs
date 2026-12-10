//! 物理帧与 COW 缺页统计。
//!
//! 全部计数通过只读基座的旁路钩子采集：
//!
//! * `frame_allocator` 的 `frame_alloc` / `frame_dealloc` 钩子统计真实帧分配；
//! * `trap` 的 `StorePageFault` 分支用 [`observe_cow_fault`] 包裹
//!   用户写缺页的修复路径，按帧增量区分 `copy` / `reuse` / `fail`；
//! * `syscall` 包装层用 [`observe_kwrite_cow`] 观测内核写回触发的新增帧，
//!   **不在学生的 `memory_set.rs:copy_to_user` 内插桩**。

use core::sync::atomic::{AtomicU64, Ordering};

/// `412` 写回用户态的内存与 COW 统计。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct MemCowStat {
    /// 当前剩余物理页帧。
    pub available_frames: u64,
    /// 自上次 `RESET` 以来出现过的最小可用物理页帧（水位线）。
    pub min_available_frames: u64,
    /// 自上次 `RESET` 以来累计成功分配次数。
    pub total_alloc_frames: u64,
    /// 自上次 `RESET` 以来累计回收帧次数。
    pub total_dealloc_frames: u64,
    /// `StorePageFault` 进入 COW 判定路径的总次数。
    pub cow_fault_cnt: u64,
    /// 缺页处理成功且分配了新物理帧（共享复制）的次数。
    pub cow_copy_cnt: u64,
    /// 缺页处理成功且 0 新帧分配（唯一持有者原地复用）的次数。
    pub cow_reuse_cnt: u64,
    /// `StorePageFault` 处理失败（如写只读页 / 代码段）的次数。
    pub cow_fault_fail_cnt: u64,
    /// 内核处理可恢复 COW 缺页累计消耗指令数（主判据）。
    pub cow_fault_total_instret: u64,
    /// 内核处理单次 COW 缺页峰值指令数。
    pub cow_fault_max_instret: u64,
    /// 内核处理可恢复 COW 缺页累计消耗 cycle 数（辅助）。
    pub cow_fault_total_cycles: u64,
    /// 内核处理单次 COW 缺页峰值 cycle 数。
    pub cow_fault_max_cycles: u64,
    /// 经 syscall 包装层观测到的内核写回触发新增物理帧事件次数。
    pub kwrite_cow_cnt: u64,
    /// 当前编译模式：0=eager，1=cow。
    pub cow_mode: u64,
}

static TOTAL_ALLOC: AtomicU64 = AtomicU64::new(0);
static TOTAL_DEALLOC: AtomicU64 = AtomicU64::new(0);
static MIN_AVAILABLE: AtomicU64 = AtomicU64::new(u64::MAX);
static COW_FAULT_CNT: AtomicU64 = AtomicU64::new(0);
static COW_COPY_CNT: AtomicU64 = AtomicU64::new(0);
static COW_REUSE_CNT: AtomicU64 = AtomicU64::new(0);
static COW_FAULT_FAIL_CNT: AtomicU64 = AtomicU64::new(0);
static COW_FAULT_TOTAL_INSTRET: AtomicU64 = AtomicU64::new(0);
static COW_FAULT_MAX_INSTRET: AtomicU64 = AtomicU64::new(0);
static COW_FAULT_TOTAL_CYCLES: AtomicU64 = AtomicU64::new(0);
static COW_FAULT_MAX_CYCLES: AtomicU64 = AtomicU64::new(0);
static KWRITE_COW_CNT: AtomicU64 = AtomicU64::new(0);

/// 物理帧分配钩子（由 `frame_allocator::frame_alloc` 在持锁期间调用）。
///
/// `available` 为分配完成后的剩余帧数，由调用方在持锁状态下计算后传入，
/// 避免本模块二次加锁造成死锁。
pub fn on_alloc(available: usize) {
    TOTAL_ALLOC.fetch_add(1, Ordering::Relaxed);
    MIN_AVAILABLE.fetch_min(available as u64, Ordering::Relaxed);
}

/// 物理帧回收钩子（由 `frame_allocator::frame_dealloc` 调用）。
pub fn on_dealloc(available: usize) {
    TOTAL_DEALLOC.fetch_add(1, Ordering::Relaxed);
    MIN_AVAILABLE.fetch_min(available as u64, Ordering::Relaxed);
}

/// 当前累计成功分配次数（供 `observe_*` 旁路比对增量）。
#[allow(dead_code)]
pub fn total_alloc() -> u64 {
    TOTAL_ALLOC.load(Ordering::Relaxed)
}

/// 包裹一次 COW 缺页修复，按帧增量与指令数分类统计。
///
/// * 返回 `true` 且帧增量 `>= 1` → `cow_copy_cnt += 1`；
/// * 返回 `true` 且帧增量 `== 0` → `cow_reuse_cnt += 1`；
/// * 返回 `false` → `cow_fault_fail_cnt += 1`（随后由调用方走 `-2` 退出路径）。
pub fn observe_cow_fault<F: FnOnce() -> bool>(repair: F) -> bool {
    let alloc_before = TOTAL_ALLOC.load(Ordering::Relaxed);
    let instret_before = super::read_instret();
    let cycle_before = super::read_cycle();
    let repaired = repair();
    let alloc_after = TOTAL_ALLOC.load(Ordering::Relaxed);
    let instret_after = super::read_instret();
    let cycle_after = super::read_cycle();

    COW_FAULT_CNT.fetch_add(1, Ordering::Relaxed);
    if !repaired {
        COW_FAULT_FAIL_CNT.fetch_add(1, Ordering::Relaxed);
        return false;
    }
    if alloc_after > alloc_before {
        COW_COPY_CNT.fetch_add(1, Ordering::Relaxed);
    } else {
        COW_REUSE_CNT.fetch_add(1, Ordering::Relaxed);
    }
    let instret = instret_after.saturating_sub(instret_before);
    let cycles = cycle_after.saturating_sub(cycle_before);
    COW_FAULT_TOTAL_INSTRET.fetch_add(instret, Ordering::Relaxed);
    COW_FAULT_MAX_INSTRET.fetch_max(instret, Ordering::Relaxed);
    COW_FAULT_TOTAL_CYCLES.fetch_add(cycles, Ordering::Relaxed);
    COW_FAULT_MAX_CYCLES.fetch_max(cycles, Ordering::Relaxed);
    true
}

/// 包裹一次带用户态写回的系统调用，观测其是否触发了共享页分离。
///
/// 若调用前后 `total_alloc_frames` 增量 `>= 1`，说明内核写回路径为共享页
/// 分配了新物理帧，`kwrite_cow_cnt += 1`。
pub fn observe_kwrite_cow<F: FnOnce() -> isize>(call: F) -> isize {
    let before = TOTAL_ALLOC.load(Ordering::Relaxed);
    let result = call();
    let after = TOTAL_ALLOC.load(Ordering::Relaxed);
    if after > before {
        KWRITE_COW_CNT.fetch_add(1, Ordering::Relaxed);
    }
    result
}

/// 读取当前统计（`412 cmd=0`）。
pub fn read() -> MemCowStat {
    let available = crate::mm::available_frames() as u64;
    let min_available = MIN_AVAILABLE.load(Ordering::Relaxed);
    MemCowStat {
        available_frames: available,
        min_available_frames: if min_available == u64::MAX {
            available
        } else {
            min_available
        },
        total_alloc_frames: TOTAL_ALLOC.load(Ordering::Relaxed),
        total_dealloc_frames: TOTAL_DEALLOC.load(Ordering::Relaxed),
        cow_fault_cnt: COW_FAULT_CNT.load(Ordering::Relaxed),
        cow_copy_cnt: COW_COPY_CNT.load(Ordering::Relaxed),
        cow_reuse_cnt: COW_REUSE_CNT.load(Ordering::Relaxed),
        cow_fault_fail_cnt: COW_FAULT_FAIL_CNT.load(Ordering::Relaxed),
        cow_fault_total_instret: COW_FAULT_TOTAL_INSTRET.load(Ordering::Relaxed),
        cow_fault_max_instret: COW_FAULT_MAX_INSTRET.load(Ordering::Relaxed),
        cow_fault_total_cycles: COW_FAULT_TOTAL_CYCLES.load(Ordering::Relaxed),
        cow_fault_max_cycles: COW_FAULT_MAX_CYCLES.load(Ordering::Relaxed),
        kwrite_cow_cnt: KWRITE_COW_CNT.load(Ordering::Relaxed),
        cow_mode: crate::config::COW_MODE_ID as u64,
    }
}

/// 清零统计并把最低可用帧水位重置为当前值（`412 cmd=1`）。
pub fn reset() {
    TOTAL_ALLOC.store(0, Ordering::Relaxed);
    TOTAL_DEALLOC.store(0, Ordering::Relaxed);
    COW_FAULT_CNT.store(0, Ordering::Relaxed);
    COW_COPY_CNT.store(0, Ordering::Relaxed);
    COW_REUSE_CNT.store(0, Ordering::Relaxed);
    COW_FAULT_FAIL_CNT.store(0, Ordering::Relaxed);
    COW_FAULT_TOTAL_INSTRET.store(0, Ordering::Relaxed);
    COW_FAULT_MAX_INSTRET.store(0, Ordering::Relaxed);
    COW_FAULT_TOTAL_CYCLES.store(0, Ordering::Relaxed);
    COW_FAULT_MAX_CYCLES.store(0, Ordering::Relaxed);
    KWRITE_COW_CNT.store(0, Ordering::Relaxed);
    MIN_AVAILABLE.store(crate::mm::available_frames() as u64, Ordering::Relaxed);
}
