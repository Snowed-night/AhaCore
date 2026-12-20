#![no_std]
#![no_main]

//! 从已完成的用户态 IPC 和可信线程统计取得性能证据。

extern crate alloc;
#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use alloc::{vec, vec::Vec};
use core::sync::atomic::{AtomicUsize, Ordering};
use eval_abi::{
    case_selector, counters_ok, get_time_us, init_counters, ipc_read, ipc_reset,
    ipc_wake_samples, pid, raw_syscall, rd_cycle, rd_instret, thread_stat, WakeSample,
};
use user_lib::{close, exit, fork, munmap, pipe, read, sleep_blocking, thread_create, waitpid,
    waittid, write, yield_};

const Q1: &str = "LAB2_PERF.Q1";
const Q2: &str = "LAB2_PERF.Q2";
const Q3: &str = "LAB2_PERF.Q3";
const Q4: &str = "LAB2_PERF.Q4";
const WORK: usize = 8_388_608;
const ROUNDS: usize = 200;
const JOIN_ROUNDS: usize = 50;

static WORK_PROGRESS: AtomicUsize = AtomicUsize::new(0);
static WORK_US: AtomicUsize = AtomicUsize::new(0);
static REQUEST: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
static REPLY: [AtomicUsize; 2] = [AtomicUsize::new(0), AtomicUsize::new(0)];
static START: AtomicUsize = AtomicUsize::new(0);
static WAITER: AtomicUsize = AtomicUsize::new(0);
static TARGET: AtomicUsize = AtomicUsize::new(0);
static AVAILABLE: AtomicUsize = AtomicUsize::new(0);
static EXIT_GATE: AtomicUsize = AtomicUsize::new(0);
static DONE: AtomicUsize = AtomicUsize::new(0);

fn load(slot: &AtomicUsize) -> usize {
    slot.load(Ordering::Acquire)
}

fn save(slot: &AtomicUsize, value: usize) {
    slot.store(value, Ordering::Release);
}

fn sync_until(mut predicate: impl FnMut() -> bool) {
    while !predicate() {
        yield_();
    }
}

fn wait_until(mut predicate: impl FnMut() -> bool) {
    while !predicate() {
        sleep_blocking(1);
    }
}

fn launch(entry: fn(usize) -> !, arg: usize) -> Result<usize, &'static str> {
    let id = thread_create(entry as usize, arg);
    (id > 0).then_some(id as usize).ok_or("thread_create")
}

fn new_pipe() -> Result<[usize; 2], &'static str> {
    let mut fds = [0; 2];
    (pipe(&mut fds) == 0).then_some(fds).ok_or("pipe_create")
}

fn byte_from(seed: usize, offset: usize) -> u8 {
    let x = offset.wrapping_mul(0x85eb_ca6b) ^ seed;
    (x ^ (x >> 11) ^ (x >> 20)) as u8
}

fn filled(dst: &mut [u8], seed: usize, start: usize) {
    for (index, value) in dst.iter_mut().enumerate() {
        *value = byte_from(seed, start + index);
    }
}

fn matches_data(data: &[u8], seed: usize, start: usize) -> bool {
    data.iter().enumerate().all(|(i, value)| *value == byte_from(seed, start + i))
}

fn wait_reader(fd: usize) -> ! {
    let mut data = [0];
    let ok = read(fd, &mut data) == 1 && data[0] == 0x57;
    exit(if ok { 0 } else { 1 })
}

fn worker(_: usize) -> ! {
    let begin = get_time_us();
    let mut sum = 0u64;
    for offset in (0..WORK).step_by(4096) {
        for i in offset..offset + 4096 {
            sum = sum.wrapping_add(core::hint::black_box(i as u64) * 3 + 7);
        }
        save(&WORK_PROGRESS, offset + 4096);
    }
    save(&WORK_US, (get_time_us() - begin) as usize);
    let n = WORK as u64;
    exit(if sum == 3 * (n * (n - 1) / 2) + 7 * n { 0 } else { 1 })
}

