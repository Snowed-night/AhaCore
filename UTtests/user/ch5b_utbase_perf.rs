#![no_std]
#![no_main]

//! 基线五大改动功能与微基准套件（10 分：`U1`～`U5` 各 2 分）。
//!
//! 覆盖 `内核改动.md` 的五项基线改动：
//! * `U1`：`exec()` 后用户堆边界重置；
//! * `U2`：匿名 `mmap` / `munmap` 正确性与微基准；
//! * `U3`：`10MHz` 时钟校准与跨页 `sys_get_time` 写回；
//! * `U4`：`sys_getpid()` 与 `yield_()` 基础延迟微基准；
//! * `U5`：`spawn()` / `exec()` 非法路径指针安全。
//!
//! 开头顺带校验 `sys_set_priority` 语义（计入 `USERTEST` 10 分项）。

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::{
    fail_exit, get_time_us, metric_begin, metric_end, metric_kv, pass, rd_cycle, rd_time, suite_pass,
};
use user_lib::{
    exec, fork, getpid, mmap, munmap, sbrk, set_priority, spawn, syscall, waitpid, yield_,
    SYSCALL_EXEC, SYSCALL_SPAWN,
};

const PAGE: usize = 4096;
const MMAP_BASE: usize = 0x4200_0000;
const CLOCK_BASE: usize = 0x4300_0000;
const PTR_BASE: usize = 0x4400_0000;

/// `USERTEST` 附加校验：`sys_set_priority` 参数语义。
fn check_set_priority() {
    for priority in [-1isize, 0, 1] {
        if set_priority(priority) != -1 {
            fail_exit("USERTEST", "set_priority_below_2");
        }
    }
    for priority in [2isize, 16, 100] {
        if set_priority(priority) != priority {
            fail_exit("USERTEST", "set_priority_above_2");
        }
    }
}

fn put(addr: usize, value: u8) {
    unsafe { (addr as *mut u8).write_volatile(value) }
}

fn byte(addr: usize) -> u8 {
    unsafe { (addr as *const u8).read_volatile() }
}

fn word(addr: usize) -> u64 {
    unsafe { (addr as *const u64).read_volatile() }
}

/// `U1`：`exec()` 后用户堆边界重置校验（2 分）。
fn u1_exec_heap_reset() {
    let grown = sbrk(8192);
    if grown < 0 {
        fail_exit("UTBASE_PERF.U1", "sbrk_grow_failed");
    }
    let base = grown as usize;
    for page in 0..2 {
        put(base + page * PAGE, 0x33);
    }

    let pid = fork();
    if pid < 0 {
        fail_exit("UTBASE_PERF.U1", "fork_failed");
    }
    if pid == 0 {
        exec("ch5b_w_heapchk\0", &[]);
        // exec 失败才会返回
        user_lib::exit(90);
    }

    let mut code: i32 = -1;
    let reaped = eval_abi::wait_blocking(pid as isize, &mut code);
    if reaped != pid || code != 0 {
        fail_exit("UTBASE_PERF.U1", "exec_heap_reset_failed");
    }
    for page in 0..2 {
        if byte(base + page * PAGE) != 0x33 {
            fail_exit("UTBASE_PERF.U1", "parent_heap_corrupted");
        }
    }
    sbrk(-8192);
    pass("UTBASE_PERF.U1");
}

