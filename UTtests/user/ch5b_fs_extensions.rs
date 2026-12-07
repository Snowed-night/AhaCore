#![no_std]
#![no_main]
//! 在已有 /data 目录中验证链接、打开句柄及两个进程的写入。
#[macro_use]
extern crate user_lib;

use user_lib::{close, exit, fork, link, open, read, unlink, waitpid, write, OpenFlags};

fn symlink(target: &str, path: &str) -> isize {
    let result: isize;
    unsafe {
        core::arch::asm!("ecall", inlateout("a0") target.as_ptr() as usize => result,
            in("a1") -100isize, in("a2") path.as_ptr(), in("a7") 36usize);
    }
    result
}

#[no_mangle]
fn main() -> i32 {
    let original = "/data/source\0";
    let alias = "/data/alias\0";
    let soft = "/data/by-name\0";
    let fd = open(original, OpenFlags::CREATE | OpenFlags::RDWR);
    assert!(fd >= 0);
    assert_eq!(link(original, alias), 0);
    assert_eq!(symlink("source\0", soft), 0);
    let held = open(soft, OpenFlags::RDONLY);
    assert!(held >= 0);
    let writer = open(alias, OpenFlags::WRONLY);
    assert!(writer >= 0);
    assert_eq!(write(writer as usize, b"shared"), 6);
    assert_eq!(close(writer as usize), 0);
    assert_eq!(unlink(original), 0);
    assert!(open(soft, OpenFlags::RDONLY) < 0);
    assert_eq!(unlink(soft), 0);
    assert_eq!(unlink(alias), 0);
    let mut bytes = [0; 6];
    assert_eq!(read(held as usize, &mut bytes), 6);
    assert_eq!(&bytes, b"shared");
    assert_eq!(close(held as usize), 0);
    assert_eq!(close(fd as usize), 0);

    let left = open("/data/left\0", OpenFlags::CREATE | OpenFlags::WRONLY);
    let right = open("/data/right\0", OpenFlags::CREATE | OpenFlags::WRONLY);
    assert!(left >= 0 && right >= 0);
    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        assert_eq!(write(left as usize, b"left"), 4);
        exit(0);
    }
    assert_eq!(write(right as usize, b"right"), 5);
    let mut status = -1;
    assert_eq!(waitpid(child as usize, &mut status), child);
    assert_eq!(status, 0);
    assert_eq!(close(left as usize), 0);
    assert_eq!(close(right as usize), 0);
    assert_eq!(link("/data/left\0", "/data/kept\0"), 0);
    assert_eq!(symlink("kept\0", "/data/relative\0"), 0);
    assert_eq!(unlink("/data/left\0"), 0);
    println!("FS_EXTENSIONS PASS");
    0
}
