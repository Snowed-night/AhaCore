#![no_std]
#![no_main]

//! Lab 1 综合性能与消融套件（模块 A + 模块 B，5 分：`P0`～`P4`）。
//!
//! 所有 `[METRIC]` 行均携带 `algo` 与 `cow_mode`（由 `411`/`412` 读出），
//! `rep` 由 `bench_lab1.py` 在归类时注入（本进程无法感知冷启动轮次）。

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::{
    fail_exit, get_time_us, mem_read, mem_reset, metric_begin, metric_end, metric_f64, metric_kv,
    pass, rd_cycle, rd_instret, sched_read, sched_reset, self_sched, waitpid_stat, FetchBenchResult,
    TaskSchedStat,
};
use user_lib::{exec, fork, getpid, mmap, munmap, sbrk, spawn, waitpid, yield_};

const PAGE: usize = 4096;
const BASE: usize = 0x4000_0000;
const TRACE_CAP: usize = 2048;

static mut TRACE_BUF: [eval_abi::SchedTraceEntry; TRACE_CAP] = [eval_abi::SchedTraceEntry {
    pid: 0,
    level: 0,
    start_us: 0,
    end_us: 0,
    out_kind: 0,
    cum_run_us: 0,
}; TRACE_CAP];

fn trace_buffer() -> &'static mut [eval_abi::SchedTraceEntry] {
    unsafe { &mut *core::ptr::addr_of_mut!(TRACE_BUF) }
}

/// 排序后按 `k = max(0, ceil(q*n) - 1)` 取分位数。
fn quantile(sorted: &[u64], q_num: u64, q_den: u64) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    let n = sorted.len() as u64;
    let k = ((q_num * n + q_den - 1) / q_den).saturating_sub(1) as usize;
    sorted[k.min(sorted.len() - 1)]
}

fn sort(values: &mut [u64]) {
    let len = values.len();
    let mut index = 1;
    while index < len {
        let mut inner = index;
        while inner > 0 && values[inner - 1] > values[inner] {
            values.swap(inner - 1, inner);
            inner -= 1;
        }
        index += 1;
    }
}

fn metric_header(case: &str, algo: u64, cow_mode: u64) {
    metric_begin(case);
    metric_kv("algo", algo);
    metric_kv("cow_mode", cow_mode);
}

fn dirty(base: usize, pages: usize) {
    for index in 0..pages {
        unsafe { ((base + index * PAGE) as *mut u8).write_volatile(index as u8) };
    }
}

