#![no_std]
#![no_main]

//! 精确消耗 300000 微秒 **CPU 时间**后退出（供 FEED 投喂的负载程序使用）。
//!
//! 严禁使用墙钟判断工作量：以 411 SELF 读出的 total_run_us 为准。

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

#[no_mangle]
pub fn main() -> i32 {
    eval_abi::burn_cpu_us(300000);
    0
}
