#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use eval_abi::{case_selector, get_time_us, pid, raw_syscall, thread_stat, tid, ThreadWaitStat};
use user_lib::{
    close, dup, exit, fork, pipe, read, semaphore_create, semaphore_down, semaphore_up,
    sleep_blocking, thread_create, waitpid, write,
};

const WAITPID: usize = 260;
const WAITTID: usize = 462;
const UNMAPPED: usize = 0x4000_0000;
const WATCHDOG_US: u64 = 1_000_000;
const FILL: [u8; 512] = [0xa5; 512];
const PAYLOAD: [u8; 768] = [0x6c; 768];
const MESSAGE: u8 = 0x3b;

type Check = Result<(), &'static str>;

fn new_pipe() -> Result<[usize; 2], &'static str> {
    let mut fds = [0; 2];
    (pipe(&mut fds) == 0).then_some(fds).ok_or("pipe_setup")
}

fn spawn(entry: fn(usize) -> !, arg: usize) -> Result<usize, &'static str> {
    let id = thread_create(entry as usize, arg);
    (id > 0).then_some(id as usize).ok_or("thread_setup")
}

fn until<T>(mut sample: impl FnMut() -> Option<T>) -> Option<T> {
    let start = get_time_us();
    loop {
        if let Some(value) = sample() {
            return Some(value);
        }
        if get_time_us().saturating_sub(start) >= WATCHDOG_US {
            return None;
        }
        sleep_blocking(1);
    }
}

fn exited(process: usize, thread: usize) -> Option<ThreadWaitStat> {
    until(|| thread_stat(process, thread).filter(|stat| stat.exited == 1))
}

fn wait_thread(thread: usize) -> isize {
    raw_syscall(WAITTID, [thread, 0, 0])
}

fn wait_child(child: isize, status: &mut i32) -> isize {
    raw_syscall(WAITPID, [child as usize, status as *mut i32 as usize, 0])
}

fn join(thread: usize) -> Option<(isize, ThreadWaitStat)> {
    let stat = exited(pid(), thread)?;
    Some((wait_thread(thread), stat))
}

fn reap_after_failed_wait(child: isize) {
    let _ = waitpid(child as usize, &mut 0);
}

fn child_with_gate(code: i32, inherited_write: Option<usize>) -> Result<(isize, usize), &'static str> {
    let [rx, tx] = new_pipe()?;
    let child = fork();
    if child == 0 {
        close(tx);
        if let Some(fd) = inherited_write {
            close(fd);
        }
        let mut byte = [0u8; 1];
        exit(if read(rx, &mut byte) == 1 { code } else { 1 });
    }
    close(rx);
    if child < 0 {
        close(tx);
        return Err("fork_failed");
    }
    Ok((child, tx))
}

fn child_exit(code: i32) -> Result<isize, &'static str> {
    let child = fork();
    if child == 0 {
        exit(code);
    }
    (child > 0).then_some(child).ok_or("fork_failed")
}

#[derive(Clone, Copy)]
enum Gate {
    Pipe(usize),
    Semaphore(usize),
}

impl Gate {
    fn release(self) -> bool {
        match self {
            Self::Pipe(fd) => {
                let ok = write(fd, &[1]) == 1;
                close(fd);
                ok
            }
            Self::Semaphore(sem) => {
                semaphore_up(sem);
                true
            }
        }
    }
}

struct WatchedWait {
    before: ThreadWaitStat,
    gate: Gate,
    returned: AtomicBool,
}

