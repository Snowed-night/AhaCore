//! 验证 shell 通过 fork + exec 启动新程序后，sbrk 能查询并扩展新堆。
#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use core::ptr;
use user_lib::sbrk;

const PAGE_SIZE: i32 = 4096;
const EXTRA_SIZE: usize = 8 * PAGE_SIZE as usize;
// 增大 ELF 的 .bss，让探针的堆起点与原课程程序的堆起点不同。
static mut EXTRA: [u8; EXTRA_SIZE] = [0; EXTRA_SIZE];

#[no_mangle]
pub fn main() -> i32 {
    // 用 volatile 写入保留这块静态空间，防止编译器消除它。
    unsafe {
        ptr::write_volatile(ptr::addr_of_mut!(EXTRA).cast::<u8>().add(EXTRA_SIZE - 1), 1);
    }

    let before = sbrk(0);
    let grow = sbrk(PAGE_SIZE);
    let after = sbrk(0);
    println!("EXEC_HEAP before={} grow={} after={}", before, grow, after);
    if before <= 0 || grow != before || after != before + PAGE_SIZE as isize {
        return 1;
    }

    // 验证新增的页确实已映射并可读写。
    let addr = before as *mut u8;
    unsafe {
        ptr::write_volatile(addr, 42);
        assert_eq!(ptr::read_volatile(addr), 42);
    }
    println!("EXEC_HEAP PASS");
    0
}
