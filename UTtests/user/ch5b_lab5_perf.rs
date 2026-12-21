#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::lab5::*;
use eval_abi::{case_selector, lab4_seed};

#[no_mangle]
fn main() -> i32 {
    let key = case_selector();
    let (case, result) = match key {
        b'a' => (
            "LAB5_PERF.A",
            lab4_seed().and_then(|seed| blob_workload("lab5_perf.a", 45, seed)),
        ),
        b'r' => (
            "LAB5_PERF.A",
            lab4_seed().and_then(|seed| blob_restart("lab5_perf.a", seed)),
        ),
        b'1' | b'2' | b'4' => {
            let readers = usize::from(key - b'0');
            (
                "LAB5_PERF.B",
                lab4_seed().and_then(|sector| {
                    cold_readers("lab5_perf.b", 40 + readers, readers, sector as usize, false)
                }),
            )
        }
        b'3' => (
            "LAB5_PERF.C",
            lab4_seed().and_then(|sector| mixed("lab5_perf.c", 43, sector as usize, true)),
        ),
        _ => ("LAB5_PERF", Err("unknown_case")),
    };
    report(case, result)
}
