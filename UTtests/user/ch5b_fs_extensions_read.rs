#![no_std]
#![no_main]
//! 重启后通过相对符号链接读回硬链接，并核对另一个进程写入的数据。
#[macro_use]
extern crate user_lib;

use user_lib::{close, open, read, OpenFlags};

#[no_mangle]
fn main() -> i32 {
    for (path, expected) in [
        ("/data/relative\0", &b"left"[..]),
        ("/data/right\0", &b"right"[..]),
    ] {
        let fd = open(path, OpenFlags::RDONLY);
        assert!(fd >= 0);
        let mut bytes = [0; 8];
        assert_eq!(read(fd as usize, &mut bytes), expected.len() as isize);
        assert_eq!(&bytes[..expected.len()], expected);
        assert_eq!(close(fd as usize), 0);
    }
    println!("FS_EXTENSIONS_READ PASS");
    0
}
