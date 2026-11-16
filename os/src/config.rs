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
/// QEMU virt timebase frequency in Hz
// Taken from the device tree QEMU generates for `-machine virt`
// (`timebase-frequency = <0x989680>`, i.e. 10 MHz). The `time` CSR and the SBI
// timer both count in these ticks; see `timer.rs` for the conversions.
pub const CLOCK_FREQ: usize = 10_000_000;
/// the physical memory end
pub const MEMORY_END: usize = 0x88000000;
