#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::{case_selector, fs_metrics, get_time_us, raw_syscall};
use user_lib::{close, open, read, OpenFlags};

const BLOCK_SIZE: usize = 512;
const PRIMER_BLOCKS: usize = 16;
const HOT_FILES: usize = 8;
const COLD_FILES: usize = 64;
const TRACE_L2B: usize = 5;

type Check = Result<(), &'static str>;

fn open_numbered(prefix: u8, index: usize) -> Result<usize, &'static str> {
    let name = [b'/', prefix, b'0' + (index / 10) as u8, b'0' + (index % 10) as u8, 0];
    let path = core::str::from_utf8(&name).expect("ASCII file name");
    let fd = open(path, OpenFlags::RDONLY);
    (fd >= 0).then_some(fd as usize).ok_or("fixture_open")
}

fn prime() -> Check {
    let fd = open("/primer\0", OpenFlags::RDONLY);
    if fd < 0 {
        return Err("primer_open");
    }
    let mut block = [0; BLOCK_SIZE];
    let complete = (0..PRIMER_BLOCKS).all(|_| read(fd as usize, &mut block) == BLOCK_SIZE as isize);
    let closed = close(fd as usize);
    if !complete {
        return Err("primer_short_read");
    }
    (closed == 0).then_some(()).ok_or("primer_close")
}

fn read_byte(fd: usize, byte: &mut [u8; 1], expected: u8) -> Check {
    if read(fd, byte) != 1 {
        return Err("short_read");
    }
    (byte[0] == expected).then_some(()).ok_or("data_mismatch")
}

fn hot_byte(index: usize, offset: usize) -> u8 {
    (0x31 + 13 * index + 17 * offset) as u8
}

fn workload(hot: &[usize; HOT_FILES], cold: &[usize; COLD_FILES], byte: &mut [u8; 1]) -> Check {
    for (round, &fd) in cold.iter().enumerate() {
        read_byte(fd, byte, (0x92 + 7 * round) as u8)?;
        for (index, &fd) in hot.iter().enumerate() {
            read_byte(fd, byte, hot_byte(index, round + 1))?;
        }
    }
    Ok(())
}

fn l2b() -> Check {
    let mut hot = [0; HOT_FILES];
    let mut cold = [0; COLD_FILES];
    for (index, fd) in hot.iter_mut().enumerate() {
        *fd = open_numbered(b'H', index)?;
    }
    for (index, fd) in cold.iter_mut().enumerate() {
        *fd = open_numbered(b'C', index)?;
    }

    prime()?;
    let mut byte = [0];
    for (index, &fd) in hot.iter().enumerate() {
        read_byte(fd, &mut byte, hot_byte(index, 0))?;
    }

    let before = fs_metrics().ok_or("fs_metrics_read")?;
    if raw_syscall(411, [6, 6, TRACE_L2B]) != 0 {
        return Err("trace_start");
    }
    let start = get_time_us();
    let result = workload(&hot, &cold, &mut byte);
    let elapsed = get_time_us() - start;
    let after = fs_metrics();
    let stopped = raw_syscall(411, [6, 7, 0]);

    for &fd in hot.iter().chain(&cold) {
        if close(fd) != 0 {
            return Err("fixture_close");
        }
    }
    result?;
    if stopped < 0 {
        return Err("trace_stop");
    }

    let after = after.ok_or("fs_metrics_read")?;
    let reads = after.dev_read_blocks - before.dev_read_blocks;
    let writes = after.dev_write_blocks - before.dev_write_blocks;
    let flushes = after.dev_flushes - before.dev_flushes;
    println!(
        "[METRIC] case=fs_stage2.l2b bytes={} dev_read_blocks={} dev_write_blocks={} dev_flushes={} elapsed_us={} data_ok=1",
        COLD_FILES * (HOT_FILES + 1), reads, writes, flushes, elapsed
    );
    (writes == 0 && flushes == 0).then_some(()).ok_or("read_window_wrote")
}

#[no_mangle]
fn main() -> i32 {
    let result = match case_selector() {
        b'1' => l2b(),
        _ => Err("invalid_case"),
    };
    match result {
        Ok(()) => {
            println!("[PASS] FS_STAGE2.L2B");
            0
        }
        Err(reason) => {
            println!("[FAIL] FS_STAGE2.L2B reason={}", reason);
            1
        }
    }
}