fn bench_a() -> Result<(), &'static str> {
    let [rd, wr] = new_pipe()?;
    let mode = ipc_read().ok_or("ipc_metrics")?.pipe_mode;
    let r = launch(wait_reader, rd)?;
    wait_until(|| thread_stat(pid(), r).is_some_and(|s| {
        if mode == 0 { s.yield_cnt > 0 } else { s.block_cnt > 0 }
    }));
    let start = thread_stat(pid(), r).ok_or("reader_stat")?;
    let begin = get_time_us();
    save(&WORK_PROGRESS, 0);
    let w = launch(worker, 0)?;
    sleep_blocking(150);
    wait_until(|| load(&WORK_PROGRESS) != 0);
    let progress = load(&WORK_PROGRESS);
    let end = thread_stat(pid(), r).ok_or("reader_stat")?;
    let elapsed = get_time_us() - begin;
    let write_ok = write(wr, &[0x57]) == 1;
    close(wr);
    let read_ok = waittid(r) == 0;
    let work_ok = waittid(w) == 0;
    close(rd);
    let worker_time = thread_stat(pid(), w).ok_or("worker_stat")?.total_run_us;
    let idle_dispatch = end.dispatch_cnt - start.dispatch_cnt;
    let idle_yield = end.yield_cnt - start.yield_cnt;
    println!(
        "[METRIC] case=perf.a path={} wait_ms=150 block_cnt={} dispatch_cnt={} idle_dispatch={} idle_yield={} worker_progress={} worker_elapsed_us={} worker_run_us={} window_us={} data_ok={}",
        if mode == 0 { "poll" } else { "block" }, end.block_cnt, end.dispatch_cnt,
        idle_dispatch, idle_yield, progress, load(&WORK_US), worker_time, elapsed,
        (write_ok && read_ok && work_ok) as u8,
    );
    if !(write_ok && read_ok && work_ok) {
        return Err("payload_mismatch");
    }
    if mode == 0 {
        return (idle_dispatch > 0 && idle_yield > 0).then_some(()).ok_or("baseline_not_polling");
    }
    (end.block_cnt > 0 && idle_dispatch == 0 && idle_yield == 0 && end.dispatch_cnt <= 5)
        .then_some(())
        .ok_or("empty_read_spins")
}

fn ping(_: usize) -> ! {
    let mut data = [0];
    for round in 1..=ROUNDS {
        sync_until(|| load(&START) >= round);
        if write(load(&REQUEST[1]), &[round as u8]) != 1
            || read(load(&REPLY[0]), &mut data) != 1
            || data[0] != (!(round as u8))
        {
            exit(1);
        }
    }
    exit(0)
}

fn pong(_: usize) -> ! {
    let mut data = [0];
    for round in 1..=ROUNDS {
        if read(load(&REQUEST[0]), &mut data) != 1 || data[0] != round as u8 {
            exit(1);
        }
        sync_until(|| thread_stat(pid(), load(&WAITER)).is_some_and(|s| s.block_cnt >= round as u64));
        if write(load(&REPLY[1]), &[!data[0]]) != 1 {
            exit(1);
        }
    }
    exit(0)
}

fn exits_when_released(round: usize) -> ! {
    sync_until(|| load(&EXIT_GATE) >= round);
    exit(round as i32)
}

fn waiter(_: usize) -> ! {
    for round in 1..=JOIN_ROUNDS {
        sync_until(|| load(&AVAILABLE) >= round);
        if waittid(load(&TARGET)) != round as isize {
            exit(1);
        }
        save(&DONE, round);
    }
    exit(0)
}

