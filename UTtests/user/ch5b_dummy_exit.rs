#![no_std]
#![no_main]

//! 空程序直接 `exit(0)`（供 spawn/exec 创建延迟与 FEED 负载测试使用）。

#[macro_use]
extern crate user_lib;

#[no_mangle]
pub fn main() -> i32 {
    0
}