/// `U2`：`mmap` / `munmap` 正确性与内存映射微基准（2 分）。
fn u2_mmap() {
    // 1. 非法参数校验
    if mmap(MMAP_BASE + 1, PAGE, 3) != -1 {
        fail_exit("UTBASE_PERF.U2", "unaligned_not_rejected");
    }
    if mmap(MMAP_BASE, PAGE, 0) != -1 {
        fail_exit("UTBASE_PERF.U2", "zero_prot_not_rejected");
    }
    if mmap(MMAP_BASE, PAGE, 8) != -1 {
        fail_exit("UTBASE_PERF.U2", "illegal_prot_not_rejected");
    }
    if munmap(MMAP_BASE, PAGE) != -1 {
        fail_exit("UTBASE_PERF.U2", "unmapped_munmap_not_rejected");
    }

    // 2. 重叠与部分解除校验
    if mmap(MMAP_BASE, 2 * PAGE, 3) != 0 {
        fail_exit("UTBASE_PERF.U2", "mmap_failed");
    }
    if mmap(MMAP_BASE + PAGE, PAGE, 3) != -1 {
        fail_exit("UTBASE_PERF.U2", "overlap_not_rejected");
    }
    put(MMAP_BASE, 0x5A);
    put(MMAP_BASE + PAGE, 0x6B);
    if munmap(MMAP_BASE, PAGE) != 0 {
        fail_exit("UTBASE_PERF.U2", "partial_munmap_failed");
    }

    // 3. 子进程访问已解除页必须异常终止，父进程第 2 页保持可读写
    let pid = fork();
    if pid < 0 {
        fail_exit("UTBASE_PERF.U2", "fork_failed");
    }
    if pid == 0 {
        put(MMAP_BASE, 0x77);
        user_lib::exit(0);
    }
    let mut code: i32 = 0;
    let reaped = eval_abi::wait_blocking(pid as isize, &mut code);
    if reaped != pid || code != -2 {
        fail_exit("UTBASE_PERF.U2", "unmapped_access_not_fatal");
    }
    if byte(MMAP_BASE + PAGE) != 0x6B {
        fail_exit("UTBASE_PERF.U2", "second_page_corrupted");
    }
    put(MMAP_BASE + PAGE, 0x6C);
    if byte(MMAP_BASE + PAGE) != 0x6C {
        fail_exit("UTBASE_PERF.U2", "second_page_not_writable");
    }
    if munmap(MMAP_BASE + PAGE, PAGE) != 0 {
        fail_exit("UTBASE_PERF.U2", "final_munmap_failed");
    }

    // 4. 微基准：mmap+munmap vs sbrk(+16384)/sbrk(-16384)，循环 100 次
    let iterations = 100u64;
    let start_mmap = get_time_us();
    for _ in 0..iterations {
        if mmap(MMAP_BASE, 4 * PAGE, 3) != 0 {
            fail_exit("UTBASE_PERF.U2", "bench_mmap_failed");
        }
        for page in 0..4 {
            put(MMAP_BASE + page * PAGE, 1);
        }
        if munmap(MMAP_BASE, 4 * PAGE) != 0 {
            fail_exit("UTBASE_PERF.U2", "bench_munmap_failed");
        }
    }
    let mmap_us = get_time_us() - start_mmap;

    let start_sbrk = get_time_us();
    for _ in 0..iterations {
        let pointer = sbrk(16384);
        if pointer < 0 {
            fail_exit("UTBASE_PERF.U2", "bench_sbrk_failed");
        }
        for page in 0..4 {
            put(pointer as usize + page * PAGE, 1);
        }
        if sbrk(-16384) < 0 {
            fail_exit("UTBASE_PERF.U2", "bench_sbrk_shrink_failed");
        }
    }
    let sbrk_us = get_time_us() - start_sbrk;

    if mmap_us == 0 || sbrk_us == 0 {
        fail_exit("UTBASE_PERF.U2", "bench_zero");
    }
    metric_begin("base.mem");
    metric_kv("mmap_us", mmap_us);
    metric_kv("sbrk_us", sbrk_us);
    metric_kv("iters", iterations);
    metric_kv("pages", 4);
    metric_end();
    pass("UTBASE_PERF.U2");
}

/// `U3`：`10MHz` 时钟校准与跨页 `sys_get_time` 写回（2 分）。
fn u3_clock() {
    if mmap(CLOCK_BASE, 2 * PAGE, 3) != 0 {
        fail_exit("UTBASE_PERF.U3", "mmap_failed");
    }
    let tv_ptr = CLOCK_BASE + PAGE - 8;
    for offset in 0..16 {
        put(tv_ptr + offset, 0xFF);
    }

    // 连续 3 次裸 syscall 169 写入跨页 TimeVal
    let mut samples = [0u64; 3];
    for sample in samples.iter_mut() {
        let ret = eval_abi::ecall3(eval_abi::SYSCALL_GET_TIME, tv_ptr, 0, 0);
        if ret != 0 {
            fail_exit("UTBASE_PERF.U3", "get_time_failed");
        }
        let sec = word(tv_ptr);
        let usec = word(tv_ptr + 8);
        *sample = sec * 1_000_000 + usec;
    }
    if byte(tv_ptr + 15) == 0xFF {
        fail_exit("UTBASE_PERF.U3", "cross_page_not_written");
    }
    if !(samples[0] <= samples[1] && samples[1] <= samples[2]) {
        fail_exit("UTBASE_PERF.U3", "time_not_monotonic");
    }

    // 硬件 rdtime 与软件 get_time_us 对比
    let c0 = rd_time();
    let u0 = get_time_us();
    // 用 PARK 等待约 50ms：若用自旋忙等，MLFQ 下本任务会被抢占，
    // 墙钟窗口会远超 65ms 上界，掩盖时钟校准本身是否正确。
    eval_abi::park(50_000);
    let c1 = rd_time();
    let u1 = get_time_us();
    let hw_us = (c1 - c0) / 10;
    let sw_us = u1 - u0;
    let diff = if sw_us > hw_us { sw_us - hw_us } else { hw_us - sw_us };
    metric_begin("base.clock");
    metric_kv("sw_us", sw_us);
    metric_kv("hw_us", hw_us);
    metric_kv("err_ppm", diff * 1_000_000 / hw_us.max(1));
    metric_end();

    if diff * 100 > hw_us {
        fail_exit("UTBASE_PERF.U3", "clock_drift_over_1pct");
    }
    if !(45_000..=80_000).contains(&sw_us) {
        fail_exit("UTBASE_PERF.U3", "spin_window_out_of_range");
    }

    if munmap(CLOCK_BASE, 2 * PAGE) != 0 {
        fail_exit("UTBASE_PERF.U3", "munmap_failed");
    }
    pass("UTBASE_PERF.U3");
}

