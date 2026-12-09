#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use core::mem::size_of;
use core::slice::{from_raw_parts, from_raw_parts_mut};
use core::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use eval_abi::{
    burn_cpu_us, case_selector, feed, feed_stop, get_time_us, mem_read, pid, raw_syscall,
    rd_time, sched_metrics, sched_read, self_sched, thread_stat, tid, StoreDelta, StoreSamples,
};
use user_lib::{
    close, exit, fork, mmap, munmap, pipe, read, semaphore_create, semaphore_down, semaphore_up,
    thread_create, waitpid, waittid, write, yield_,
};

const P: usize = 4096;
const PAGES: usize = 1024;
const LEN: usize = PAGES * P;
const BASE: usize = 0x4000_0000;
const SEED: u64 = 0x3497_812a_913f_df40;
static mut SAMPLES: StoreSamples = StoreSamples::new();

fn sentinel(page: usize) -> (u64, u64) {
    let first = SEED ^ (page as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (first, first.rotate_left(19) ^ 0x8931_ef9d_3c12_179a)
}

fn fill_private() {
    for page in 0..PAGES {
        let address = BASE + page * P;
        let (first, last) = sentinel(page);
        unsafe {
            (address as *mut u64).write_volatile(first);
            ((address + P - 8) as *mut u64).write_volatile(last);
        }
    }
}

fn intact() -> bool {
    (0..PAGES).all(|page| {
        let address = BASE + page * P;
        let (first, last) = sentinel(page);
        unsafe {
            (address as *const u64).read_volatile() == first
                && ((address + P - 8) as *const u64).read_volatile() == last
        }
    })
}

struct Fd(usize);

impl Drop for Fd {
    fn drop(&mut self) {
        close(self.0);
    }
}

fn endpoints() -> Result<[Fd; 2], &'static str> {
    let mut fds = [0; 2];
    if pipe(&mut fds) != 0 {
        return Err("pipe_failed");
    }
    Ok([Fd(fds[0]), Fd(fds[1])])
}

#[repr(C)]
#[derive(Default)]
struct PrivateReport {
    delta: StoreDelta,
    valid: u64,
    value_ok: u64,
}

const _: [(); 56] = [(); size_of::<PrivateReport>()];

fn private_writer(command: Fd, reply: Fd) -> ! {
    let mut control = [0];
    if !intact() {
        exit(1);
    }
    if write(reply.0, &[1]) != 1 || read(command.0, &mut control) != 1 || control[0] != 2 {
        exit(2);
    }
    let page = SEED as usize % PAGES;
    let address = BASE + page * P;
    let value = sentinel(page).0 as u8 ^ 0x5a;
    let delta = unsafe { (&mut *core::ptr::addr_of_mut!(SAMPLES)).store(address, value) };
    let report = PrivateReport {
        delta: delta.unwrap_or_default(),
        valid: delta.is_some() as u64,
        value_ok: (unsafe { (address as *const u8).read_volatile() } == value) as u64,
    };
    let bytes = unsafe { from_raw_parts(&report as *const PrivateReport as *const u8, size_of::<PrivateReport>()) };
    exit(if write(reply.0, bytes) == bytes.len() as isize { 17 } else { 3 });
}

fn measure_fork(
    [command_in, command_out]: [Fd; 2],
    [reply_in, reply_out]: [Fd; 2],
) -> Result<(u64, PrivateReport), &'static str> {
    let before = mem_read();
    let child = fork();
    if child < 0 {
        return Err("fork_failed");
    }
    if child == 0 {
        drop(command_out);
        drop(reply_in);
        private_writer(command_in, reply_out);
    }
    drop(command_in);
    drop(reply_out);
    let mut token = [0];
    let ready = read(reply_in.0, &mut token) == 1 && token[0] == 1;
    let after = mem_read();
    let mut report = PrivateReport::default();
    let bytes = unsafe {
        from_raw_parts_mut(&mut report as *mut PrivateReport as *mut u8, size_of::<PrivateReport>())
    };
    let reported = ready
        && write(command_out.0, &[2]) == 1
        && read(reply_in.0, bytes) == bytes.len() as isize;
    drop(command_out);
    drop(reply_in);
    let mut status = 0;
    if waitpid(child as usize, &mut status) != child || status != 17 || !reported {
        return Err("child_protocol");
    }
    let allocated = after.total_alloc_frames.checked_sub(before.total_alloc_frames).ok_or("mem_stat_failed")?;
    Ok((allocated, report))
}