fn report_wakes(path: &str, rounds: usize, tasks: &[usize]) -> Result<(), &'static str> {
    let global = ipc_read().ok_or("ipc_metrics")?;
    let mut buffer = [WakeSample::default(); 32];
    let mut delays = Vec::new();
    let mut total = 0;
    let mut max = 0;
    let mut seen = 0;
    let mut prior = None;
    loop {
        let n = ipc_wake_samples(&mut buffer).ok_or("wake_sample_read")?;
        if n == 0 { break; }
        for sample in &buffer[..n] {
            if prior.is_some_and(|seq| seq >= sample.seq) || sample.ready_us > sample.run_us {
                return Err("wake_sample_order");
            }
            prior = Some(sample.seq);
            let delay = sample.run_us - sample.ready_us;
            total += delay;
            max = max.max(delay);
            seen += 1;
            if sample.pid == pid() as u64 && tasks.iter().any(|task| *task as u64 == sample.tid) {
                delays.push(delay);
            }
        }
    }
    if seen != global.wakeup_delay_samples || total != global.wakeup_delay_total_us
        || max != global.wakeup_delay_max_us || delays.len() != rounds * tasks.len() {
        return Err("wake_sample_mismatch");
    }
    for task in tasks {
        let s = thread_stat(pid(), *task).ok_or("thread_stat")?;
        if s.block_cnt != rounds as u64 || s.wakeup_cnt != rounds as u64 {
            return Err("wake_count_mismatch");
        }
    }
    delays.sort_unstable();
    let n = delays.len();
    println!(
        "[METRIC] case=perf.b path={} rounds={} samples={} total_us={} p50_us={} p95_us={} max_us={} data_ok=1",
        path, rounds, n, delays.iter().sum::<u64>(), delays[n.div_ceil(2) - 1],
        delays[(n * 95).div_ceil(100) - 1], delays[n - 1],
    );
    Ok(())
}

fn bench_b() -> Result<(), &'static str> {
    let req = new_pipe()?;
    let rep = new_pipe()?;
    for i in 0..2 {
        save(&REQUEST[i], req[i]);
        save(&REPLY[i], rep[i]);
    }
    save(&START, 0);
    if !ipc_reset() {
        return Err("ipc_reset");
    }
    let b = launch(pong, 0)?;
    let a = launch(ping, 0)?;
    save(&WAITER, a);
    for round in 1..=ROUNDS {
        wait_until(|| thread_stat(pid(), b).is_some_and(|s| s.block_cnt >= round as u64));
        save(&START, round);
    }
    if waittid(a) != 0 || waittid(b) != 0 {
        return Err("pingpong_mismatch");
    }
    report_wakes("pipe_pingpong", ROUNDS, &[a, b])?;
    for fd in req.iter().chain(rep.iter()).copied() { close(fd); }
    if !ipc_reset() {
        return Err("ipc_reset");
    }
    save(&AVAILABLE, 0);
    save(&EXIT_GATE, 0);
    save(&DONE, 0);
    let w = launch(waiter, 0)?;
    for round in 1..=JOIN_ROUNDS {
        let t = launch(exits_when_released, round)?;
        save(&TARGET, t);
        save(&AVAILABLE, round);
        wait_until(|| thread_stat(pid(), w).is_some_and(|s| s.block_cnt >= round as u64));
        save(&EXIT_GATE, round);
        wait_until(|| load(&DONE) >= round);
    }
    if waittid(w) != 0 {
        return Err("waittid_mismatch");
    }
    report_wakes("waittid", JOIN_ROUNDS, &[w])
}

static CHUNK: AtomicUsize = AtomicUsize::new(0);
const BYTES: usize = 65_536;
const SEED: usize = 0x2a71_c9d3;

fn bulk_writer(fd: usize) -> ! {
    let chunk = load(&CHUNK);
    let mut data = vec![0; chunk];
    for start in (0..BYTES).step_by(chunk) {
        filled(&mut data, SEED, start);
        if write(fd, &data) != chunk as isize {
            close(fd);
            exit(1);
        }
    }
    close(fd);
    exit(0)
}

fn counters() -> (u64, u64) {
    (rd_instret(), rd_cycle())
}

fn rate_milli(bytes: usize, elapsed: u64) -> u64 {
    if elapsed == 0 { 0 } else { bytes as u64 * 1_000_000_000 / (1_048_576 * elapsed) }
}