// ---------------------------------------------------------------------------
// A1：进程创建三方横向对比
// ---------------------------------------------------------------------------
fn a1(algo: u64, cow_mode: u64) {
    const SIZES: [usize; 4] = [16, 64, 256, 1024];
    const ITERS: usize = 30;

    for pages in SIZES {
        if mmap(BASE, pages * PAGE, 3) != 0 {
            fail_exit("LAB1_PERF", "a1_mmap_failed");
        }
        dirty(BASE, pages);

        // 路径 1：fork + exec
        let mut samples = [0u64; ITERS];
        let mut alloc_sum = 0u64;
        let mut peak_sum = 0u64;
        for slot in samples.iter_mut() {
            mem_reset();
            let before = mem_read();
            let start = get_time_us();
            let pid = fork();
            if pid < 0 {
                fail_exit("LAB1_PERF", "a1_fork_failed");
            }
            if pid == 0 {
                exec("ch5b_dummy_exit\0", &[]);
                user_lib::exit(99);
            }
            let mut code: i32 = 0;
            if eval_abi::wait_blocking(pid as isize, &mut code) != pid || code != 0 {
                fail_exit("LAB1_PERF", "a1_child_not_clean");
            }
            *slot = get_time_us() - start;
            let after = mem_read();
            alloc_sum += after.total_alloc_frames - before.total_alloc_frames;
            peak_sum += before.available_frames.saturating_sub(after.min_available_frames);
        }
        sort(&mut samples);
        let mut total = 0u64;
        for value in samples.iter() {
            total += *value;
        }
        let path = if cow_mode == 1 {
            "cow_fork_exec"
        } else {
            "eager_fork_exec"
        };
        metric_header("perf.a1", algo, cow_mode);
        print!(" path={} n={}", path, pages);
        metric_kv("avg_us", total / ITERS as u64);
        metric_kv("p99_us", quantile(&samples, 99, 100));
        metric_kv("alloc_frames", alloc_sum / ITERS as u64);
        metric_kv("peak_new_frames", peak_sum / ITERS as u64);
        metric_kv("rep", 0);
        metric_end();

        // 路径 2：spawn
        let mut samples = [0u64; ITERS];
        let mut alloc_sum = 0u64;
        let mut peak_sum = 0u64;
        for slot in samples.iter_mut() {
            mem_reset();
            let before = mem_read();
            let start = get_time_us();
            let pid = spawn("ch5b_dummy_exit\0");
            if pid <= 0 {
                fail_exit("LAB1_PERF", "a1_spawn_failed");
            }
            let mut code: i32 = 0;
            if eval_abi::wait_blocking(pid as isize, &mut code) != pid || code != 0 {
                fail_exit("LAB1_PERF", "a1_spawn_child_not_clean");
            }
            *slot = get_time_us() - start;
            let after = mem_read();
            alloc_sum += after.total_alloc_frames - before.total_alloc_frames;
            peak_sum += before.available_frames.saturating_sub(after.min_available_frames);
        }
        sort(&mut samples);
        let mut total = 0u64;
        for value in samples.iter() {
            total += *value;
        }
        metric_header("perf.a1", algo, cow_mode);
        print!(" path=spawn n={}", pages);
        metric_kv("avg_us", total / ITERS as u64);
        metric_kv("p99_us", quantile(&samples, 99, 100));
        metric_kv("alloc_frames", alloc_sum / ITERS as u64);
        metric_kv("peak_new_frames", peak_sum / ITERS as u64);
        metric_kv("rep", 0);
        metric_end();

        if munmap(BASE, pages * PAGE) != 0 {
            fail_exit("LAB1_PERF", "a1_munmap_failed");
        }
    }
}

