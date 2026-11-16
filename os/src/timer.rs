//! RISC-V timer-related functionality

use crate::config::CLOCK_FREQ;
use crate::sbi::set_timer;
use riscv::register::time;
/// The number of ticks per second
const TICKS_PER_SEC: usize = 100;
/// The number of milliseconds per second
const MSEC_PER_SEC: usize = 1000;
/// The number of microseconds per second
const MICRO_PER_SEC: usize = 1_000_000;
/// Ticks per millisecond and per microsecond
// Dividing first is exact whenever CLOCK_FREQ is a multiple of 1e3 and 1e6, which
// holds for QEMU virt (10 MHz => 10000 ticks/ms, 10 ticks/us). Multiplying first
// would overflow usize once the tick counter passes usize::MAX / 1e6, i.e. after
// roughly 21 days of uptime at 10 MHz.
const TICKS_PER_MS: usize = CLOCK_FREQ / MSEC_PER_SEC;
const TICKS_PER_US: usize = CLOCK_FREQ / MICRO_PER_SEC;
// Reject a CLOCK_FREQ that would truncate to zero and divide by zero at runtime.
const _: () = assert!(
    CLOCK_FREQ % MSEC_PER_SEC == 0,
    "CLOCK_FREQ must be a multiple of 1000"
);
const _: () = assert!(
    CLOCK_FREQ % MICRO_PER_SEC == 0,
    "CLOCK_FREQ must be a multiple of 1000000"
);

/// Get the current time in ticks
pub fn get_time() -> usize {
    time::read()
}

/// get current time in milliseconds
#[allow(dead_code)]
pub fn get_time_ms() -> usize {
    time::read() / TICKS_PER_MS
}

/// get current time in microseconds
pub fn get_time_us() -> usize {
    time::read() / TICKS_PER_US
}

/// Set the next timer interrupt
pub fn set_next_trigger() {
    set_timer(get_time() + CLOCK_FREQ / TICKS_PER_SEC);
}
