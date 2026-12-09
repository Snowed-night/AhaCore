#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::{case_selector, fs_metrics, get_time_us, raw_syscall};
use user_lib::{close, open, read, write, OpenFlags};

const BLOCK_SIZE: usize = 512;
const PATH: &str = "/wal_one\0";
const TRACE_J3D: usize = 1;

type Check = Result<(), &'static str>;

fn old_byte(offset: usize) -> u8 {
    (0x23 + 19 * offset) as u8
}

fn new_byte(offset: usize) -> u8 {
    (0x51 + 37 * offset) as u8
}

fn verify(byte_at: fn(usize) -> u8, mismatch: &'static str) -> Check {
    let fd = open(PATH, OpenFlags::RDONLY);
    if fd < 0 {
        return Err("image_open");
    }
    let fd = fd as usize;
    let mut block = [0; BLOCK_SIZE];
    let count = read(fd, &mut block);
    let eof = read(fd, &mut [0]);
    let closed = close(fd);
    if count != BLOCK_SIZE as isize {
        return Err("image_short_read");
    }
    if eof != 0 {
        return Err("image_eof");
    }
    if closed != 0 {
        return Err("image_close");
    }
    if let Some(offset) = block.iter().enumerate().position(|(i, &byte)| byte != byte_at(i)) {
        println!("image mismatch offset={}", offset);
        return Err(mismatch);
    }
    Ok(())
}

fn write_block() -> Check {
    let fd = open(PATH, OpenFlags::RDWR);
    if fd < 0 {
        return Err("write_open");
    }
    let fd = fd as usize;
    verify(old_byte, "fixture_mismatch")?;
    let mut block = [0; BLOCK_SIZE];
    for (offset, byte) in block.iter_mut().enumerate() {
        *byte = new_byte(offset);
    }

    let before = fs_metrics().ok_or("fs_metrics_read")?;
    if raw_syscall(411, [6, 6, TRACE_J3D]) != 0 {
        return Err("trace_start");
    }
    let start = get_time_us();
    let count = write(fd, &block);
    let elapsed = get_time_us() - start;
    let after = fs_metrics();
    let stopped = raw_syscall(411, [6, 7, 0]);
    let closed = close(fd);
    if count != BLOCK_SIZE as isize {
        return Err("short_write");
    }
    if stopped < 0 {
        return Err("trace_stop");
    }
    if closed != 0 {
        return Err("write_close");
    }
    let after = after.ok_or("fs_metrics_read")?;
    verify(new_byte, "post_write_mismatch")?;
    println!(
        "[METRIC] case=fs_stage3.j3d phase=write bytes={} dev_read_blocks={} dev_write_blocks={} dev_write_batches={} dev_flushes={} journal_data_writes={} journal_header_writes={} data_area_writes={} write_us={} data_ok=1",
        BLOCK_SIZE,
        after.dev_read_blocks - before.dev_read_blocks,
        after.dev_write_blocks - before.dev_write_blocks,
        after.dev_write_batches - before.dev_write_batches,
        after.dev_flushes - before.dev_flushes,
        after.journal_data_writes - before.journal_data_writes,
        after.journal_header_writes - before.journal_header_writes,
        after.data_area_writes - before.data_area_writes,
        elapsed
    );
    Ok(())
}

fn reboot_read() -> Check {
    let start = get_time_us();
    verify(new_byte, "reboot_mismatch")?;
    println!(
        "[METRIC] case=fs_stage3.j3d phase=read bytes_verified={} reboot_data_ok=1 eof=1 read_us={}",
        BLOCK_SIZE, get_time_us() - start
    );
    Ok(())
}

#[no_mangle]
fn main() -> i32 {
    let result = match case_selector() {
        b'1' => write_block(),
        b'2' => reboot_read(),
        _ => Err("invalid_case"),
    };
    match result {
        Ok(()) => {
            println!("[PASS] FS_STAGE3.J3D");
            0
        }
        Err(reason) => {
            println!("[FAIL] FS_STAGE3.J3D reason={}", reason);
            1
        }
    }
}
