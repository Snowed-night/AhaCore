#![no_std]
#![no_main]

//! 在 QEMU 中验证匿名页、跨页系统调用写回与 fork 隔离。
#[macro_use]
extern crate user_lib;

use user_lib::{exit, fork, mmap, munmap, waitpid, yield_};

const BASE: usize = 0x4000_0000;
const PAGE_SIZE: usize = 4096;
const TIMEVAL: usize = BASE + PAGE_SIZE - 8;

fn byte(addr: usize) -> u8 {
    unsafe { (addr as *const u8).read_volatile() }
}

fn put(addr: usize, value: u8) {
    unsafe { (addr as *mut u8).write_volatile(value) }
}

fn check_wait(pid: usize, expected: i32) {
    let mut status = 0;
    assert_eq!(waitpid(pid, &mut status), pid as isize);
    assert_eq!(status, expected);
}

#[no_mangle]
fn main() -> i32 {
    assert_eq!(mmap(BASE, 2 * PAGE_SIZE, 3), 0);
    for offset in 0..16 {
        put(TIMEVAL + offset, 0xa5);
    }
    put(BASE, 17);
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        assert_eq!(byte(BASE), 17);
        put(BASE, 42);
        let result: isize;
        unsafe {
            core::arch::asm!(
                "ecall",
                inlateout("a0") TIMEVAL => result,
                in("a1") 0usize,
                in("a7") 169usize,
            );
        }
        assert_eq!(result, 0);
        assert_ne!(byte(TIMEVAL + 15), 0xa5);
        let nested = fork();
        assert!(nested >= 0);
        if nested == 0 {
            put(BASE, 91);
            exit(23);
        }
        check_wait(nested as usize, 23);
        assert_eq!(byte(BASE), 42);
        assert_eq!(munmap(BASE, 2 * PAGE_SIZE), 0);
        exit(19);
    }
    yield_();
    check_wait(pid as usize, 19);
    assert_eq!(byte(BASE), 17);
    for offset in 0..16 {
        assert_eq!(byte(TIMEVAL + offset), 0xa5);
    }
    put(BASE, 51);
    assert_eq!(byte(BASE), 51);
    assert_eq!(munmap(BASE, 2 * PAGE_SIZE), 0);
    println!("COW_TEST PASS");
    0
}
