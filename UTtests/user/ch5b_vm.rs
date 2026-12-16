//! Lab2 匿名页与换页回归。使用 64 页驻留配额，对照 FIFO 与 Clock。
#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use core::ptr::{read_volatile, write_volatile};
use user_lib::{exit, fork, mmap, munmap, syscall, waitpid};
const SYSCALL_GET_TIME: usize = 169;

const BASE: usize = 0x4800_0000;
const PAGE: usize = 4096;
const SYSCALL_VM_STAT: usize = 481;

fn stat(key: usize) -> isize {
    syscall(SYSCALL_VM_STAT, [key, 0, 0])
}

fn get(i: usize) -> u8 {
    unsafe { read_volatile((BASE + i * PAGE) as *const u8) }
}

fn set(i: usize, x: u8) {
    unsafe { write_volatile((BASE + i * PAGE) as *mut u8, x) }
}

#[no_mangle]
pub fn main() -> i32 {
    let before = eval_abi::mem_read().total_alloc_frames;
    assert_eq!(mmap(BASE, 1024 * PAGE, 3), 0);
    assert_eq!(stat(0), 0);
    assert_eq!(eval_abi::mem_read().total_alloc_frames, before);
    assert_eq!(mmap(BASE + PAGE, PAGE, 3), -1);
    assert_eq!(munmap(BASE + 1023 * PAGE, 2 * PAGE), -1);
    for i in 0..512 {
        assert_eq!(get(i), 0);
    }
    assert_eq!(stat(0), 0);
    let after_read = eval_abi::mem_read().total_alloc_frames;
    // 512 个连续虚拟页仅需要新增页表，所有读访问共用一个零页。
    assert!(after_read - before <= 2);
    set(1, 23);
    assert_eq!(eval_abi::mem_read().total_alloc_frames, after_read + 1);
    assert_eq!(get(2), 0);
    assert_eq!(stat(0), 1);
    assert_eq!(syscall(SYSCALL_GET_TIME, [BASE + 901 * PAGE - 4, 0, 0]), 0);
    assert_eq!(stat(0), 3);
    assert_eq!(munmap(BASE + 100 * PAGE, 800 * PAGE), 0);
    assert_eq!(munmap(BASE, 100 * PAGE), 0);
    assert_eq!(munmap(BASE + 900 * PAGE, 124 * PAGE), 0);
    assert_eq!(stat(0), 0);
    println!("LAZY ZERO PASS");

    assert_eq!(mmap(BASE, 128 * PAGE, 3), 0);
    for i in 0..65 {
        set(i, (i + 1) as u8);
    }
    assert_eq!(stat(0), 64);
    assert_eq!(stat(1), 1);
    // 第一圈清除访问位后重复访问页 1，Clock 应保留该页，FIFO 会淘汰。
    assert_eq!(get(1), 2);
    set(65, 66);
    assert_eq!(get(1), 2);
    let reloads = stat(2);
    println!("VM_TRACE chances={} hot_reloads={}", stat(3), reloads);
    assert_eq!(reloads, if stat(3) == 0 { 1 } else { 0 });

    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        assert_eq!(get(0), 1);
        set(0, 99);
        set(1, 100);
        set(127, 101);
        assert_eq!(get(0), 99);
        exit(0);
    }
    let mut code = -1;
    assert_eq!(waitpid(child as usize, &mut code), child);
    assert_eq!(code, 0);
    assert_eq!(get(127), 0);
    for i in 66..128 {
        set(i, (i + 1) as u8);
    }
    for i in 0..128 {
        assert_eq!(get(i), (i + 1) as u8);
    }
    assert!(stat(1) > 64 && stat(2) > 0);
    assert_eq!(munmap(BASE, 128 * PAGE), 0);
    assert_eq!(stat(0), 0);
    assert_eq!(stat(4), 0);
    println!("VM_TEST PASS");
    0
}
