#![no_std]
#![no_main]

//! 第 1 关专项：写时复制（COW）验收套件（20 分）。
//!
//! **执行顺序强制为 `C2A → C2B → C3A → C3B → C4A → C4B → C1A → C1B`**：
//! `C1B` 会在 `COW_MODE=eager`（假 COW / 学生基线）上故意耗尽物理页帧并可能
//! 触发帧分配失败，必须置于最后，以免前序功能测例被连坐中断。

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::{
    fail_exit, get_time_us, mem_read, mem_reset, pass, request_input, trace_line,
};
use user_lib::{fork, mmap, munmap, read, syscall, waitpid, yield_, SYSCALL_WAITPID};

/// 打印带 `kwrite_cow` / `fail_cnt` 键值对的 `[PASS]` 行。
fn pass_with(id: &str, key: &str, value: u64) {
    print!("[PASS] {} {}={}\n", id, key, value);
}

const PAGE: usize = 4096;
const BASE: usize = 0x4000_0000;

fn put8(addr: usize, value: u8) {
    unsafe { (addr as *mut u8).write_volatile(value) }
}

fn get8(addr: usize) -> u8 {
    unsafe { (addr as *const u8).read_volatile() }
}

fn put64(addr: usize, value: u64) {
    unsafe { (addr as *mut u64).write_volatile(value) }
}

fn get64(addr: usize) -> u64 {
    unsafe { (addr as *const u64).read_volatile() }
}

fn pattern(index: usize) -> u64 {
    (index as u64).wrapping_mul(131).wrapping_add(7)
}

fn dirty_pages(base: usize, pages: usize) {
    for index in 0..pages {
        put64(base + index * PAGE, pattern(index));
        put64(base + index * PAGE + 4088, pattern(index));
    }
}

fn verify_pages(base: usize, from: usize, to: usize) -> bool {
    for index in from..to {
        if get64(base + index * PAGE) != pattern(index)
            || get64(base + index * PAGE + 4088) != pattern(index)
        {
            return false;
        }
    }
    true
}

fn wait_code(pid: isize, expected: i32) -> bool {
    let mut code: i32 = 0;
    let reaped = eval_abi::wait_blocking(pid as isize, &mut code);
    reaped == pid && code == expected
}

/// 回收子进程并返回其退出码（未回收成功返回 -999）。
fn reap_code(pid: isize) -> i32 {
    let mut code: i32 = 0;
    let reaped = eval_abi::wait_blocking(pid as isize, &mut code);
    if reaped != pid {
        return -999;
    }
    code
}

// ---------------------------------------------------------------------------
// C2A：写时分离与父→子→孙三代隔离（3 分）
// ---------------------------------------------------------------------------
fn c2a() {
    if mmap(BASE, PAGE, 3) != 0 {
        fail_exit("COW_SUITE.C2A", "mmap_failed");
    }
    put8(BASE, 17);
    mem_reset();

    let child = fork();
    if child < 0 {
        fail_exit("COW_SUITE.C2A", "fork_failed");
    }
    if child == 0 {
        if get8(BASE) != 17 {
            user_lib::exit(11);
        }
        put8(BASE, 42);
        let stat = mem_read();
        if stat.cow_fault_cnt < 1 || stat.cow_copy_cnt < 1 {
            user_lib::exit(12);
        }
        let grand = fork();
        if grand < 0 {
            user_lib::exit(13);
        }
        if grand == 0 {
            if get8(BASE) != 42 {
                user_lib::exit(14);
            }
            put8(BASE, 91);
            user_lib::exit(23);
        }
        let mut code: i32 = 0;
        if eval_abi::wait_blocking(grand as isize, &mut code) != grand || code != 23 {
            user_lib::exit(15);
        }
        if get8(BASE) != 42 {
            user_lib::exit(16);
        }
        user_lib::exit(19);
    }

    if !wait_code(child, 19) {
        fail_exit("COW_SUITE.C2A", "generation_isolation_broken");
    }
    if get8(BASE) != 17 {
        fail_exit("COW_SUITE.C2A", "parent_value_polluted");
    }
    put8(BASE, 51);
    if get8(BASE) != 51 {
        fail_exit("COW_SUITE.C2A", "parent_write_failed");
    }
    if munmap(BASE, PAGE) != 0 {
        fail_exit("COW_SUITE.C2A", "munmap_failed");
    }
    pass("COW_SUITE.C2A");
}

