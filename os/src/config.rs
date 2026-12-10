//! Constants in the kernel
//! 编译期开关：`SCHED_ALGO` / `COW_MODE` / `MLFQ_BOOST_US` / `TIMER_HZ`。
//!
//! 本分支是 Lab 1 的**学生起点**：调度器为 Stride，fork 为 eager 整页复制。
//! MLFQ 与 COW 尚未实现，因此显式指定 `SCHED_ALGO=mlfq` 或 `COW_MODE=cow` 时
//! 直接 `compile_error!`，避免"编译通过但没有对应机制"导致的静默错误评分。

#[allow(unused)]

/// user app's stack size
pub const USER_STACK_SIZE: usize = 4096 * 2;
/// kernel stack size
pub const KERNEL_STACK_SIZE: usize = 4096 * 2;
/// kernel heap size
pub const KERNEL_HEAP_SIZE: usize = 0x200_0000;

/// page size : 4KB
pub const PAGE_SIZE: usize = 0x1000;
/// page size bits: 12
pub const PAGE_SIZE_BITS: usize = 0xc;
/// the virtual addr of trapoline
pub const TRAMPOLINE: usize = usize::MAX - PAGE_SIZE + 1;
/// the virtual addr of trap context
pub const TRAP_CONTEXT_BASE: usize = TRAMPOLINE - PAGE_SIZE;
/// QEMU virt timebase-frequency from the device tree (Hz).
pub const CLOCK_FREQ: usize = 10_000_000;
/// the physical memory end
pub const MEMORY_END: usize = 0x88000000;

// ------------------------------- 调度器 -----------------------------------

/// `SCHED_ALGO=mlfq`：本分支尚未实现，禁止选择。
#[cfg(sched_algo_mlfq)]
compile_error!("Lab1 学生分支尚未实现 MLFQ：请实现三级反馈队列后再使用 SCHED_ALGO=mlfq");

/// 调度算法编号（写入 `[METRIC]` 与 `SchedTraceEntry`，便于离线核对）。
#[cfg(sched_algo_rr)]
pub const SCHED_ALGO_ID: usize = 1;
/// Stride 是本分支的起始调度器。
#[cfg(not(any(sched_algo_rr, sched_algo_mlfq)))]
pub const SCHED_ALGO_ID: usize = 2;

/// 三级反馈队列的配额（微秒）。即使尚未实现 MLFQ，也先给出规格书的口径，
/// 供 `remaining_us` 初始化与后续实验使用。
pub const TIME_SLICE_US: [usize; 3] = [10_000, 20_000, 40_000];

/// 全局周期性优先级提升间隔（微秒），由 `MLFQ_BOOST_US` 指定，缺省 `200_000`。
/// 取 `0` 表示关闭周期性全局提升。
pub const MLFQ_BOOST_US: usize = match option_env!("MLFQ_BOOST_US") {
    Some(text) => parse_or(text, 200_000),
    None => 200_000,
};

// -------------------------------- 内存 ------------------------------------

/// `COW_MODE=cow`：本分支尚未实现写时复制，禁止选择。
#[cfg(cow_mode_cow)]
compile_error!("Lab1 学生分支尚未实现写时复制：请实现 COW 后再使用 COW_MODE=cow");

/// 内存 fork 策略编号：`0` = eager，`1` = cow。
#[cfg(cow_mode_cow)]
pub const COW_MODE_ID: usize = 1;
/// 起始实现为 eager 整页复制。
#[cfg(not(cow_mode_cow))]
pub const COW_MODE_ID: usize = 0;

// -------------------------------- 时钟 ------------------------------------

/// 把十进制字符串解析为 `usize`；空串或非法字符返回 `fallback`。
///
/// `make` 即使未指定也会把变量以空串导出（`TIMER_HZ=`），因此必须把空串
/// 视为"未指定"，否则编译期断言会把默认配置判成非法。
const fn parse_or(text: &str, fallback: usize) -> usize {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return fallback;
    }
    let mut index = 0;
    let mut value = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte < b'0' || byte > b'9' {
            return fallback;
        }
        value = value * 10 + (byte - b'0') as usize;
        index += 1;
    }
    value
}

/// 时钟检查频率（Hz），由编译期环境变量 `TIMER_HZ` 指定，缺省 `100`。
///
/// 必须整除 [`CLOCK_FREQ`]，否则编译期断言失败。
pub const TIMER_HZ: usize = match option_env!("TIMER_HZ") {
    Some(text) => parse_or(text, 100),
    None => 100,
};

const _: () = assert!(TIMER_HZ > 0, "TIMER_HZ must be positive");
const _: () = assert!(
    CLOCK_FREQ % TIMER_HZ == 0,
    "TIMER_HZ must divide CLOCK_FREQ (10_000_000)"
);
