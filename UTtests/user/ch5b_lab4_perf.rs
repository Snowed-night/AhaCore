#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::lab4::*;
use eval_abi::{case_selector, lab3_seed};

#[no_mangle]
fn main() -> i32 {
    let key = case_selector();
    let (case, result) = match key {
        b'a' => (
            "LAB4_PERF.A",
            lab3_seed().and_then(|seed| blob_workload("lab4_perf.a", 45, seed)),
        ),
        b'r' => (
            "LAB4_PERF.A",
            lab3_seed().and_then(|seed| blob_restart("lab4_perf.a", seed)),
        ),
        b'1' | b'2' | b'4' => {
            let readers = usize::from(key - b'0');
            (
                "LAB4_PERF.B",
                lab3_seed().and_then(|sector| {
                    cold_readers("lab4_perf.b", 40 + readers, readers, sector as usize, false)
                }),
            )
        }
        b'3' => (
            "LAB4_PERF.C",
            lab3_seed().and_then(|sector| mixed("lab4_perf.c", 43, sector as usize, true)),
        ),
        _ => ("LAB4_PERF", Err("unknown_case")),
    };
    report(case, result)
}