// ---------------------------------------------------------------------------
// C2B：跨页内核写回不污染共享页（3 分）
// ---------------------------------------------------------------------------
fn c2b() {
    const TV: usize = BASE;
    const EC: usize = BASE + 2 * PAGE;
    const STAT: usize = BASE + 4 * PAGE;
    const RD: usize = BASE + 6 * PAGE;
    const TOTAL: usize = 7 * PAGE;

    if mmap(BASE, TOTAL, 3) != 0 {
        fail_exit("COW_SUITE.C2B", "mmap_failed");
    }
    for offset in 0..TOTAL {
        put8(BASE + offset, 0xA5);
    }
    let tv_ptr = TV + PAGE - 8;
    let ec_ptr = EC + PAGE - 2;
    let stat_ptr = STAT + PAGE - 16;
    let rd_ptr = RD + 512;

    mem_reset();
    let child = fork();
    if child < 0 {
        fail_exit("COW_SUITE.C2B", "fork_failed");
    }
    if child == 0 {
        // 1) get_time 跨页写回
        if eval_abi::ecall3(eval_abi::SYSCALL_GET_TIME, tv_ptr, 0, 0) != 0 {
            user_lib::exit(21);
        }
        if get8(tv_ptr) == 0xA5 && get8(tv_ptr + 15) == 0xA5 {
            user_lib::exit(22);
        }
        if get8(tv_ptr + 15) == 0xA5 {
            user_lib::exit(23);
        }

        // 2) sys_waitpid 跨页写回退出码
        let first = fork();
        if first < 0 {
            user_lib::exit(24);
        }
        if first == 0 {
            user_lib::exit(0x1234);
        }
        let mut got = syscall(SYSCALL_WAITPID, [first as usize, ec_ptr, 0]);
        while got == -2 {
            yield_();
            got = syscall(SYSCALL_WAITPID, [first as usize, ec_ptr, 0]);
        }
        if got != first {
            user_lib::exit(25);
        }
        let code = unsafe { (ec_ptr as *const i32).read_volatile() };
        if code != 0x1234 {
            user_lib::exit(26);
        }

        // 3) 410 跨页写回 TaskSchedStat
        let second = fork();
        if second < 0 {
            user_lib::exit(27);
        }
        if second == 0 {
            user_lib::exit(0x5678);
        }
        let mut code_out: i32 = 0;
        if eval_abi::waitpid_stat_blocking(
            second,
            &mut code_out as *mut i32,
            stat_ptr as *mut eval_abi::TaskSchedStat,
        ) != second
        {
            user_lib::exit(28);
        }
        let cross = unsafe { (stat_ptr as *const eval_abi::TaskSchedStat).read_volatile() };
        if cross.exit_code != 0x5678 {
            user_lib::exit(29);
        }

        // 4) sys_read 1 字节写回
        request_input("C2B", 'Z');
        let buffer = unsafe { core::slice::from_raw_parts_mut(rd_ptr as *mut u8, 1) };
        if read(0, buffer) != 1 {
            user_lib::exit(30);
        }
        if get8(rd_ptr) != b'Z' {
            user_lib::exit(31);
        }
        user_lib::exit(0);
    }

    let child_code = reap_code(child);
    if child_code != 0 {
        print!("[TRACE] C2B child_exit={}\n", child_code);
        fail_exit("COW_SUITE.C2B", "child_writeback_failed");
    }
    for offset in 0..TOTAL {
        if get8(BASE + offset) != 0xA5 {
            fail_exit("COW_SUITE.C2B", "parent_page_polluted");
        }
    }
    let stat = mem_read();
    if stat.kwrite_cow_cnt < 4 {
        fail_exit("COW_SUITE.C2B", "kwrite_cow_too_low");
    }
    if munmap(BASE, TOTAL) != 0 {
        fail_exit("COW_SUITE.C2B", "munmap_failed");
    }
    pass_with("COW_SUITE.C2B", "kwrite_cow", stat.kwrite_cow_cnt);
}