// ---------------------------------------------------------------------------
// A2：COW 写缺页恢复延迟微基准（Copy vs Reuse）
// ---------------------------------------------------------------------------
fn a2(algo: u64, cow_mode: u64) {
    const PAGES: usize = 256;
    if mmap(BASE, PAGES * PAGE, 3) != 0 {
        fail_exit("LAB1_PERF", "a2_mmap_failed");
    }
    dirty(BASE, PAGES);

    // 基线：已可写页的单次 store 空载开销
    let mut base_instret = 0u64;
    let mut base_cycle = 0u64;
    for index in 0..PAGES {
        let addr = BASE + index * PAGE;
        let i0 = rd_instret();
        let c0 = rd_cycle();
        unsafe { (addr as *mut u8).write_volatile(0xAB) };
        base_instret += rd_instret().saturating_sub(i0);
        base_cycle += rd_cycle().saturating_sub(c0);
    }
    let base_store_instret = base_instret / PAGES as u64;
    let base_store_cycles = base_cycle / PAGES as u64;

    // Copy 路径：子进程首次写每一页
    let child = fork();
    if child < 0 {
        fail_exit("LAB1_PERF", "a2_fork_failed");
    }
    if child == 0 {
        mem_reset();
        let mut total_instret = 0u64;
        let mut total_cycle = 0u64;
        let mut samples = [0u64; PAGES];
        for index in 0..PAGES {
            let addr = BASE + index * PAGE;
            let i0 = rd_instret();
            let c0 = rd_cycle();
            unsafe { (addr as *mut u8).write_volatile(0xCD) };
            let di = rd_instret().saturating_sub(i0);
            let dc = rd_cycle().saturating_sub(c0);
            total_instret += di;
            total_cycle += dc;
            samples[index] = di;
        }
        sort(&mut samples);
        let stat = mem_read();
        let raw_mean = total_instret / PAGES as u64;
        metric_header("perf.a2", algo, cow_mode);
        print!(" path=copy pages={}", PAGES);
        metric_kv("net_mean_instret", raw_mean.saturating_sub(base_store_instret));
        metric_kv("p99_instret", samples[PAGES - 1].saturating_sub(base_store_instret));
        metric_kv(
            "kernel_avg_instret",
            stat.cow_fault_total_instret / stat.cow_fault_cnt.max(1),
        );
        metric_kv("net_mean_cycles", (total_cycle / PAGES as u64).saturating_sub(base_store_cycles));
        metric_kv("copy_cnt", stat.cow_copy_cnt);
        metric_kv("reuse_cnt", stat.cow_reuse_cnt);
        metric_kv("rep", 0);
        metric_end();
        user_lib::exit(0);
    }
    let mut code: i32 = 0;
    if eval_abi::wait_blocking(child as isize, &mut code) != child || code != 0 {
        fail_exit("LAB1_PERF", "a2_copy_child_failed");
    }

    // Reuse 路径：子进程不写立即退出，父进程原地恢复写权限
    let child = fork();
    if child < 0 {
        fail_exit("LAB1_PERF", "a2_fork_failed");
    }
    if child == 0 {
        user_lib::exit(0);
    }
    if eval_abi::wait_blocking(child as isize, &mut code) != child || code != 0 {
        fail_exit("LAB1_PERF", "a2_reuse_child_failed");
    }
    mem_reset();
    let mut total_instret = 0u64;
    let mut total_cycle = 0u64;
    let mut samples = [0u64; PAGES];
    for index in 0..PAGES {
        let addr = BASE + index * PAGE;
        let i0 = rd_instret();
        let c0 = rd_cycle();
        unsafe { (addr as *mut u8).write_volatile(0xEF) };
        let di = rd_instret().saturating_sub(i0);
        let dc = rd_cycle().saturating_sub(c0);
        total_instret += di;
        total_cycle += dc;
        samples[index] = di;
    }
    sort(&mut samples);
    let stat = mem_read();
    let raw_mean = total_instret / PAGES as u64;
    metric_header("perf.a2", algo, cow_mode);
    print!(" path=reuse pages={}", PAGES);
    metric_kv("net_mean_instret", raw_mean.saturating_sub(base_store_instret));
    metric_kv("p99_instret", samples[PAGES - 1].saturating_sub(base_store_instret));
    metric_kv(
        "kernel_avg_instret",
        stat.cow_fault_total_instret / stat.cow_fault_cnt.max(1),
    );
    metric_kv("net_mean_cycles", (total_cycle / PAGES as u64).saturating_sub(base_store_cycles));
    metric_kv("copy_cnt", stat.cow_copy_cnt);
    metric_kv("reuse_cnt", stat.cow_reuse_cnt);
    metric_kv("rep", 0);
    metric_end();

    if munmap(BASE, PAGES * PAGE) != 0 {
        fail_exit("LAB1_PERF", "a2_munmap_failed");
    }
}