fn release_waiter(arg: usize) -> ! {
    // The waiting thread keeps this configuration alive until this thread exits.
    let watch = unsafe { &*(arg as *const WatchedWait) };
    let current = || thread_stat(watch.before.pid as usize, watch.before.tid as usize);
    let blocked = until(|| {
        if watch.returned.load(Ordering::Acquire) {
            return Some(None);
        }
        current()
            .filter(|stat| stat.block_cnt > watch.before.block_cnt)
            .map(Some)
    })
    .flatten();

    let mut valid = false;
    if let Some(blocked) = blocked {
        let blocked_at = get_time_us();
        sleep_blocking(20);
        if let Some(idle) = current() {
            let idle_dispatch = idle.dispatch_cnt - blocked.dispatch_cnt;
            let idle_yield = idle.yield_cnt - blocked.yield_cnt;
            let block_delta = blocked.block_cnt - watch.before.block_cnt;
            let window_us = get_time_us().saturating_sub(blocked_at);
            println!(
                "[METRIC] case={} block_delta={} idle_dispatch={} idle_yield={} window_us={}",
                match watch.gate {
                    Gate::Pipe(_) => "ipc_stage1.w1a",
                    Gate::Semaphore(_) => "ipc_stage1.w1b",
                },
                block_delta, idle_dispatch, idle_yield, window_us
            );
            valid = idle_dispatch == 0
                && idle_yield == 0
                && idle.wakeup_cnt == watch.before.wakeup_cnt
                && idle.yield_cnt == watch.before.yield_cnt
                && !watch.returned.load(Ordering::Acquire);
        }
    }
    let released = watch.gate.release();
    exit(if valid && released { 0 } else { 1 });
}

fn watched_wait(gate: Gate, call: impl FnOnce() -> isize) -> (isize, bool) {
    let Some(before) = thread_stat(pid(), tid()) else {
        gate.release();
        return (call(), false);
    };
    let previous_wakes = before.wakeup_cnt;
    let watch = WatchedWait {
        before,
        gate,
        returned: AtomicBool::new(false),
    };
    let Ok(controller) = spawn(release_waiter, &watch as *const _ as usize) else {
        gate.release();
        return (call(), false);
    };
    let returned = call();
    watch.returned.store(true, Ordering::Release);
    let woke = thread_stat(pid(), tid()).is_some_and(|stat| stat.wakeup_cnt > previous_wakes);
    // Join even on a failed measured wait so the controller cannot outlive its argument.
    let controller_code = user_lib::waittid(controller);
    (returned, woke && controller_code == 0)
}

fn w1a() -> Check {
    let mut code = -99;

    let child = child_exit(17)?;
    let child_exited = exited(child as usize, 0).is_some();
    let before = thread_stat(pid(), tid()).ok_or("stat_unavailable")?;
    let first = wait_child(child, &mut code);
    let first_ok = child_exited && first == child && code == 17
        && wait_child(child, &mut code) == -1
        && thread_stat(pid(), tid()).is_some_and(|stat| stat.block_cnt == before.block_cnt);
    if first != child {
        reap_after_failed_wait(child);
    }

    let (child, gate) = child_with_gate(31, None)?;
    let (returned, exact_block) = watched_wait(Gate::Pipe(gate), || wait_child(child, &mut code));
    let exact_ok = returned == child && code == 31;
    if returned != child {
        reap_after_failed_wait(child);
    }

    let (first_child, first_gate) = child_with_gate(41, None)?;
    let (second_child, second_gate) = match child_with_gate(42, Some(first_gate)) {
        Ok(child) => child,
        Err(reason) => {
            Gate::Pipe(first_gate).release();
            reap_after_failed_wait(first_child);
            return Err(reason);
        }
    };
    let (returned, any_block) = watched_wait(Gate::Pipe(second_gate), || wait_child(-1, &mut code));
    let any_ok = returned == second_child && code == 42;
    let released_first = Gate::Pipe(first_gate).release();
    let first_reaped = returned == first_child || (waitpid(first_child as usize, &mut code) == first_child && code == 41);
    if returned != second_child {
        reap_after_failed_wait(second_child);
    }
    let no_children = wait_child(-1, &mut code) == -1;

    let child = child_exit(53)?;
    let dead = exited(child as usize, 0).is_some();
    let invalid = raw_syscall(WAITPID, [child as usize, UNMAPPED, 0]);
    let retry = wait_child(child, &mut code);
    let retry_ok = dead && invalid == -1 && retry == child && code == 53
        && wait_child(child, &mut code) == -1;
    if retry != child {
        reap_after_failed_wait(child);
    }
    println!("[METRIC] case=ipc_stage1.w1a invalid_ptr_retry={}", retry_ok as u8);

    if !exact_block || !any_block {
        Err("wait_not_blocked")
    } else if !first_ok || !exact_ok || !any_ok || !released_first || !first_reaped || !no_children {
        Err("waitpid_result")
    } else if !retry_ok {
        Err("failed_writeback_reaped_child")
    } else {
        Ok(())
    }
}

