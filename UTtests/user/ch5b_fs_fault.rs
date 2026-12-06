#![no_std]
#![no_main]
//! 并发读同一冷块时，设备失败需要返回给两个等待者。
#[macro_use]
extern crate user_lib;

use user_lib::{exit, open, thread_create, waittid, OpenFlags};

fn reader(_arg: usize) -> ! {
    assert_eq!(open("/data/nested/record\0", OpenFlags::RDONLY), -1);
    exit(0);
}

#[no_mangle]
fn main() -> i32 {
    let a = thread_create(reader as usize, 0);
    let b = thread_create(reader as usize, 0);
    assert!(a > 0 && b > 0);
    assert_eq!(waittid(a as usize), 0);
    assert_eq!(waittid(b as usize), 0);
    println!("FS_FAULT PASS");
    0
}
