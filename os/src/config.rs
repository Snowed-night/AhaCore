//! Constants in the kernel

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

/// 把十进制字符串解析为 `usize`（编译期可用）。
///
/// 空串或含非法字符时回退到 `default`；`"0"` 正常解析为 `0`。
const fn parse_or(text: &str, default: usize) -> usize {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return default;
    }
    let mut index = 0;
    let mut value = 0usize;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte < b'0' || byte > b'9' {
            return default;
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

/// 全局周期性优先级提升间隔（微秒），由 `MLFQ_BOOST_US` 指定，缺省 `200_000`。
///
/// 取 `0` 表示关闭周期性全局提升。
pub const MLFQ_BOOST_US: usize = match option_env!("MLFQ_BOOST_US") {
    Some(text) => parse_or(text, 200_000),
    None => 200_000,
};

/// 当前编译生效的调度算法标识：0=rr，1=stride，2=mlfq。
#[cfg(sched_algo_rr)]
pub const SCHED_ALGO_ID: usize = 0;
/// 当前编译生效的调度算法标识：0=rr，1=stride，2=mlfq。
#[cfg(sched_algo_stride)]
pub const SCHED_ALGO_ID: usize = 1;
/// 当前编译生效的调度算法标识：0=rr，1=stride，2=mlfq。
#[cfg(sched_algo_mlfq)]
pub const SCHED_ALGO_ID: usize = 2;
/// 未显式指定 `SCHED_ALGO` 时，`lab1_answer` 默认使用 MLFQ。
#[cfg(not(any(sched_algo_rr, sched_algo_stride, sched_algo_mlfq)))]
pub const SCHED_ALGO_ID: usize = 2;

/// 当前编译生效的 fork 页复制策略标识：0=eager，1=cow。
#[cfg(cow_mode_eager)]
pub const COW_MODE_ID: usize = 0;
/// 当前编译生效的 fork 页复制策略标识：0=eager，1=cow。
#[cfg(cow_mode_cow)]
pub const COW_MODE_ID: usize = 1;
/// 未显式指定 `COW_MODE` 时，`lab1_answer` 默认使用写时复制。
#[cfg(not(any(cow_mode_eager, cow_mode_cow)))]
pub const COW_MODE_ID: usize = 1;
