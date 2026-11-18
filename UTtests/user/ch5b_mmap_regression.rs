//! 验证匿名映射的范围、权限、fork 隔离和页帧回收。
#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use core::ptr::{read_volatile, write_volatile};
use user_lib::{exit, fork, mmap, munmap, sbrk, waitpid};

const PAGE_SIZE: usize = 4096;
const START: usize = 0x4000_0000;
const USER_END: usize = 1 << 38;
const READ: usize = 1;
const WRITE: usize = 2;
const EXECUTE: usize = 4;
const READ_WRITE: usize = READ | WRITE;

fn load(addr: usize) -> u8 {
    unsafe { read_volatile(addr as *const u8) }
}

fn store(addr: usize, value: u8) {
    unsafe { write_volatile(addr as *mut u8, value) }
}

fn check_child(action: impl FnOnce(), expected_exit: i32) {
    let pid = fork();
    assert!(pid >= 0);
    if pid == 0 {
        action();
        exit(0);
    }
    let mut exit_code = 0;
    assert_eq!(waitpid(pid as usize, &mut exit_code), pid);
    assert_eq!(exit_code, expected_exit);
}

fn check_range_errors() {
    assert_eq!(mmap(START, 0, READ), 0);
    assert_eq!(munmap(START, 0), 0);
    assert_eq!(mmap(START, 0, 0), -1);
    assert_eq!(mmap(START, usize::MAX, READ_WRITE), -1);
    assert_eq!(munmap(START, usize::MAX), -1);
    assert_eq!(mmap(USER_END - PAGE_SIZE, PAGE_SIZE + 1, READ), -1);
    assert_eq!(munmap(USER_END - PAGE_SIZE, PAGE_SIZE + 1), -1);
    assert_eq!(mmap(USER_END, PAGE_SIZE, READ), -1);
    assert_eq!(mmap(START + (1 << 39), PAGE_SIZE, READ), -1);
    assert_eq!(mmap(usize::MAX - PAGE_SIZE + 1, PAGE_SIZE, READ), -1);
    assert_eq!(mmap(START, 128 * 1024 * 1024, READ_WRITE), -1);
    assert_eq!(mmap(USER_END - PAGE_SIZE, PAGE_SIZE, READ), 0);
    assert_eq!(munmap(USER_END - PAGE_SIZE, PAGE_SIZE), 0);

    let heap_start = sbrk(0) as usize;
    assert_eq!(mmap(heap_start, PAGE_SIZE, READ_WRITE), 0);
    assert_eq!(sbrk(PAGE_SIZE as i32), -1);
    assert_eq!(sbrk(0) as usize, heap_start);
    assert_eq!(munmap(heap_start, PAGE_SIZE), 0);
    assert_eq!(sbrk(PAGE_SIZE as i32) as usize, heap_start);
    assert_eq!(munmap(heap_start, PAGE_SIZE), -1);
    assert_eq!(sbrk(-(PAGE_SIZE as i32)) as usize, heap_start + PAGE_SIZE);
}

fn check_unmap() {
    let middle = START + PAGE_SIZE;
    let last = middle + PAGE_SIZE;
    assert_eq!(mmap(middle, PAGE_SIZE + 1, READ_WRITE), 0);
    store(last, 42);

    assert_eq!(mmap(START, PAGE_SIZE + 1, READ_WRITE), -1);
    assert_eq!(mmap(START, PAGE_SIZE, READ_WRITE), 0);
    assert_eq!(mmap(middle, PAGE_SIZE, READ_WRITE), -1);
    assert_eq!(munmap(START, 3 * PAGE_SIZE + 1), -1);
    assert_eq!(load(last), 42);

    store(middle, 17);
    check_child(
        || {
            assert_eq!(load(middle), 17);
            assert_eq!(munmap(middle, 1), 0);
            load(middle);
        },
        -2,
    );
    assert_eq!(load(middle), 17);
    assert_eq!(munmap(middle, 1), 0);
    check_child(
        || {
            assert_eq!(load(last), 42);
            store(last, 21);
        },
        0,
    );
    assert_eq!(load(last), 42);

    assert_eq!(mmap(middle, PAGE_SIZE, READ_WRITE), 0);
    assert_eq!(load(middle), 0);
    assert_eq!(munmap(START, 3 * PAGE_SIZE), 0);
    assert_eq!(munmap(START, PAGE_SIZE), -1);
}

fn check_permissions() {
    assert_eq!(mmap(START, PAGE_SIZE, READ), 0);
    assert_eq!(load(START), 0);
    check_child(|| store(START, 1), -2);
    assert_eq!(munmap(START, PAGE_SIZE), 0);

    assert_eq!(mmap(START, PAGE_SIZE, WRITE), 0);
    check_child(
        || {
            load(START);
        },
        -2,
    );
    assert_eq!(munmap(START, PAGE_SIZE), 0);

    assert_eq!(mmap(START, PAGE_SIZE, EXECUTE), 0);
    check_child(
        || {
            load(START);
        },
        -2,
    );
    assert_eq!(munmap(START, PAGE_SIZE), 0);
}

fn check_frame_reuse() {
    const LEN: usize = 16 * 1024 * 1024;
    for _ in 0..9 {
        assert_eq!(mmap(START, LEN, READ_WRITE), 0);
        assert_eq!(load(START + LEN - 1), 0);
        store(START + LEN - 1, 1);
        assert_eq!(munmap(START, LEN), 0);
    }
}

#[no_mangle]
pub fn main() -> i32 {
    check_range_errors();
    check_unmap();
    check_permissions();
    check_frame_reuse();
    println!("MMAP PASS");
    0
}