// ---------------------------------------------------------------------------
// C3A：唯一持有者原地复用——子未写先退出后父写（2 分）
// ---------------------------------------------------------------------------
fn c3a() {
    if mmap(BASE, PAGE, 3) != 0 {
        fail_exit("COW_SUITE.C3A", "mmap_failed");
    }
    put8(BASE, 0x11);
    let child = fork();
    if child < 0 {
        fail_exit("COW_SUITE.C3A", "fork_failed");
    }
    if child == 0 {
        if get8(BASE) != 0x11 {
            user_lib::exit(41);
        }
        user_lib::exit(0);
    }
    if !wait_code(child, 0) {
        fail_exit("COW_SUITE.C3A", "child_exit_failed");
    }

    mem_reset();
    let before = mem_read();
    put8(BASE, 0x22);
    let after = mem_read();

    if after.cow_fault_cnt - before.cow_fault_cnt != 1 {
        fail_exit("COW_SUITE.C3A", "fault_delta_not_one");
    }
    if after.cow_reuse_cnt - before.cow_reuse_cnt != 1 {
        fail_exit("COW_SUITE.C3A", "reuse_delta_not_one");
    }
    if after.cow_copy_cnt != before.cow_copy_cnt {
        fail_exit("COW_SUITE.C3A", "unexpected_copy");
    }
    if after.total_alloc_frames != before.total_alloc_frames {
        fail_exit("COW_SUITE.C3A", "unexpected_alloc");
    }
    if get8(BASE) != 0x22 {
        fail_exit("COW_SUITE.C3A", "value_not_written");
    }
    if munmap(BASE, PAGE) != 0 {
        fail_exit("COW_SUITE.C3A", "munmap_failed");
    }
    pass("COW_SUITE.C3A reuse=1 copy=0 alloc_delta=0");
}

// ---------------------------------------------------------------------------
// C3B：唯一持有者原地复用——子写复制后父写（2 分）
// ---------------------------------------------------------------------------
fn c3b() {
    if mmap(BASE, PAGE, 3) != 0 {
        fail_exit("COW_SUITE.C3B", "mmap_failed");
    }
    put8(BASE, 0x33);
    mem_reset();
    let child = fork();
    if child < 0 {
        fail_exit("COW_SUITE.C3B", "fork_failed");
    }
    if child == 0 {
        put8(BASE, 0x44);
        eval_abi::park(100_000);
        user_lib::exit(0);
    }

    eval_abi::park(30_000);
    let before = mem_read();
    // 子进程写入必须触发过共享复制；父进程自身的栈/控制台写也会产生少量
    // 额外 copy，因此这里只做下界断言，严格性由后续 delta 断言保证。
    if before.cow_copy_cnt < 1 {
        fail_exit("COW_SUITE.C3B", "child_copy_missing");
    }
    put8(BASE, 0x55);
    let after = mem_read();

    if after.cow_fault_cnt - before.cow_fault_cnt != 1 {
        fail_exit("COW_SUITE.C3B", "fault_delta_not_one");
    }
    if after.cow_reuse_cnt - before.cow_reuse_cnt != 1 {
        fail_exit("COW_SUITE.C3B", "reuse_delta_not_one");
    }
    if after.cow_copy_cnt != before.cow_copy_cnt {
        fail_exit("COW_SUITE.C3B", "unexpected_copy");
    }
    if after.total_alloc_frames != before.total_alloc_frames {
        fail_exit("COW_SUITE.C3B", "unexpected_alloc");
    }
    if get8(BASE) != 0x55 {
        fail_exit("COW_SUITE.C3B", "value_not_written");
    }
    if !wait_code(child, 0) {
        fail_exit("COW_SUITE.C3B", "child_exit_failed");
    }
    if munmap(BASE, PAGE) != 0 {
        fail_exit("COW_SUITE.C3B", "munmap_failed");
    }
    pass("COW_SUITE.C3B");
}

