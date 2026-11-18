//! 验证 sys_get_time 能完整写回跨页的 TimeVal。
#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use core::{mem::size_of, ptr};
use user_lib::{syscall, SYSCALL_GETTIMEOFDAY};

const WORDS_PER_PAGE: usize = 4096 / size_of::<usize>();

#[repr(align(4096))]
struct Pages([usize; 2 * WORDS_PER_PAGE]);

static mut BUFFER: Pages = Pages([0; 2 * WORDS_PER_PAGE]);

#[no_mangle]
pub fn main() -> i32 {
    let base = unsafe { ptr::addr_of_mut!(BUFFER.0).cast::<usize>() };
    // sec 在第一页末尾，usec 在第二页开头。
    let sec = unsafe { base.add(WORDS_PER_PAGE - 1) };
    let usec = unsafe { sec.add(1) };
    unsafe {
        ptr::write_volatile(sec, usize::MAX);
        ptr::write_volatile(usec, usize::MAX);
    }

    assert_eq!(syscall(SYSCALL_GETTIMEOFDAY, [sec as usize, 0, 0]), 0);
    assert_ne!(unsafe { ptr::read_volatile(sec) }, usize::MAX);
    assert!(unsafe { ptr::read_volatile(usec) } < 1_000_000);
    assert_eq!(syscall(SYSCALL_GETTIMEOFDAY, [0, 0, 0]), -1);
    println!("GET_TIME PASS");
    0
}
