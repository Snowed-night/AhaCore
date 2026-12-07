#![no_std]
#![no_main]
//! 两个线程并发打开并读取同一文件，分别验证读到的数据。
#[macro_use]
extern crate user_lib;

use user_lib::{close, exit, open, read, thread_create, waittid, OpenFlags};

fn reader(_arg: usize) -> ! {
    let fd = open("/data/nested/record\0", OpenFlags::RDONLY);
    assert!(fd >= 0);
    let mut buffer = [0; 64];
    assert_eq!(read(fd as usize, &mut buffer), 64);
    for (i, value) in buffer.iter().enumerate() { assert_eq!(*value, (i % 251) as u8); }
    assert_eq!(close(fd as usize), 0);
    exit(0);
}

#[no_mangle]
fn main() -> i32 {
    let first = thread_create(reader as usize, 0);
    let second = thread_create(reader as usize, 0);
    assert!(first > 0 && second > 0);
    assert_eq!(waittid(first as usize), 0);
    assert_eq!(waittid(second as usize), 0);
    println!("FS_PARALLEL PASS");
    0
}
