#![no_std]
#![no_main]

//! `exec()` 之后用户堆边界复位校验程序（`UTBASE_PERF.U1` 的辅助程序）。
//!
//! 若内核 `exec()` 替换 `memory_set` 后未把 `heap_bottom` / `program_brk`
//! 重置为新的 `user_sp`，本程序的 `sbrk(4096)` 会落在错误地址或未映射页上，
//! 直接触发缺页以 `-2` 死亡。

#[macro_use]
extern crate user_lib;

use user_lib::sbrk;

const PAGE: usize = 4096;

#[no_mangle]
pub fn main() -> i32 {
    let pointer = sbrk(PAGE as i32);
    if pointer <= 0 {
        println!("HEAPCHK FAIL sbrk={}", pointer);
        return 1;
    }
    let base = pointer as usize;
    for offset in 0..PAGE {
        unsafe { ((base + offset) as *mut u8).write_volatile(0x7A) };
    }
    for offset in 0..PAGE {
        let byte = unsafe { ((base + offset) as *const u8).read_volatile() };
        if byte != 0x7A {
            println!("HEAPCHK FAIL verify offset={}", offset);
            return 1;
        }
    }
    if sbrk(-(PAGE as i32)) < 0 {
        println!("HEAPCHK FAIL shrink");
        return 1;
    }
    println!("HEAPCHK PASS");
    0
}
