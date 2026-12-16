//! Constants in the kernel

#[allow(unused)]

/// user app's stack size
pub const USER_STACK_SIZE: usize = 4096 * 2;
/// 文件系统事务和块设备 I/O 使用的每任务内核栈。
pub const KERNEL_STACK_SIZE: usize = PAGE_SIZE * 8;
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
pub const MEMORY_END: usize = if cfg!(oscomp_runner) { 0x98000000 } else { 0x88000000 };
