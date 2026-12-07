#![no_std]
#![no_main]
//! 重启后检查目录、文件长度和各块内容。
#[macro_use]
extern crate user_lib;

use user_lib::{close, open, read, OpenFlags};

#[no_mangle]
fn main() -> i32 {
    let fd = open("/data/nested/record\0", OpenFlags::RDONLY);
    assert!(fd >= 0);
    let mut payload = [0; 2048];
    assert_eq!(read(fd as usize, &mut payload), payload.len() as isize);
    for (i, value) in payload.iter().enumerate() { assert_eq!(*value, (i % 251) as u8); }
    assert_eq!(read(fd as usize, &mut payload), 0);
    assert_eq!(close(fd as usize), 0);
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
    println!("FS_READ PASS");
    0
}