// ---------------------------------------------------------------------------
// C4A：只读映射页与代码段写保护（2 分）
// ---------------------------------------------------------------------------
fn c4a() {
    mem_reset();
    if mmap(BASE, PAGE, 1) != 0 {
        fail_exit("COW_SUITE.C4A", "mmap_failed");
    }

    // 场景 1：只读匿名页写入
    let first = fork();
    if first < 0 {
        fail_exit("COW_SUITE.C4A", "fork_failed");
    }
    if first == 0 {
        put8(BASE, 0x66);
        user_lib::exit(0);
    }
    if !wait_code(first, -2) {
        fail_exit("COW_SUITE.C4A", "readonly_anon_writable");
    }

    // 场景 2：只读 .text 代码段写入
    let second = fork();
    if second < 0 {
        fail_exit("COW_SUITE.C4A", "fork_failed");
    }
    if second == 0 {
        let entry = main as usize;
        put8(entry, 0x90);
        user_lib::exit(0);
    }
    if !wait_code(second, -2) {
        fail_exit("COW_SUITE.C4A", "text_writable");
    }

    // 场景 3：只读页经 fork 继承后仍不可写（fork_cow 不得误加 COW 位）
    let third = fork();
    if third < 0 {
        fail_exit("COW_SUITE.C4A", "fork_failed");
    }
    if third == 0 {
        put8(BASE, 0x67);
        user_lib::exit(0);
    }
    if !wait_code(third, -2) {
        fail_exit("COW_SUITE.C4A", "readonly_after_fork_writable");
    }

    let stat = mem_read();
    if stat.cow_fault_fail_cnt < 2 {
        fail_exit("COW_SUITE.C4A", "fail_cnt_too_low");
    }
    if munmap(BASE, PAGE) != 0 {
        fail_exit("COW_SUITE.C4A", "munmap_failed");
    }
    pass_with("COW_SUITE.C4A", "fail_cnt", stat.cow_fault_fail_cnt);
}

// ---------------------------------------------------------------------------
// C4B：局部与全量 munmap 后引用释放与物理帧归还（2 分）
// ---------------------------------------------------------------------------
fn c4b() {
    const PAGES: usize = 64;
    let a0 = mem_read().available_frames;
    if mmap(BASE, PAGES * PAGE, 3) != 0 {
        fail_exit("COW_SUITE.C4B", "mmap_failed");
    }
    dirty_pages(BASE, PAGES);
    let after_dirty = mem_read().available_frames;
    if a0 < after_dirty + PAGES as u64 {
        fail_exit("COW_SUITE.C4B", "frames_not_allocated");
    }

    let child = fork();
    if child < 0 {
        fail_exit("COW_SUITE.C4B", "fork_failed");
    }
    if child == 0 {
        let before = mem_read().available_frames;
        if munmap(BASE, 32 * PAGE) != 0 {
            user_lib::exit(51);
        }
        let after = mem_read().available_frames;
        if after > before + 4 {
            user_lib::exit(52);
        }
        if !verify_pages(BASE, 32, PAGES) {
            user_lib::exit(53);
        }
        user_lib::exit(0);
    }
    if !wait_code(child, 0) {
        fail_exit("COW_SUITE.C4B", "partial_munmap_released_shared_frames");
    }
    if !verify_pages(BASE, 0, PAGES) {
        fail_exit("COW_SUITE.C4B", "parent_data_corrupted");
    }
    if munmap(BASE, PAGES * PAGE) != 0 {
        fail_exit("COW_SUITE.C4B", "full_munmap_failed");
    }
    let a1 = mem_read().available_frames;
    let delta = if a1 > a0 { a1 - a0 } else { a0 - a1 };
    if delta > 3 {
        fail_exit("COW_SUITE.C4B", "frame_leak");
    }
    pass("COW_SUITE.C4B");
}