fn exit_thread(code: usize) -> ! {
    exit(code as i32)
}

fn gated_thread(sem: usize) -> ! {
    semaphore_down(sem);
    let before = thread_stat(pid(), tid());
    let self_wait = wait_thread(tid());
    let ok = before.zip(thread_stat(pid(), tid()))
        .is_some_and(|(a, b)| a.block_cnt == b.block_cnt && self_wait == -1);
    exit(if ok { 37 } else { 1 });
}

fn w1b() -> Check {
    let target = spawn(exit_thread, 21)?;
    let dead = exited(pid(), target).is_some();
    let before = thread_stat(pid(), tid()).ok_or("stat_unavailable")?;
    let early_ret = wait_thread(target);
    let early_ok = dead && early_ret == 21 && wait_thread(target) == -1
        && thread_stat(pid(), tid()).is_some_and(|stat| stat.block_cnt == before.block_cnt);
    if early_ret == -2 {
        user_lib::waittid(target);
    }

    let gate = semaphore_create(0);
    if gate < 0 {
        return Err("semaphore_setup");
    }
    let target = spawn(gated_thread, gate as usize)?;
    let (returned, blocked) = watched_wait(Gate::Semaphore(gate as usize), || wait_thread(target));
    if returned <= 0 && exited(pid(), target).is_some() {
        let _ = wait_thread(target);
    }
    let before = thread_stat(pid(), tid()).ok_or("stat_unavailable")?;
    let main_bad = wait_thread(0) == -1;
    let gone = wait_thread(target) == -1;
    let missing = wait_thread(1024) == -1;
    let bad_cases = main_bad as u8 + gone as u8 + missing as u8 + (returned == 37) as u8;
    let no_block = thread_stat(pid(), tid()).is_some_and(|stat| stat.block_cnt == before.block_cnt);
    println!("[METRIC] case=ipc_stage1.w1b bad_tid_cases={}", bad_cases);

    if !blocked {
        Err("wait_not_blocked")
    } else if !early_ok || bad_cases != 4 || !no_block {
        Err("waittid_result")
    } else {
        Ok(())
    }
}

const READ_BYTE: usize = 0;
const WRITE_ALL: usize = 1;
const READ_EOF: usize = 2;
const WRITE_CLOSED: usize = 3;
const WRITE_PARTIAL: usize = 4;

fn io_worker(arg: usize) -> ! {
    let fd = arg >> 3;
    let mut byte = [0; 1];
    let ok = match arg & 7 {
        READ_BYTE => read(fd, &mut byte) == 1 && byte[0] == MESSAGE,
        WRITE_ALL => write(fd, &PAYLOAD) == PAYLOAD.len() as isize,
        READ_EOF => read(fd, &mut byte) == 0,
        WRITE_CLOSED => write(fd, &PAYLOAD[..16]) == -1,
        WRITE_PARTIAL => write(fd, &PAYLOAD[..513]) == 512,
        _ => false,
    };
    exit(if ok { 0 } else { 1 });
}

fn start_io(fd: usize, op: usize) -> Result<usize, &'static str> {
    spawn(io_worker, (fd << 3) | op)
}

fn waiting(thread: usize, process: usize) -> Option<ThreadWaitStat> {
    until(|| thread_stat(process, thread).filter(|stat| {
        stat.block_cnt > stat.wakeup_cnt || stat.yield_cnt > 0 || stat.exited != 0
    }))
}