// ---------------------------------------------------------------------------
// A3：基线内存映射与系统调用微基准
// ---------------------------------------------------------------------------
fn a3(algo: u64, cow_mode: u64) {
    const ITERS: u64 = 100;
    let start = get_time_us();
    for _ in 0..ITERS {
        if mmap(BASE, 16 * PAGE, 3) != 0 {
            fail_exit("LAB1_PERF", "a3_mmap_failed");
        }
        dirty(BASE, 16);
        if munmap(BASE, 16 * PAGE) != 0 {
            fail_exit("LAB1_PERF", "a3_munmap_failed");
        }
    }
    let mmap16_us = (get_time_us() - start) / ITERS;

    let start = get_time_us();
    for _ in 0..ITERS {
        let pointer = sbrk(65536);
        if pointer < 0 {
            fail_exit("LAB1_PERF", "a3_sbrk_failed");
        }
        dirty(pointer as usize, 16);
        if sbrk(-65536) < 0 {
            fail_exit("LAB1_PERF", "a3_sbrk_shrink_failed");
        }
    }
    let sbrk16_us = (get_time_us() - start) / ITERS;

    let cycle_start = rd_cycle();
    let time_start = get_time_us();
    let mut sink = 0isize;
    for _ in 0..10_000 {
        sink += getpid();
    }
    let cycles = rd_cycle().saturating_sub(cycle_start);
    let elapsed_ns = (get_time_us() - time_start) * 1000;
    let getpid_ns = elapsed_ns / 10_000;
    let getpid_cycles = cycles / 10_000;
    if sink == 0 {
        fail_exit("LAB1_PERF", "a3_getpid_zero");
    }

    let start = get_time_us();
    let pid = fork();
    if pid < 0 {
        fail_exit("LAB1_PERF", "a3_fork_failed");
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
    let mut code: i32 = 0;
    if eval_abi::wait_blocking(pid as isize, &mut code) != pid || code != 0 {
        fail_exit("LAB1_PERF", "a3_child_not_clean");
    }
    let yield_us = (get_time_us() - start) / 2_000;

    metric_header("perf.a3", algo, cow_mode);
    metric_kv("mmap16_us", mmap16_us);
    metric_kv("sbrk16_us", sbrk16_us);
    metric_kv("getpid_ns", getpid_ns);
    metric_kv("getpid_cycles", getpid_cycles);
    metric_kv("yield_us", yield_us);
    metric_kv("rep", 0);
    metric_end();
}

// ---------------------------------------------------------------------------
// B1：长中短混合负载三算法横向对比
// ---------------------------------------------------------------------------
fn b1(algo: u64, cow_mode: u64) {
    eval_abi::park(60_000);
    sched_reset();
    mem_reset();
    eval_abi::trace_ctl(2, 0);
    eval_abi::trace_ctl(3, 1_000);
    eval_abi::trace_ctl(1, 0);

    eval_abi::feed("ch5b_w_burn300\0", 0, 0, 3);
    eval_abi::feed("ch5b_w_burn50\0", 100_000, 0, 3);
    eval_abi::feed("ch5b_w_burn5\0", 100_000, 0, 4);

    eval_abi::park(1_300_000);
    eval_abi::trace_ctl(0, 0);
    let trace_count = eval_abi::trace_read(trace_buffer());

    let mut short_resp = 0u64;
    let mut short_tat = 0u64;
    let mut med_tat = 0u64;
    let mut long_tat = 0u64;
    let mut short_count = 0u64;
    let mut med_count = 0u64;
    let mut long_count = 0u64;
    let mut max_finished = 0u64;
    let mut min_created = u64::MAX;
    let mut completed = 0u64;
    let mut experiment_pids = [0u64; 16];

    loop {
        let mut stat = TaskSchedStat::default();
        let mut code: i32 = 0;
        let reaped = eval_abi::waitpid_stat_blocking(-1, &mut code, &mut stat);
        if reaped == -1 {
            break;
        }
        if reaped == -2 {
            yield_();
            continue;
        }
        if code != 0 {
            fail_exit("LAB1_PERF", "b1_child_not_clean");
        }
        completed += 1;
        experiment_pids[completed as usize - 1] = stat.pid;
        let resp = stat.first_run_us.saturating_sub(stat.created_us);
        let tat = stat.finished_us.saturating_sub(stat.created_us);
        if stat.finished_us > max_finished {
            max_finished = stat.finished_us;
        }
        if stat.created_us < min_created {
            min_created = stat.created_us;
        }
        if stat.total_run_us >= 200_000 {
            long_tat += tat;
            long_count += 1;
        } else if stat.total_run_us >= 30_000 {
            med_tat += tat;
            med_count += 1;
        } else {
            short_resp += resp;
            short_tat += tat;
            short_count += 1;
        }
    }
    if completed != 10 {
        fail_exit("LAB1_PERF", "b1_task_count_mismatch");
    }
    // ctx_switch_cnt 只统计 10 个实验任务自身的调度片段：
    // 全局计数会被 user_shell 的高频 yield 淹没（1.3s 内上万次），
    // 无法反映被测调度算法对实验负载的切换次数差异。
    let mut ctx_switch_cnt = 0u64;
    if trace_count > 0 {
        let entries = &trace_buffer()[..trace_count as usize];
        for entry in entries {
            if entry.end_us <= entry.start_us {
                continue;
            }
            for pid in experiment_pids.iter().take(completed as usize) {
                if *pid == entry.pid {
                    ctx_switch_cnt += 1;
                    break;
                }
            }
        }
    }
    let metrics = sched_read();
    let window_us = max_finished.saturating_sub(min_created);
    // 吞吐量（tasks/s）以毫单位整数表示：completed * 1e6 / window_us * 1000
    let throughput_milli = if window_us == 0 {
        0
    } else {
        completed * 1_000_000 * 1000 / window_us
    };

    metric_header("perf.b1", algo, cow_mode);
    metric_kv("short_resp_us", short_resp / short_count.max(1));
    metric_kv("short_tat_us", short_tat / short_count.max(1));
    metric_kv("med_tat_us", med_tat / med_count.max(1));
    metric_kv("long_tat_us", long_tat / long_count.max(1));
    metric_f64("throughput_tps", throughput_milli);
    metric_kv("ctx_switch_cnt", ctx_switch_cnt);
    metric_kv("ctx_switch_global", metrics.ctx_switch_cnt);
    metric_kv("rep", 0);
    metric_end();
}

// ---------------------------------------------------------------------------
// B2：持续高优冲击与 Boost 消融
// ---------------------------------------------------------------------------
fn b2(algo: u64, cow_mode: u64) {
    eval_abi::park(60_000);
    sched_reset();
    mem_reset();

    let pid = fork();
    if pid < 0 {
        fail_exit("LAB1_PERF", "b2_fork_failed");
    }
    if pid == 0 {
        let base = self_sched().total_run_us;
        let wall_start = get_time_us();
        let mut fed = false;
        let mut starved = 0u64;
        loop {
            let status = self_sched();
            if status.total_run_us.saturating_sub(base) >= 250_000 {
                break;
            }
            if get_time_us().saturating_sub(wall_start) > 1_200_000 {
                starved = 1;
                break;
            }
            if !fed && status.level == 2 && status.total_run_us.saturating_sub(base) >= 35_000 {
                eval_abi::feed("ch5b_w_burn6\0", 0, 10_000, 80);
                fed = true;
            }
            for _ in 0..200 {
                core::hint::spin_loop();
            }
        }
        // 回收自己发起的短任务
        let mut short_resp_sum = 0u64;
        let mut short_count = 0u64;
        loop {
            let mut short = TaskSchedStat::default();
            let mut short_code: i32 = 0;
            let reaped = eval_abi::waitpid_stat_blocking(-1, &mut short_code, &mut short);
            if reaped == -1 {
                break;
            }
            if reaped == -2 {
                yield_();
                continue;
            }
            short_resp_sum += short.first_run_us.saturating_sub(short.created_us);
            short_count += 1;
        }
        let mut self_stat = TaskSchedStat::default();
        let _ = &mut self_stat;
        let mut short_resp = 0u64;
        if short_count > 0 {
            short_resp = short_resp_sum / short_count;
        }
        print!(
            "[TRACE] B2 starved={} short_resp_us={} fed={}\n",
            starved, short_resp, short_count
        );
        // 父进程无法读子进程内存：用退出码回传 short_resp_us（us，钳到 i32）
        user_lib::exit(short_resp.min(i32::MAX as u64) as i32);
    }

    eval_abi::park(1_600_000);

    let mut stat = TaskSchedStat::default();
    let mut code: i32 = 0;
    let mut starved = 0u64;
    if eval_abi::waitpid_stat_blocking(pid, &mut code, &mut stat) != pid {
        fail_exit("LAB1_PERF", "b2_long_missing");
    }
    if stat.total_run_us < 200_000 {
        starved = 1;
    }
    let short_resp_us = if code < 0 { 0 } else { code as u64 };
    let metrics = sched_read();
    metric_header("perf.b2", algo, cow_mode);
    metric_kv("boost_us", metrics.boost_us);
    metric_kv("long_max_wait_us", stat.max_wait_us);
    metric_kv("long_starved", starved);
    metric_kv("short_resp_us", short_resp_us);
    metric_kv("long_boost_cnt", stat.boost_cnt);
    metric_kv("rep", 0);
    metric_end();
}

// ---------------------------------------------------------------------------
// B3：大规模就绪队列选队复杂度
// ---------------------------------------------------------------------------
fn b3(algo: u64, cow_mode: u64) {
    const SIZES: [usize; 5] = [1, 10, 50, 100, 200];
    for n in SIZES {
        let mut result = FetchBenchResult::default();
        if eval_abi::bench_fetch(n, &mut result) != 0 {
            fail_exit("LAB1_PERF", "b3_bench_failed");
        }
        metric_header("perf.b3", algo, cow_mode);
        metric_kv("n", result.n);
        metric_kv("iters", result.iters);
        metric_kv("total_instret", result.total_instret);
        metric_kv("avg_instret", result.avg_instret);
        metric_kv("total_cycles", result.total_cycles);
        metric_kv("avg_cycles", result.avg_cycles);
        metric_kv("rep", 0);
        metric_end();
    }
}

// ---------------------------------------------------------------------------
// B4：时钟检查周期工程权衡
// ---------------------------------------------------------------------------
fn b4(algo: u64, cow_mode: u64) {
    eval_abi::park(60_000);
    sched_reset();
    let window_start = get_time_us();

    let mut pids = [0isize; 4];
    for slot in pids.iter_mut() {
        let pid = fork();
        if pid < 0 {
            fail_exit("LAB1_PERF", "b4_fork_failed");
        }
        if pid == 0 {
            eval_abi::burn_cpu_us(200_000);
            user_lib::exit(0);
        }
        *slot = pid;
    }
    for slot in pids.iter() {
        let mut stat = TaskSchedStat::default();
        let mut code: i32 = 0;
        if eval_abi::waitpid_stat_blocking(*slot, &mut code, &mut stat) != *slot || code != 0 {
            fail_exit("LAB1_PERF", "b4_child_not_clean");
        }
    }

    let metrics = sched_read();
    let window_us = get_time_us().saturating_sub(window_start);
    let window_ticks = window_us * 10;
    // irq_overhead_pct 以毫单位整数表示：ticks / window_ticks * 100 * 1000
    let overhead_milli = if window_ticks == 0 {
        0
    } else {
        metrics.timer_irq_ticks * 100 * 1000 / window_ticks
    };
    let avg_overrun = if metrics.overrun_samples == 0 {
        0
    } else {
        metrics.total_overrun_us / metrics.overrun_samples
    };

    metric_header("perf.b4", algo, cow_mode);
    metric_kv("timer_hz", metrics.timer_hz);
    metric_kv("avg_overrun_us", avg_overrun);
    metric_kv("max_overrun_us", metrics.max_overrun_us);
    metric_f64("irq_overhead_pct", overhead_milli);
    metric_kv("timer_irq_cnt", metrics.timer_irq_cnt);
    metric_kv("rep", 0);
    metric_end();
}

#[no_mangle]
pub fn main() -> i32 {
    eval_abi::init_counters();
    let metrics = sched_read();
    let algo = metrics.sched_algo;
    let cow_mode = mem_read().cow_mode;

    a1(algo, cow_mode);
    a2(algo, cow_mode);
    a3(algo, cow_mode);
    b1(algo, cow_mode);
    b2(algo, cow_mode);
    b3(algo, cow_mode);
    b4(algo, cow_mode);

    pass("LAB1_PERF.P0");
    eval_abi::suite_pass("LAB1_PERF");
    0
}
