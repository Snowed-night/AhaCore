#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::lab4::*;
use eval_abi::{case_selector, lab3_seed, IO_FAIL_BATCH_WRITE};
use user_lib::OpenFlags;

const A: &str = "io_stage3.i3a";
const B: &str = "io_stage3.i3b";
const C: &str = "io_stage3.i3c";

fn failed_batch(seed: u32) -> Outcome {
    let blob = fd(BLOB, OpenFlags::WRONLY)?;
    let (result, window) = capture(32, &[(IO_FAIL_BATCH_WRITE, 2)], || {
        overwrite(blob, CHUNK, seed, 1, true)
    })?;
    let aborted = result.and(close_fd(blob));
    window.emit(
        B,
        "fault",
        CHUNK,
        aborted.is_ok(),
        format_args!(
            "injected={} free_desc_end={} abort_ok={} seed={}",
            window.metrics.virtio_error_cnt,
            window.metrics.virtio_free_desc_now,
            u8::from(aborted.is_ok()),
            seed,
        ),
    );

    let aux = fd(AUX, OpenFlags::WRONLY)?;
    let hot = fd(HOT, OpenFlags::RDONLY)?;
    let (result, window) = capture(35, &[], || {
        check_hot(hot)?;
        overwrite(aux, CHUNK, seed, 2, false)?;
        verify_file(AUX, CHUNK, |offset| seeded_data(seed, 2, offset))
    })?;
    let followup = result
        .and(close_fd(hot))
        .and(close_fd(aux))
        .and_then(|_| verify_file(BLOB, BLOB_LEN, |_| 0));
    window.emit(
        B,
        "followup",
        CHUNK + BLOCK,
        followup.is_ok(),
        format_args!("followup_ok={}", u8::from(followup.is_ok())),
    );
    aborted.and(followup)
}

fn restart_failed_batch(seed: u32) -> Outcome {
    restart(B, BLOB_LEN + CHUNK + BLOCK, || {
        verify_file(BLOB, BLOB_LEN, |_| 0)?;
        verify_file(AUX, CHUNK, |offset| seeded_data(seed, 2, offset))?;
        verify_file(HOT, BLOCK, hot_data)
    })
}

fn restart_mixed(seed: u32) -> Outcome {
    restart(C, BLOB_LEN + BLOCK, || {
        verify_file(HOT, BLOCK, hot_data)?;
        verify_file(BLOB, BLOB_LEN, |offset| seeded_data(seed, 1, offset))
    })
}

#[no_mangle]
fn main() -> i32 {
    let (case, run): (&str, fn(u32) -> Outcome) = match case_selector() {
        b'1' => ("IO_STAGE3.I3A", |seed| blob_workload(A, 31, seed)),
        b'2' => ("IO_STAGE3.I3A", |seed| blob_restart(A, seed)),
        b'3' => ("IO_STAGE3.I3B", failed_batch),
        b'4' => ("IO_STAGE3.I3C", |sector| {
            mixed(C, 33, sector as usize, false)
        }),
        b'5' => ("IO_STAGE3.I3C", restart_mixed),
        b'6' => ("IO_STAGE3.I3B", restart_failed_batch),
        _ => return report("IO_STAGE3", Err("unknown_case")),
    };
    report(case, lab3_seed().and_then(run))
}
