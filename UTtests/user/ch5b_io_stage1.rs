#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::lab4::*;
use eval_abi::{case_selector, lab3_seed};
use user_lib::OpenFlags;

fn interrupt_wait(seed: u32) -> Outcome {
    const CASE: &str = "io_stage1.i1a";
    let hot = fd(HOT, OpenFlags::RDONLY)?;
    let (read, window) = capture(11, &[], || check_hot(hot))?;
    let read = read.and(close_fd(hot));
    window.emit(
        CASE,
        "read",
        BLOCK,
        read.is_ok(),
        format_args!("workers_ok={}", u8::from(read.is_ok())),
    );

    let aux = fd(AUX, OpenFlags::WRONLY)?;
    let (write, window) = capture(14, &[], || overwrite(aux, BLOCK, seed, 2, false))?;
    let write = write.and(close_fd(aux)).and_then(|_| {
        verify_file(AUX, CHUNK, |offset| {
            if offset < BLOCK {
                seeded_data(seed, 2, offset)
            } else {
                0
            }
        })
    });
    window.emit(
        CASE,
        "write",
        BLOCK,
        write.is_ok(),
        format_args!("seed={}", seed),
    );
    read.and(write)
}

fn descriptor_batch(seed: u32) -> Outcome {
    const CASE: &str = "io_stage1.i1b";
    let blob = fd(BLOB, OpenFlags::WRONLY)?;
    let (result, window) = capture(12, &[], || overwrite(blob, CHUNK, seed, 1, false))?;
    let result = result.and(close_fd(blob)).and_then(|_| {
        verify_file(BLOB, BLOB_LEN, |offset| {
            if offset < CHUNK {
                seeded_data(seed, 1, offset)
            } else {
                0
            }
        })
    });
    window.emit(
        CASE,
        "write",
        CHUNK,
        result.is_ok(),
        format_args!("seed={}", seed),
    );
    result
}

fn interleaved(seed: u32) -> Outcome {
    let blob = fd(BLOB, OpenFlags::WRONLY)?;
    let aux = fd(AUX, OpenFlags::WRONLY)?;
    let hot = fd(HOT, OpenFlags::RDONLY)?;
    let jobs = [Job::blob(blob), Job::aux(aux), Job::hot(hot, false)];
    let (status, window) = Workers::prepare(&jobs, seed, false)?.measure(13, &[])?;
    let result = status
        .all_ok
        .then_some(())
        .ok_or("interleaved_data")
        .and(close_fd(blob))
        .and(close_fd(aux))
        .and(close_fd(hot))
        .and_then(|_| verify_blob(seed));
    window.emit(
        "io_stage1.i1c",
        "write",
        BLOB_LEN + CHUNK,
        result.is_ok(),
        format_args!("workers_ok={} writers=2 seed={}", status.workers_ok, seed),
    );
    result
}

fn restart_interleaved(seed: u32) -> Outcome {
    restart("io_stage1.i1c", BLOB_LEN + CHUNK + BLOCK, || {
        verify_file(BLOB, BLOB_LEN, |offset| seeded_data(seed, 1, offset))?;
        verify_file(AUX, CHUNK, |offset| seeded_data(seed, 2, offset))?;
        verify_file(HOT, BLOCK, hot_data)
    })
}

#[no_mangle]
fn main() -> i32 {
    let (case, run): (&str, fn(u32) -> Outcome) = match case_selector() {
        b'1' => ("IO_STAGE1.I1A", interrupt_wait),
        b'2' => ("IO_STAGE1.I1B", descriptor_batch),
        b'3' => ("IO_STAGE1.I1C", interleaved),
        b'4' => ("IO_STAGE1.I1C", restart_interleaved),
        _ => return report("IO_STAGE1", Err("unknown_case")),
    };
    report(case, lab3_seed().and_then(run))
}
