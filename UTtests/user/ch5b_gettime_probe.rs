//! 校准 `get_time` 的 tick 到微秒换算：用内核自报时间忙等 2 秒，
//! 由宿主脚本对比真实耗时。换算偏快（按 12.5 MHz 算）会让宿主只等到 1.6 秒。
#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use user_lib::{sys_get_time, syscall, TimeVal, SYSCALL_GETTIMEOFDAY};

/// 内核应报告的等待时长：2 秒
const TARGET_US: usize = 2_000_000;
/// 单次等待的兜底上限：超过 4 秒说明换算至少错了一倍，直接判失败
const LIMIT_US: usize = 4_000_000;

fn now() -> Option<TimeVal> {
    let mut tv = TimeVal::new();
    match sys_get_time(&mut tv, 0) {
        0 => Some(tv),
        _ => None,
    }
}

fn to_us(tv: &TimeVal) -> usize {
    tv.sec * 1_000_000 + tv.usec
}

#[no_mangle]
pub fn main() -> i32 {
    // 空指针必须返回 -1，而不是让内核 panic。
    let null_ret = syscall(SYSCALL_GETTIMEOFDAY, [0, 0, 0]);
    println!("GETTIME_NULL ret={}", null_ret);
    if null_ret != -1 {
        println!("GETTIME FAIL null_ret={}", null_ret);
        return 1;
    }

    let Some(start) = now() else {
        println!("GETTIME FAIL first_read");
        return 1;
    };
    if start.usec >= 1_000_000 {
        println!("GETTIME FAIL usec={}", start.usec);
        return 1;
    }
    let start_us = to_us(&start);
    // 宿主据此开始计时。
    println!("GETTIME_BEGIN t0={}", start_us);

    let mut prev = start_us;
    let delta = loop {
        let Some(tv) = now() else {
            println!("GETTIME FAIL read_during_wait");
            return 1;
        };
        if tv.usec >= 1_000_000 {
            println!("GETTIME FAIL usec={}", tv.usec);
            return 1;
        }
        let cur = to_us(&tv);
        if cur < prev {
            // 时间倒退说明换算或读表有问题，继续等下去只会更难定位。
            println!("GETTIME FAIL backwards prev={} cur={}", prev, cur);
            return 1;
        }
        prev = cur;
        let delta = cur - start_us;
        if delta >= TARGET_US {
            break delta;
        }
        if delta > LIMIT_US {
            println!("GETTIME FAIL overshoot delta={}", delta);
            return 1;
        }
    };
    // 宿主据此结束计时；delta 由内核自报，宿主耗时才是判据。
    println!("GETTIME_END delta={}", delta);
    println!("GETTIME PASS");
    0
}