fn r1() -> Result<(), &'static str> {
    let started = rd_time();
    if mmap(BASE, LEN, 3) != 0 {
        return Err("warmup_mmap_failed");
    }
    fill_private();
    if munmap(BASE, LEN) != 0 {
        return Err("warmup_munmap_failed");
    }
    let command = endpoints()?;
    let reply = endpoints()?;
    let a0 = mem_read();
    if a0.available_frames < 2048 || a0.cow_mode != 1 {
        return Err("mem_stat_or_cow_mode");
    }
    if mmap(BASE, LEN, 3) != 0 {
        return Err("mmap_failed");
    }
    fill_private();
    let measurements = measure_fork(command, reply);
    let parent_ok = intact();
    if munmap(BASE, LEN) != 0 {
        return Err("munmap_failed");
    }
    let a1 = mem_read();
    let (fork_alloc, report) = measurements?;
    println!(
        "[METRIC] case=lab2_reg.r1 fork_alloc_delta={} private_cow_fault_delta={} private_copy_delta={} private_reuse_delta={} private_alloc_delta={} private_write_elapsed_us={} a0={} a1={} elapsed_us={}",
        fork_alloc, report.delta.cow, report.delta.copy, report.delta.reuse, report.delta.alloc,
        report.delta.elapsed_us, a0.available_frames, a1.available_frames, (rd_time() - started) / 10
    );
    if fork_alloc > 64 {
        return Err("fork_allocated_eagerly");
    }
    if report.valid != 1 {
        return Err("mem_stat_failed");
    }
    if !report.delta.is_cow_copy() || report.value_ok != 1 {
        return Err("private_write_cow");
    }
    if !parent_ok {
        return Err("private_parent_changed");
    }
    if a0.available_frames.abs_diff(a1.available_frames) > 3 {
        return Err("frame_watermark");
    }
    Ok(())
}

const TRACE_CTL: usize = 6;
const TRACE_READ: usize = 7;
static STOP_COMPANION: AtomicBool = AtomicBool::new(false);
static SLEEP_MS: AtomicU64 = AtomicU64::new(0);
static SLEEP_BLOCKS: AtomicU64 = AtomicU64::new(0);
static SLEEP_WAKES: AtomicU64 = AtomicU64::new(0);

fn trace_begin(phase: usize) -> bool {
    sched_metrics(TRACE_CTL, 2, 0) == 0 && sched_metrics(TRACE_CTL, 1, phase) == 0
}

fn trace_end() -> bool {
    sched_metrics(TRACE_CTL, 0, 0) == 0 && sched_metrics(TRACE_READ, 0, 0) > 0
}

fn sleep_ms(ms: usize) -> bool {
    raw_syscall(101, [ms, 0, 0]) == 0
}

fn align_epoch(period_us: u64) -> bool {
    let started = get_time_us();
    loop {
        let last_boost = sched_metrics(TRACE_CTL, 4, 0);
        if last_boost < 0 {
            return false;
        }
        let now = get_time_us();
        if last_boost > 0 && now.saturating_sub(last_boost as u64) < period_us / 10 {
            return true;
        }
        if now.saturating_sub(started) > 2 * period_us || !sleep_ms(1) {
            return false;
        }
    }
}

fn finished(done: usize, status: i32) -> ! {
    semaphore_up(done);
    exit(status);
}

fn segmented_burn(done: usize, segment_us: u64) -> ! {
    let started = self_sched().total_run_us;
    while self_sched().total_run_us.saturating_sub(started) < 73_000 {
        burn_cpu_us(segment_us);
        yield_();
    }
    finished(done, 0)
}

fn demote_a(done: usize) -> ! {
    segmented_burn(done, 2_600)
}

fn demote_b(done: usize) -> ! {
    segmented_burn(done, 3_800)
}

fn preempt_a(done: usize) -> ! {
    let started = self_sched().total_run_us;
    let mut fed = false;
    loop {
        let state = self_sched();
        if !fed && state.level == 1 {
            if feed("ch5b_w_burn6\0", 0, 0, 1) != 0 {
                finished(done, 1);
            }
            fed = true;
        }
        if state.total_run_us.saturating_sub(started) >= 36_000 {
            finished(done, if fed { 0 } else { 2 });
        }
        for _ in 0..100 {
            core::hint::spin_loop();
        }
    }
}

fn preempt_b(done: usize) -> ! {
    burn_cpu_us(37_000);
    finished(done, 0)
}

fn sleep_at_q2() -> Option<(u64, u64)> {
    let started = self_sched().total_run_us;
    loop {
        let current = self_sched();
        if current.level == 2 {
            break;
        }
        if current.total_run_us.saturating_sub(started) >= 65_000 {
            return None;
        }
        for _ in 0..100 {
            core::hint::spin_loop();
        }
    }
    let process = pid();
    let thread = tid();
    let before = thread_stat(process, thread)?;
    if !sleep_ms(SLEEP_MS.load(Ordering::Relaxed) as usize) {
        return None;
    }
    let after = thread_stat(process, thread)?;
    Some((
        after.block_cnt.checked_sub(before.block_cnt)?,
        after.wakeup_cnt.checked_sub(before.wakeup_cnt)?,
    ))
}