fn bench_c() -> Result<(), &'static str> {
    let [rd, wr] = new_pipe()?;
    let mut old = [0; 400];
    let mut fresh = [0; 412];
    let mut ring = [0; 512];
    filled(&mut old, 13, 0);
    filled(&mut fresh, 11, 0);
    let wrap = write(wr, &old) == 400 && read(rd, &mut ring[..300]) == 300
        && ring[..300] == old[..300] && write(wr, &fresh) == 412
        && read(rd, &mut ring) == 512 && ring[..100] == old[300..]
        && ring[100..] == fresh;
    close(wr);
    close(rd);
    if !wrap { return Err("wrap_payload_mismatch"); }
    for chunk in [512, 4096] {
        let [rd, wr] = new_pipe()?;
        if write(wr, &old) != 400 || read(rd, &mut ring[..400]) != 400 {
            return Err("wrap_preheat");
        }
        save(&CHUNK, chunk);
        let before = ipc_read().ok_or("ipc_metrics")?;
        let start = get_time_us();
        let (i0, c0) = counters();
        let writer = launch(bulk_writer, wr)?;
        let mut data = vec![0; chunk];
        let mut complete_read = true;
        let mut valid = true;
        let mut checksum = 0u64;
        for offset in (0..BYTES).step_by(chunk) {
            if read(rd, &mut data) != chunk as isize {
                complete_read = false;
                close(rd);
                break;
            }
            valid &= matches_data(&data, SEED, offset);
            checksum = data.iter().fold(checksum, |acc, byte| acc.wrapping_mul(33) ^ *byte as u64);
        }
        let writer_ok = waittid(writer) == 0;
        let (i1, c1) = counters();
        let elapsed = get_time_us() - start;
        let after = ipc_read().ok_or("ipc_metrics")?;
        if complete_read {
            valid &= read(rd, &mut data[..1]) == 0;
            close(rd);
        }
        let rc = after.pipe_read_calls - before.pipe_read_calls;
        let wc = after.pipe_write_calls - before.pipe_write_calls;
        let rx = after.pipe_read_bytes - before.pipe_read_bytes;
        let wx = after.pipe_write_bytes - before.pipe_write_bytes;
        let rate = rate_milli(BYTES, elapsed);
        println!(
            "[METRIC] case=perf.c path=pipe chunk={} bytes={} read_calls={} write_calls={} read_bytes={} write_bytes={} elapsed_us={} mib_s={}.{:03} rdinstret={} rdcycle={} csr_supported={} data_ok={} checksum={}",
            chunk, BYTES, rc, wc, rx, wx, elapsed, rate / 1000, rate % 1000,
            i1.wrapping_sub(i0), c1.wrapping_sub(c0), counters_ok() as u8,
            (complete_read && valid && writer_ok) as u8, checksum,
        );
        if !complete_read || !valid || !writer_ok { return Err("payload_mismatch"); }
        if rc != (BYTES / chunk) as u64 || wc != rc || rx != BYTES as u64 || wx != rx {
            return Err("bulk_io_count");
        }
    }
    Ok(())
}

const SHMEM: usize = 0x4500_0000;
const D_CHUNK: usize = 4096;

