#![no_std]
#![no_main]
//! 在旧读者尚未返回时，检查写入结束后新打开的文件能否读到新数据。
#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use user_lib::{
    close, exit, open, read, semaphore_create, semaphore_down, semaphore_up, thread_create,
    waittid, write, OpenFlags,
};

const HOT: &str = "/order-file\0";
const STREAM: &str = "/order-stream\0";
const OLD: u8 = 17;
const NEW: u8 = 34;
const STREAM_BLOCKS: usize = 24; // 超过文件系统的 16 块缓存。

fn open_file(path: &str, flags: OpenFlags) -> usize {
    let fd = open(path, flags);
    assert!(fd >= 0);
    fd as usize
}

fn read_hot() -> u8 {
    let fd = open_file(HOT, OpenFlags::RDONLY);
    let mut data = [0; 512];
    assert_eq!(read(fd, &mut data), 512);
    assert_eq!(close(fd), 0);
    assert!(data.iter().all(|byte| *byte == data[0]));
    data[0]
}

fn read_stream() {
    let fd = open_file(STREAM, OpenFlags::RDONLY);
    let mut data = [0; 512];
    for _ in 0..STREAM_BLOCKS {
        assert_eq!(read(fd, &mut data), 512);
        assert_eq!(data[0], 99);
    }
    assert_eq!(close(fd), 0);
}

fn writer(_: usize) -> ! {
    let fd = open_file(HOT, OpenFlags::WRONLY);
    assert_eq!(write(fd, &[NEW; 512]), 512);
    assert_eq!(close(fd), 0);
    exit(0);
}

fn earlier_reader(_: usize) -> ! {
    exit(read_hot() as i32);
}

#[no_mangle]
fn main() -> i32 {
    let fd = open_file(HOT, OpenFlags::CREATE | OpenFlags::WRONLY);
    assert_eq!(write(fd, &[OLD; 512]), 512);
    assert_eq!(close(fd), 0);
    let fd = open_file(STREAM, OpenFlags::CREATE | OpenFlags::WRONLY);
    for _ in 0..STREAM_BLOCKS {
        assert_eq!(write(fd, &[99; 512]), 512);
    }
    assert_eq!(close(fd), 0);

    // 信号量依次表示写入已准备、旧读已完成、新读已完成。
    for id in 0..3 { assert_eq!(semaphore_create(0), id); }
    assert_eq!(eval_abi::ecall3(411, 6, 8, 23), 0);
    let w = thread_create(writer as usize, 0);
    assert_eq!(w, 1);
    assert_eq!(semaphore_down(0), 0);
    read_stream();
    let r = thread_create(earlier_reader as usize, 0);
    assert_eq!(r, 2);
    assert_eq!(waittid(w as usize), 0);

    read_stream();
    let observed = read_hot();
    semaphore_up(2);
    assert!(eval_abi::ecall3(411, 6, 9, 0) >= 0);
    let earlier = waittid(r as usize) as u8;
    assert!(earlier == OLD || earlier == NEW);
    println!("FS_READ_AFTER_WRITE observed={} expected={}", observed, NEW);
    if observed != NEW {
        println!("[FAIL] IO_STAGE2.I2C reason=stale_after_write observed={} expected={}", observed, NEW);
        return 1;
    }
    println!("FS_READ_AFTER_WRITE PASS");
    0
}