// ---------------------------------------------------------------------------
// C1A：物理帧共享证明（3 分）
// ---------------------------------------------------------------------------
fn c1a() -> Result<(), &'static str> {
    const PAGES: usize = 1024;
    if mmap(BASE, PAGES * PAGE, 3) != 0 {
        return Err("mmap_failed");
    }
    dirty_pages(BASE, PAGES);
    mem_reset();
    let before = mem_read();

    let child = fork();
    if child < 0 {
        return Err("fork_failed");
    }
    if child == 0 {
        if !verify_pages(BASE, 0, PAGES) {
            user_lib::exit(61);
        }
        user_lib::exit(0);
    }

    let after_fork = mem_read();
    let delta_alloc = after_fork.total_alloc_frames - before.total_alloc_frames;
    if delta_alloc > 64 {
        return Err("fork_copied_too_many_frames");
    }
    if !wait_code(child, 0) {
        return Err("child_verify_failed");
    }
    let stat = mem_read();
    if stat.cow_copy_cnt > 8 {
        return Err("readonly_child_triggered_cow");
    }
    if munmap(BASE, PAGES * PAGE) != 0 {
        return Err("munmap_failed");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// C1B：大内存多子进程只读 fork 不耗尽物理内存（3 分）
// ---------------------------------------------------------------------------
fn c1b() -> Result<(), &'static str> {
    let available = mem_read().available_frames;
    let mut pages = 2048usize;
    if available <= (pages as u64 + 1024) {
        pages = (available / 4) as usize;
    }
    if pages < 64 {
        return Err("insufficient_memory");
    }
    if mmap(BASE, pages * PAGE, 3) != 0 {
        return Err("mmap_failed");
    }
    dirty_pages(BASE, pages);
    let available = mem_read().available_frames;

    let mut children = (available / pages as u64) as usize + 2;
    if children > 16 {
        children = 16;
    }
    if children < 2 {
        children = 2;
    }

    mem_reset();
    let base_available = mem_read().available_frames;
    let deadline = get_time_us() + 500_000;

    let mut pids = [0isize; 16];
    for slot in pids.iter_mut().take(children) {
        let pid = fork();
        if pid < 0 {
            return Err("fork_oom");
        }
        if pid == 0 {
            let mid = pages / 2;
            if get64(BASE) != pattern(0)
                || get64(BASE + mid * PAGE) != pattern(mid)
                || get64(BASE + (pages - 1) * PAGE) != pattern(pages - 1)
            {
                user_lib::exit(71);
            }
            while get_time_us() < deadline {
                yield_();
            }
            user_lib::exit(0);
        }
        *slot = pid;
    }

    for slot in pids.iter().take(children) {
        if !wait_code(*slot, 0) {
            return Err("child_not_clean");
        }
    }
    let stat = mem_read();
    let budget = base_available.saturating_sub((children as u64) * 64);
    if stat.min_available_frames < budget {
        return Err("peak_frames_too_high");
    }
    if munmap(BASE, pages * PAGE) != 0 {
        return Err("munmap_failed");
    }
    trace_line("C1B done");
    Ok(())
}

#[no_mangle]
pub fn main() -> i32 {
    eval_abi::init_counters();
    // C1A/C1B 放在最前面并使用软失败：`COW_MODE=eager` 时必须两条都各自报
    // FAIL，而不是第一条失败就把整个进程带走（否则第二项无法评分）。
    match c1a() {
        Ok(()) => eval_abi::pass("COW_SUITE.C1A"),
        Err(reason) => eval_abi::fail_soft("COW_SUITE.C1A", reason),
    }
    match c1b() {
        Ok(()) => eval_abi::pass("COW_SUITE.C1B"),
        Err(reason) => eval_abi::fail_soft("COW_SUITE.C1B", reason),
    }
    // C2B（内核写回）先于 C2A：写回被破坏时 C2B 必须能独立报 FAIL，
    // 而不是被 C2A 的级联失败掩盖。
    c2b();
    c2a();
    c3a();
    c3b();
    c4a();
    c4b();
    eval_abi::suite_finish("COW_SUITE");
    0
}
