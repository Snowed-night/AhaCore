#![no_std]
#![no_main]
//! 建立多级目录并写入跨块数据，供下一次启动验证。
#[macro_use]
extern crate user_lib;

use user_lib::{close, open, write, OpenFlags};

#[no_mangle]
fn main() -> i32 {
    let mut result: isize;
    let path = b"/data\0";
    unsafe {
        core::arch::asm!("ecall", inlateout("a0") usize::MAX => result,
            in("a1") path.as_ptr(), in("a7") 34usize);
    }
    assert_eq!(result, 0);
    unsafe {
        core::arch::asm!("ecall", inlateout("a0") path.as_ptr() => result, in("a7") 49usize);
    }
    assert_eq!(result, 0);
    let path = b"nested\0";
    unsafe {
        core::arch::asm!("ecall", inlateout("a0") usize::MAX => result,
            in("a1") path.as_ptr(), in("a7") 34usize);
    }
    assert_eq!(result, 0);
    let fd = open("./nested/../nested/record\0", OpenFlags::CREATE | OpenFlags::WRONLY);
    assert!(fd >= 0);
    let mut payload = [0; 2048];
    for (i, value) in payload.iter_mut().enumerate() { *value = (i % 251) as u8; }
    assert_eq!(write(fd as usize, &payload), payload.len() as isize);
    assert_eq!(close(fd as usize), 0);
    println!("FS_WRITE PASS");
    0
}
