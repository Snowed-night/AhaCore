//! RISC-V timer-related functionality

use crate::config::CLOCK_FREQ;
use crate::sbi::set_timer;
use riscv::register::time;
mod sleep;
pub(crate) use sleep::{sleep, wake_expired};
/// The number of ticks per second
pub(crate) const TICKS_PER_SEC: usize = 100;
/// The number of milliseconds per second
const MSEC_PER_SEC: usize = 1000;
/// The number of microseconds per second
const MICRO_PER_SEC: usize = 1_000_000;
// Divide by ticks per unit to avoid overflow in the conversion.
const TICKS_PER_MS: usize = CLOCK_FREQ / MSEC_PER_SEC;
const TICKS_PER_US: usize = CLOCK_FREQ / MICRO_PER_SEC;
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