fn bench_d_run(bytes: usize, shared: bool) -> Result<(), &'static str> {
    let ready = new_pipe()?;
    let done = new_pipe()?;
    let data = if shared { None } else { Some(new_pipe()?) };
    let init = ipc_read().ok_or("ipc_metrics")?;
    if shared && raw_syscall(480, [SHMEM, bytes, 0]) != 0 {
        return Err("shm_map");
    }
    let before = ipc_read().ok_or("ipc_metrics")?;
    let child = fork();
    if child < 0 { return Err("fork"); }
    let blocks = bytes / D_CHUNK;
    let mut buffer = vec![0; D_CHUNK];
    if child == 0 {
        close(ready[1]);
        close(done[0]);
        if let Some(fds) = data { close(fds[1]); }
        for block in 0..blocks {
            let mut command = [0];
            if read(ready[0], &mut command) != 1 || command[0] != block as u8 {
                exit(1);
            }
            let good = if let Some(fds) = data {
                read(fds[0], &mut buffer) == D_CHUNK as isize
                    && matches_data(&buffer, SEED, block * D_CHUNK)
            } else {
                (0..D_CHUNK).all(|i| {
                    let offset = block * D_CHUNK + i;
                    let value = unsafe { ((SHMEM + offset) as *const u8).read_volatile() };
                    value == byte_from(SEED, offset)
                })
            };
            if write(done[1], &[if good { !command[0] } else { 0 }]) != 1 || !good {
                exit(1);
            }
        }
        exit(0);
    }
    close(ready[0]);
    close(done[1]);
    if let Some(fds) = data { close(fds[0]); }
    let start = get_time_us();
    let (i0, c0) = counters();
    let mut valid = true;
    for block in 0..blocks {
        let offset = block * D_CHUNK;
        if shared {
            for i in 0..D_CHUNK {
                unsafe {
                    ((SHMEM + offset + i) as *mut u8).write_volatile(byte_from(SEED, offset + i));
                }
            }
        } else {
            filled(&mut buffer, SEED, offset);
        }
        valid = write(ready[1], &[block as u8]) == 1;
        if let Some(fds) = data { valid &= write(fds[1], &buffer) == D_CHUNK as isize; }
        let mut ack = [0];
        valid &= read(done[0], &mut ack) == 1 && ack[0] == !(block as u8);
        if !valid { break; }
    }
    let (i1, c1) = counters();
    let elapsed = get_time_us() - start;
    let after = ipc_read().ok_or("ipc_metrics")?;
    close(ready[1]);
    close(done[0]);
    if let Some(fds) = data { close(fds[1]); }
    let mut status = -1;
    valid &= waitpid(child as usize, &mut status) == child && status == 0;
    if shared { valid &= munmap(SHMEM, bytes) == 0; }
    let rc = after.pipe_read_calls - before.pipe_read_calls;
    let wc = after.pipe_write_calls - before.pipe_write_calls;
    let rx = after.pipe_read_bytes - before.pipe_read_bytes;
    let wx = after.pipe_write_bytes - before.pipe_write_bytes;
    let maps = before.shm_map_ok_cnt - init.shm_map_ok_cnt;
    let rate = rate_milli(bytes, elapsed);
    println!(
        "[METRIC] case=perf.d path={} bytes={} chunk=4096 read_calls={} write_calls={} read_bytes={} write_bytes={} shm_map_ok_cnt={} elapsed_us={} mib_s={}.{:03} rdinstret={} rdcycle={} csr_supported={} data_ok={}",
        if shared { "shm" } else { "pipe" }, bytes, rc, wc, rx, wx, maps, elapsed,
        rate / 1000, rate % 1000, i1.wrapping_sub(i0), c1.wrapping_sub(c0),
        counters_ok() as u8, valid as u8,
    );
    if !valid { return Err("payload_mismatch"); }
    let calls = blocks as u64 * if shared { 2 } else { 3 };
    let moved = blocks as u64 * if shared { 2 } else { 4098 };
    (rc == calls && wc == calls && rx == moved && wx == moved && maps == shared as u64)
        .then_some(())
        .ok_or("pipe_cost_mismatch")
}

fn bench_d() -> Result<(), &'static str> {
    for bytes in [65_536, 262_144] {
        for shared in [false, true] {
            bench_d_run(bytes, shared)?;
        }
    }
    Ok(())
}

#[no_mangle]
pub fn main() -> i32 {
    let selector = case_selector();
    if matches!(selector, b'0' | b'3' | b'4') {
        init_counters();
    }
    let mut ok = true;
    for (key, id, run) in [
        (b'1', Q1, bench_a as fn() -> Result<(), &'static str>),
        (b'2', Q2, bench_b),
        (b'3', Q3, bench_c),
        (b'4', Q4, bench_d),
    ] {
        if selector != b'0' && selector != key { continue; }
        match run() {
            Ok(()) => println!("[PASS] {}", id),
            Err(reason) => {
                println!("[FAIL] {} reason={}", id, reason);
                ok = false;
            }
        }
    }
    if ok { 0 } else { 1 }
}
