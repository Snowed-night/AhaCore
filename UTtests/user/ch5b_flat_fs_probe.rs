#![no_std]
#![no_main]
//! 验证 Lab3 起点可以通过文件描述符读写根目录文件。
#[macro_use]
extern crate user_lib;

use user_lib::{close, open, read, write, OpenFlags};

#[no_mangle]
fn main() -> i32 {
    let path = "/baseline\0";
    let fd = open(path, OpenFlags::CREATE | OpenFlags::WRONLY);
    assert!(fd >= 0);
    assert_eq!(write(fd as usize, b"easy-fs"), 7);
    assert_eq!(close(fd as usize), 0);
    let fd = open(path, OpenFlags::RDONLY);
    assert!(fd >= 0);
    let mut bytes = [0; 7];
    assert_eq!(read(fd as usize, &mut bytes), 7);
    assert_eq!(&bytes, b"easy-fs");
    assert_eq!(close(fd as usize), 0);
    println!("FLAT_FS PASS");
    0
}
