#![no_std]
#![no_main]

//! 【一次性前置探测】验证 U 态能否读取 rdtime / rdcycle / rdinstret，
//! 以及 TCG 下三者的增量语义（是否等于宿主 TSC、是否需要 -icount）。
//!
//! 若 U 态访问被 RustSBI 的 mcounteren 拦截，本进程会被内核以 -3 杀死，
//! 评测器据此判定"U 态不可用"，A2/B3 需回退到 S 态 eval 读取。

#[macro_use]
extern crate user_lib;

use user_lib::exit;

#[inline(never)]
fn rd_time() -> u64 {
    let v: u64;
    unsafe { core::arch::asm!("rdtime {0}", out(reg) v, options(nomem, nostack)) };
    v
}

#[inline(never)]
fn rd_cycle() -> u64 {
    let v: u64;
    unsafe { core::arch::asm!("rdcycle {0}", out(reg) v, options(nomem, nostack)) };
    v
}

#[inline(never)]
fn rd_instret() -> u64 {
    let v: u64;
    unsafe { core::arch::asm!("rdinstret {0}", out(reg) v, options(nomem, nostack)) };
    v
}

#[inline(never)]
fn spin(n: u64) -> u64 {
    let mut acc = 0u64;
    let mut i = 0u64;
    while i < n {
        acc = acc.wrapping_add(i ^ 0x5a5a);
        i += 1;
    }
    acc
}

#[no_mangle]
fn main() -> i32 {
    println!("PROBE stage=u_read");
    let t0 = rd_time();
    let c0 = rd_cycle();
    let i0 = rd_instret();
    println!("PROBE first time={} cycle={} instret={}", t0, c0, i0);

    // 固定指令数自旋，观察三个计数器的增量。
    let n = 2_000_000u64;
    let t1 = rd_time();
    let c1 = rd_cycle();
    let i1 = rd_instret();
    let acc = spin(n);
    let t2 = rd_time();
    let c2 = rd_cycle();
    let i2 = rd_instret();
    println!(
        "PROBE spin n={} acc={} dtime={} dcycle={} dinstret={}",
        n,
        acc,
        t2 - t1,
        c2 - c1,
        i2 - i1
    );

    // 打印 10MHz 换算：10 ticks = 1 us。
    println!(
        "PROBE ratio dtime_per_instret_x1000={} dcycle_per_instret_x1000={}",
        (t2 - t1) * 1000 / (i2 - i1).max(1),
        (c2 - c1) * 1000 / (i2 - i1).max(1)
    );
    println!("PROBE PASS");
    exit(0);
}
