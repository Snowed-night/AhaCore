#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use eval_abi::{case_selector, get_time_us, raw_syscall, thread_stat, ThreadWaitStat};
use user_lib::{close, exit, fork, open, pipe, read, sleep_blocking, waitpid, write, OpenFlags};

const PATH: &str = "r3_root\0";
const BYTES: usize = 777;

type Check = Result<(), &'static str>;

fn payload(seed: u32, offset: usize) -> u8 {
    ((seed as usize % 251 + 131 * offset + 17 * (offset / 512)) % 251) as u8
}

fn root_write(seed: u32) -> Check {
    let fd = open(PATH, OpenFlags::CREATE | OpenFlags::WRONLY);
    if fd < 0 {
        return Err("root_create");
    }
    let mut bytes = [0; BYTES];
    for (offset, byte) in bytes.iter_mut().enumerate() {
        *byte = payload(seed, offset);
    }
    let start = get_time_us();
    let count = write(fd as usize, &bytes);
    let elapsed = get_time_us() - start;
    let closed = close(fd as usize);
    if count != BYTES as isize {
        return Err("root_short_write");
    }
    if closed != 0 {
        return Err("root_close");
    }
    println!(
        "[METRIC] case=lab3_reg.r3 phase=write seed={} bytes_written={} write_us={}",
        seed, BYTES, elapsed
    );
    Ok(())
}

fn root_read(seed: u32) -> Check {
    let fd = open(PATH, OpenFlags::RDONLY);
    if fd < 0 {
        return Err("root_open");
    }
    let fd = fd as usize;
    let mut bytes = [0; BYTES];
    let start = get_time_us();
    let first = read(fd, &mut bytes[..512]);
    let second = read(fd, &mut bytes[512..]);
    let eof = read(fd, &mut [0]);
    let elapsed = get_time_us() - start;
    let closed = close(fd);
    if first != 512 || second != (BYTES - 512) as isize {
        return Err("root_short_read");
    }
    if let Some(offset) = bytes.iter().enumerate().position(|(i, &byte)| byte != payload(seed, i)) {
        println!("root mismatch offset={}", offset);
        return Err("root_reboot_mismatch");
    }
    if eof != 0 {
        return Err("root_eof");
    }
    if closed != 0 {
        return Err("root_close");
    }
    println!(
        "[METRIC] case=lab3_reg.r3 phase=read seed={} bytes_verified={} eof=1 read_us={}",
        seed, BYTES, elapsed
    );
    Ok(())
}


fn until_child(
    child: usize,
    predicate: impl Fn(&ThreadWaitStat) -> bool,
    reason: &'static str,
) -> Result<ThreadWaitStat, &'static str> {
    let start = get_time_us();
    loop {
        if let Some(sample) = thread_stat(child, 0).filter(&predicate) {
            return Ok(sample);
        }
        if get_time_us() - start >= 1_000_000 {
            return Err(reason);
        }
        sleep_blocking(1);
    }
}

fn pipe_wait() -> Check {
    let mut fds = [0; 2];
    if pipe(&mut fds) != 0 {
        return Err("pipe_setup");
    }
    let [rx, tx] = fds;
    if raw_syscall(411, [6, 2, 0]) != 0 || raw_syscall(411, [6, 1, 0]) != 0 {
        return Err("trace_start");
    }
    let start = get_time_us();
    let child = fork();
    if child == 0 {
        let mut data = [0];
        let correct = close(tx) == 0 && read(rx, &mut data) == 1 && data == [0xa5];
        let closed = close(rx);
        exit(if correct && closed == 0 { 0 } else { 1 });
    }
    let closed_rx = close(rx);
    let samples = (|| {
        if child < 0 || closed_rx != 0 {
            return Err("fork_or_pipe_close");
        }
        let blocked = until_child(
            child as usize,
            |stat| stat.block_cnt > stat.wakeup_cnt && stat.exited == 0,
            "pipe_not_blocked",
        )?;
        if blocked.yield_cnt != 0 {
            return Err("pipe_wait_yielded");
        }
        sleep_blocking(20);
        let idle = thread_stat(child as usize, 0).ok_or("ipc_thread_stat")?;
        if idle.dispatch_cnt != blocked.dispatch_cnt
            || idle.yield_cnt != blocked.yield_cnt
            || idle.wakeup_cnt != blocked.wakeup_cnt
            || idle.block_cnt != blocked.block_cnt
        {
            return Err("pipe_wait_not_silent");
        }
        if write(tx, &[0xa5]) != 1 {
            return Err("pipe_wake_write");
        }
        let finished = until_child(child as usize, |stat| stat.exited == 1, "pipe_child_did_not_exit")?;
        if finished.wakeup_cnt <= idle.wakeup_cnt || finished.dispatch_cnt <= idle.dispatch_cnt
            || finished.block_cnt != idle.block_cnt || finished.yield_cnt != idle.yield_cnt
        {
            return Err("pipe_wake_or_dispatch_missing");
        }
        Ok((blocked, idle, finished))
    })();
    let closed_tx = close(tx);
    let mut status = -1;
    let waited = if child >= 0 { waitpid(child as usize, &mut status) } else { -1 };
    let elapsed = get_time_us() - start;
    let stopped = raw_syscall(411, [6, 0, 0]);
    let trace_count = raw_syscall(411, [7, 0, 0]);

    let (blocked, idle, finished) = samples?;
    if waited != child || status != 0 || closed_tx != 0 {
        return Err("pipe_child_exit");
    }
    if stopped != 0 || trace_count <= 0 {
        return Err("pipe_trace");
    }
    println!(
        "[METRIC] case=lab3_reg.r2 child_pid={} tid=0 block_delta={} idle_dispatch_delta={} idle_yield_delta={} idle_wake_delta={} wake_delta={} elapsed_us={}",
        child, blocked.block_cnt, idle.dispatch_cnt - blocked.dispatch_cnt,
        idle.yield_cnt - blocked.yield_cnt, idle.wakeup_cnt - blocked.wakeup_cnt,
        finished.wakeup_cnt - idle.wakeup_cnt, elapsed
    );
    Ok(())
}

fn round_seed(args: &[&str]) -> Result<u32, &'static str> {
    args.get(1).map_or(Ok(37), |seed| seed.parse().map_err(|_| "invalid_seed"))
}

#[no_mangle]
fn main(_argc: usize, args: &[&str]) -> i32 {
    let (case, result) = match case_selector() {
        b'1' => ("LAB3_REG.R3", round_seed(args).and_then(root_write)),
        b'2' => ("LAB3_REG.R3", round_seed(args).and_then(root_read)),
        b'3' => ("LAB3_REG.R2", pipe_wait()),
        _ => ("LAB3_REG", Err("invalid_case")),
    };
    match result {
        Ok(()) => {
            println!("[PASS] {}", case);
            0
        }
        Err(reason) => {
            println!("[FAIL] {} reason={}", case, reason);
            1
        }
    }
}