static WORK_STOP: AtomicBool = AtomicBool::new(false);
static WORK_BATCHES: AtomicUsize = AtomicUsize::new(0);

fn cpu_worker(_: usize) -> ! {
    while !WORK_STOP.load(Ordering::Acquire) {
        let mut sum = 0usize;
        for i in 0..128 {
            let i = core::hint::black_box(i);
            sum += i * i;
        }
        if sum != 690_880 {
            exit(1);
        }
        WORK_BATCHES.fetch_add(1, Ordering::Release);
    }
    exit(0);
}

fn io_window(full: bool) -> Check {
    let [rx, tx] = new_pipe()?;
    if full && write(tx, &FILL) != 512 {
        close(rx);
        close(tx);
        return Err("pipe_fill");
    }
    let worker = start_io(if full { tx } else { rx }, if full { WRITE_ALL } else { READ_BYTE })?;
    let blocked = waiting(worker, pid());
    WORK_STOP.store(false, Ordering::Release);
    WORK_BATCHES.store(0, Ordering::Release);
    let background = spawn(cpu_worker, 0);
    let started = get_time_us();
    sleep_blocking(80);
    let batches = until(|| {
        let batches = WORK_BATCHES.load(Ordering::Acquire);
        (batches > 0).then_some(batches)
    }).unwrap_or(0);
    let idle = thread_stat(pid(), worker);
    let elapsed = get_time_us().saturating_sub(started);
    let data_ok = if full {
        let mut stream = [0; 512 + 768];
        read(rx, &mut stream) == stream.len() as isize
            && stream[..512] == FILL
            && stream[512..] == PAYLOAD
    } else {
        write(tx, &[MESSAGE]) == 1
    };
    let worker_done = join(worker);
    WORK_STOP.store(true, Ordering::Release);
    let cpu_ok = background.ok().and_then(join).is_some_and(|(code, _)| code == 0);
    close(rx);
    close(tx);

    let (Some(blocked), Some(idle)) = (blocked, idle) else {
        return Err("wait_not_blocked");
    };
    let idle_dispatch = idle.dispatch_cnt - blocked.dispatch_cnt;
    let idle_yield = idle.yield_cnt - blocked.yield_cnt;
    let recovered = worker_done.is_some_and(|(code, stat)| code == 0 && stat.wakeup_cnt > idle.wakeup_cnt);
    println!(
        "[METRIC] case=ipc_stage1.w1c path={} block_delta={} idle_dispatch={} idle_yield={} worker_batches={} wait_us={}",
        if full { "full_write" } else { "empty_read" },
        idle.block_cnt, idle_dispatch, idle_yield, batches, elapsed
    );
    if idle.yield_cnt > 0 {
        Err("wait_yielded")
    } else if blocked.block_cnt == 0
        || idle_dispatch != 0
        || idle.wakeup_cnt != 0
        || idle.exited != 0
    {
        Err("wait_not_blocked")
    } else if !data_ok || !recovered {
        Err("pipe_io_result")
    } else if batches == 0 || !cpu_ok {
        Err("background_no_progress")
    } else {
        Ok(())
    }
}

fn w1c() -> Check {
    let empty = io_window(false);
    let full = io_window(true);
    empty.and(full)
}

fn close_many(readers: bool) -> Result<usize, &'static str> {
    let [rx, tx] = new_pipe()?;
    let duplicate = if readers { dup(tx) } else { -1 };
    if (readers && duplicate < 0) || (!readers && write(tx, &FILL) != 512) {
        close(rx);
        close(tx);
        return Err("pipe_setup");
    }
    let mut ids = [0; 3];
    let mut ready = true;
    for id in &mut ids {
        let Ok(thread) = start_io(if readers { rx } else { tx }, if readers { READ_EOF } else { WRITE_CLOSED }) else {
            ready = false;
            break;
        };
        *id = thread;
        ready &= waiting(thread, pid()).is_some_and(|stat| {
            stat.block_cnt == 1 && stat.wakeup_cnt == 0 && stat.yield_cnt == 0 && stat.exited == 0
        });
    }
    if readers {
        close(tx);
        ready &= ids.iter().all(|&thread| thread != 0 && thread_stat(pid(), thread)
            .is_some_and(|stat| stat.wakeup_cnt == 0 && stat.exited == 0));
        close(duplicate as usize);
    } else {
        close(rx);
    }
    let mut finished = 0;
    for thread in ids {
        if thread != 0 && join(thread).is_some_and(|(code, stat)| code == 0 && stat.wakeup_cnt == 1) {
            finished += 1;
        }
    }
    close(if readers { rx } else { tx });
    Ok(if ready { finished } else { 0 })
}

