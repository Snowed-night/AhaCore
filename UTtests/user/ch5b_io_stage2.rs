#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::lab4::*;
use eval_abi::{case_selector, lab3_seed};
use user_lib::OpenFlags;

fn failure_fanout(sector: usize) -> Outcome {
    const CASE: &str = "io_stage2.i2b";
    let fault = cold_readers(CASE, 22, 2, sector, true);
    let retry = fd(HOT, OpenFlags::RDONLY)?;
    let (result, window) = capture(24, &[], || check_hot(retry))?;
    let result = result.and(close_fd(retry));
    window.emit(
        CASE,
        "retry",
        BLOCK,
        result.is_ok(),
        format_args!("retry_ok={} sector={}", u8::from(result.is_ok()), sector),
    );
    fault.and(result)
}

#[no_mangle]
fn main() -> i32 {
    let key = case_selector();
    let (case, result) = match key {
        b'1' => (
            "IO_STAGE2.I2A",
            lab3_seed()
                .and_then(|sector| cold_readers("io_stage2.i2a", 21, 2, sector as usize, false)),
        ),
        b'2' => (
            "IO_STAGE2.I2B",
            lab3_seed().and_then(|sector| failure_fanout(sector as usize)),
        ),
        _ => ("IO_STAGE2", Err("unknown_case")),
    };
    report(case, result)
}