fn boost_sleeper(done: usize) -> ! {
    let counters = sleep_at_q2();
    STOP_COMPANION.store(true, Ordering::Release);
    if let Some((blocks, wakes)) = counters {
        SLEEP_BLOCKS.store(blocks, Ordering::Relaxed);
        SLEEP_WAKES.store(wakes, Ordering::Relaxed);
        finished(done, if blocks == 1 && wakes == 1 { 0 } else { 1 });
    }
    finished(done, 2);
}

fn boost_companion(done: usize) -> ! {
    while !STOP_COMPANION.load(Ordering::Acquire) {
        for _ in 0..100 {
            core::hint::spin_loop();
        }
    }
    finished(done, 0);
}

type Worker = fn(usize) -> !;

fn workers(a: Worker, b: Worker) -> (isize, isize, bool) {
    let done = semaphore_create(0);
    if done < 0 {
        return (-1, -1, false);
    }
    let done = done as usize;
    let a_tid = thread_create(a as usize, done);
    if a_tid <= 0 {
        return (a_tid, -1, false);
    }
    let b_tid = thread_create(b as usize, done);
    let a_signalled = semaphore_down(done) == 0;
    let b_signalled = b_tid > 0 && semaphore_down(done) == 0;
    let a_status = waittid(a_tid as usize);
    let b_status = if b_tid > 0 { waittid(b_tid as usize) } else { -1 };
    (
        a_tid,
        b_tid,
        a_tid != b_tid && a_signalled && b_signalled && a_status == 0 && b_status == 0,
    )
}

fn reap_feed() -> isize {
    let child = sched_metrics(TRACE_CTL, 5, 0);
    let mut status = 0;
    let ok = child > 0 && waitpid(child as usize, &mut status) == child && status == 0;
    feed_stop();
    if ok { child } else { -1 }
}

fn r2_phase(phase: usize, name: &str, period_us: u64, a: Worker, b: Worker) -> bool {
    if !align_epoch(period_us) || !trace_begin(phase) {
        return false;
    }
    let (a_tid, b_tid, workers_ok) = workers(a, b);
    let c_pid = if phase == 2 { reap_feed() } else { 0 };
    let trace_ok = trace_end();
    println!(
        "[METRIC] case=lab2_reg.r2 phase={} pid={} a_tid={} b_tid={} c_pid={} workers_ok={} trace_ok={} boost_us={} sleep_ms={} block_delta={} wake_delta={}",
        name, pid(), a_tid, b_tid, c_pid, workers_ok as u8, trace_ok as u8, period_us,
        SLEEP_MS.load(Ordering::Relaxed), SLEEP_BLOCKS.load(Ordering::Relaxed),
        SLEEP_WAKES.load(Ordering::Relaxed)
    );
    workers_ok && trace_ok && c_pid >= 0
}

fn sleep_phase(phase: usize, name: &str, period_us: u64, duration_ms: u64) -> bool {
    SLEEP_MS.store(duration_ms, Ordering::Relaxed);
    SLEEP_BLOCKS.store(0, Ordering::Relaxed);
    SLEEP_WAKES.store(0, Ordering::Relaxed);
    STOP_COMPANION.store(false, Ordering::Relaxed);
    r2_phase(phase, name, period_us, boost_sleeper, boost_companion)
}

fn r2() -> Result<(), &'static str> {
    let period_us = sched_read().boost_us;
    if period_us == 0 {
        return Err("boost_config_missing");
    }
    let demote_ok = r2_phase(1, "demote", period_us, demote_a, demote_b);
    let preempt_ok = r2_phase(2, "preempt", period_us, preempt_a, preempt_b);
    let boost_ok = sleep_phase(3, "boost", period_us, (2 * period_us).div_ceil(1000));
    let same_epoch_ok = sleep_phase(4, "same_epoch", period_us, 1);
    if demote_ok && preempt_ok && boost_ok && same_epoch_ok {
        // The host derives the single R2 terminal verdict from the kernel's trace.
        println!("[METRIC] case=lab2_reg.r2 workload_ok=1");
        Ok(())
    } else {
        println!("[METRIC] case=lab2_reg.r2 workload_ok=0");
        Err("r2_workload_failed")
    }
}

#[no_mangle]
fn main() -> i32 {
    let selection = case_selector();
    let mut passed = true;
    if selection == b'0' || selection == b'1' {
        match r1() {
            Ok(()) => println!("[PASS] LAB2_REG.R1"),
            Err(reason) => {
                println!("[FAIL] LAB2_REG.R1 reason={}", reason);
                passed = false;
            }
        }
    }
    if selection == b'0' || selection == b'2' {
        // R2's final result is assembled after the parser validates the trace.
        passed &= r2().is_ok();
    }
    if selection == b'0' {
        if passed {
            println!("[METRIC] case=lab2_reg workload_ok=1");
        } else {
            println!("[FAIL] LAB2_REG reason=subtest_failed");
        }
    } else if selection != b'1' && selection != b'2' {
        println!("[FAIL] LAB2_REG reason=invalid_selection");
        return 1;
    }
    (!passed) as i32
}