fn close_partial() -> Check {
    let [rx, tx] = new_pipe()?;
    let worker = start_io(tx, WRITE_PARTIAL)?;
    let blocked = waiting(worker, pid()).is_some_and(|stat| stat.block_cnt == 1 && stat.wakeup_cnt == 0);
    close(rx);
    let completed = join(worker).is_some_and(|(code, stat)| code == 0 && stat.wakeup_cnt == 1);
    close(tx);
    (blocked && completed).then_some(()).ok_or("partial_write_result")
}

fn process_exit() -> Check {
    let [rx, tx] = new_pipe()?;
    let child = fork();
    if child == 0 {
        close(rx);
        let Ok([inner_rx, _inner_tx]) = new_pipe() else { exit(1) };
        let Ok(worker) = start_io(inner_rx, READ_EOF) else { exit(1) };
        // A freshly forked process has only its TID 0 main thread.
        if worker != 1 || !waiting(worker, pid()).is_some_and(|stat| {
            stat.block_cnt == 1 && stat.wakeup_cnt == 0 && stat.yield_cnt == 0
        }) {
            exit(1);
        }
        exit(17);
    }
    close(tx);
    if child < 0 {
        close(rx);
        return Err("fork_failed");
    }
    let eof = read(rx, &mut [0]) == 0;
    close(rx);
    let mut code = -99;
    let reaped = waitpid(child as usize, &mut code) == child;
    let sibling_exited = thread_stat(child as usize, 1)
        .is_some_and(|stat| stat.exited == 1 && stat.wakeup_cnt == 1);
    (eof && reaped && code == 17 && sibling_exited).then_some(()).ok_or("exit_cleanup")
}

fn w1d() -> Check {
    let readers = close_many(true).unwrap_or(0);
    let writers = close_many(false).unwrap_or(0);
    let partial = close_partial().is_ok();
    let child = process_exit().is_ok();
    println!(
        "[METRIC] case=ipc_stage1.w1d reader_eof={} writer_closed={} partial_ret={} proc_exit_code={}",
        readers, writers, if partial { "512" } else { "na" }, if child { "17" } else { "na" }
    );
    (readers == 3 && writers == 3 && partial && child)
        .then_some(()).ok_or("close_wake_incomplete")
}

#[no_mangle]
fn main() -> i32 {
    let cases: [(&str, fn() -> Check); 4] = [("W1A", w1a), ("W1B", w1b), ("W1C", w1c), ("W1D", w1d)];
    let selector = case_selector();
    if !(b'0'..=b'4').contains(&selector) {
        println!("[FAIL] IPC_STAGE1 reason=bad_selector");
        return 1;
    }
    let mut ok = true;
    for (index, (name, case)) in cases.iter().enumerate() {
        if selector != b'0' && selector != b'1' + index as u8 {
            continue;
        }
        match case() {
            Ok(()) => println!("[PASS] IPC_STAGE1.{}", name),
            Err(reason) => {
                println!("[FAIL] IPC_STAGE1.{} reason={}", name, reason);
                ok = false;
            }
        }
    }
    if selector == b'0' {
        if ok {
            println!("[PASS] IPC_STAGE1");
        } else {
            println!("[FAIL] IPC_STAGE1 reason=subtest_failed");
        }
    }
    if ok { 0 } else { 1 }
}