/// `U4`：`sys_getpid()` 与 `yield_()` 基础延迟微基准（2 分）。
fn u4_syscall() {
    let iterations = 10_000u64;
    let cycle_start = rd_cycle();
    let time_start = get_time_us();
    let mut sink = 0isize;
    for _ in 0..iterations {
        sink += getpid();
    }
    let cycles = rd_cycle().saturating_sub(cycle_start);
    let elapsed_us = get_time_us() - time_start;
    if sink == 0 {
        fail_exit("UTBASE_PERF.U4", "getpid_returned_zero");
    }
    let getpid_ns = elapsed_us * 1000 / iterations;
    let getpid_cycles = cycles / iterations;

    let start = get_time_us();
    let pid = fork();
    if pid < 0 {
        fail_exit("UTBASE_PERF.U4", "fork_failed");
    }
    if pid == 0 {
        for _ in 0..1_000 {
            yield_();
        }
        user_lib::exit(0);
    }
    for _ in 0..1_000 {
        yield_();
    }
    let mut code: i32 = -1;
    let reaped = eval_abi::wait_blocking(pid as isize, &mut code);
    if reaped != pid || code != 0 {
        fail_exit("UTBASE_PERF.U4", "child_not_clean");
    }
    let dt_us = get_time_us() - start;
    let yield_us = dt_us / 2_000;

    if getpid_ns == 0 || getpid_ns >= 50_000 {
        fail_exit("UTBASE_PERF.U4", "getpid_ns_out_of_range");
    }
    if yield_us == 0 || yield_us >= 1_000 {
        fail_exit("UTBASE_PERF.U4", "yield_us_out_of_range");
    }

    metric_begin("base.syscall");
    metric_kv("getpid_ns", getpid_ns);
    metric_kv("getpid_cycles", getpid_cycles);
    metric_kv("yield_us", yield_us);
    metric_end();
    pass("UTBASE_PERF.U4");
}

/// `U5`：`spawn()` / `exec()` 非法路径指针安全与正确性（2 分）。
fn u5_pointer_safety() {
    if mmap(PTR_BASE, PAGE, 3) != 0 {
        fail_exit("UTBASE_PERF.U5", "mmap_failed");
    }
    // 整页填充非零且无 '\0'，其后一页未映射
    for offset in 0..PAGE {
        put(PTR_BASE + offset, b'a');
    }
    let cross_page = PTR_BASE + PAGE - 100;
    let same_page = PTR_BASE;
    let mut stack_buffer = [b'a'; 300];

    let bad_pointers: [usize; 5] = [
        0,
        0xffff_ffc0_0000_0000,
        cross_page,
        same_page,
        "ch5b_not_exist\0".as_ptr() as usize,
    ];
    let mut checked = 0;
    for pointer in bad_pointers {
        if syscall(SYSCALL_SPAWN, [pointer, 0, 0]) != -1 {
            fail_exit("UTBASE_PERF.U5", "spawn_accepted_bad_pointer");
        }
        checked += 1;
        if syscall(SYSCALL_EXEC, [pointer, 0, 0]) != -1 {
            fail_exit("UTBASE_PERF.U5", "exec_accepted_bad_pointer");
        }
        checked += 1;
    }
    // 栈上 300 字节无 '\0' 缓冲区
    if syscall(SYSCALL_SPAWN, [stack_buffer.as_ptr() as usize, 0, 0]) != -1 {
        fail_exit("UTBASE_PERF.U5", "spawn_accepted_long_buffer");
    }
    if syscall(SYSCALL_EXEC, [stack_buffer.as_ptr() as usize, 0, 0]) != -1 {
        fail_exit("UTBASE_PERF.U5", "exec_accepted_long_buffer");
    }
    checked += 2;
    if checked != 12 {
        fail_exit("UTBASE_PERF.U5", "case_count_mismatch");
    }

    let pid = spawn("ch5b_dummy_exit\0");
    if pid <= 0 {
        fail_exit("UTBASE_PERF.U5", "spawn_valid_failed");
    }
    let mut code: i32 = -1;
    let reaped = eval_abi::wait_blocking(pid as isize, &mut code);
    if reaped != pid || code != 0 {
        fail_exit("UTBASE_PERF.U5", "spawn_child_not_clean");
    }
    if munmap(PTR_BASE, PAGE) != 0 {
        fail_exit("UTBASE_PERF.U5", "munmap_failed");
    }
    pass("UTBASE_PERF.U5");
}

#[no_mangle]
pub fn main() -> i32 {
    eval_abi::init_counters();
    check_set_priority();
    u1_exec_heap_reset();
    u2_mmap();
    u3_clock();
    u4_syscall();
    u5_pointer_safety();
    suite_pass("UTBASE_PERF");
    0
}
