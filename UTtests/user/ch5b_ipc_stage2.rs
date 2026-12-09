#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use core::sync::atomic::{AtomicU32, Ordering};
use eval_abi::{case_selector, get_time_us, pid, raw_syscall, thread_stat, ThreadWaitStat};
use user_lib::{close, exit, fork, pipe, read, sleep_blocking, thread_create, waitpid, write};

const CAPACITY: usize = 512;
const FILL: [u8; CAPACITY] = [0xfd; CAPACITY];
const A: [u8; 65] = [0x2a; 65];
const B: [u8; 65] = [0x6b; 65];
const READ: usize = 63;
const WRITE: usize = 64;
const WAITTID: usize = 462;
const UNMAPPED: usize = 0x4000_0000;
const WATCHDOG_US: u64 = 1_000_000;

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

fn waiting(process: usize, thread: usize) -> Option<ThreadWaitStat> {
    until(|| thread_stat(process, thread).filter(|s| {
        s.block_cnt > s.wakeup_cnt || s.yield_cnt > 0 || s.exited != 0
    }))
}

fn is_blocked(stat: &ThreadWaitStat) -> bool {
    stat.block_cnt > stat.wakeup_cnt && stat.exited == 0 && stat.yield_cnt == 0
}

fn exited(thread: usize) -> Option<ThreadWaitStat> {
    until(|| thread_stat(pid(), thread).filter(|s| s.exited == 1))
}

fn join(thread: usize) -> Option<(isize, ThreadWaitStat)> {
    let stat = exited(thread)?;
    let code = raw_syscall(WAITTID, [thread, 0, 0]);
    Some((code, stat))
}

fn read_exact(fd: usize, mut buf: &mut [u8]) -> bool {
    while !buf.is_empty() {
        let n = read(fd, buf);
        if n <= 0 || n as usize > buf.len() {
            return false;
        }
        buf = &mut buf[n as usize..];
    }
    true
}

fn eof(fd: usize) -> bool {
    read(fd, &mut [0]) == 0
}

const WRITER_A: usize = 0;
const WRITER_B: usize = 1;
const BAD_BUFFER: usize = 2;

fn single_writer(arg: usize) -> ! {
    // The low bits carry the record length and writer kind.
    let fd = arg >> 9;
    let len = (arg >> 2) & 0x7f;
    let ret = match arg & 3 {
        WRITER_A => write(fd, &A[..len]),
        WRITER_B => write(fd, &B[..len]),
        BAD_BUFFER => raw_syscall(WRITE, [fd, UNMAPPED, len]),
        _ => -1,
    };
    exit(ret as i32);
}

fn start_writer(fd: usize, len: usize, kind: usize) -> Result<usize, &'static str> {
    spawn(single_writer, (fd << 9) | (len << 2) | kind)
}

fn verify_join(result: &Option<(isize, ThreadWaitStat)>, expected: isize) -> bool {
    result.as_ref().is_some_and(|(code, _)| *code == expected)
}

fn directed_short(len: usize) -> Check {
    let [rx, tx] = new_pipe()?;
    if write(tx, &FILL) != CAPACITY as isize {
        close(rx);
        close(tx);
        return Err("pipe_fill");
    }
    let writer_a = start_writer(tx, len, WRITER_A)?;
    let before_a = waiting(pid(), writer_a);
    let writer_b = start_writer(tx, len, WRITER_B)?;
    let before_b = waiting(pid(), writer_b);

    let mut fill = [0; CAPACITY];
    let first_read = read_exact(rx, &mut fill[..16]);
    let wakes = |writer, before: &Option<ThreadWaitStat>| {
        before.as_ref().zip(thread_stat(pid(), writer))
            .is_some_and(|(before, after)| after.wakeup_cnt > before.wakeup_cnt)
    };
    let early_a = wakes(writer_a, &before_a);
    let early_b = wakes(writer_b, &before_b);
    if early_a {
        // A non-atomic writer can use these 16 bytes, then rejoin behind B.
        if let Some(before) = &before_a {
            let _ = until(|| thread_stat(pid(), writer_a)
                .filter(|s| s.block_cnt > before.block_cnt || s.exited == 1));
        }
    }
    let second_read = read_exact(rx, &mut fill[16..16 + len]);
    let next_writer = if early_a { writer_b } else { writer_a };
    let first_completed = exited(next_writer).is_some();
    let rest_fill = read_exact(rx, &mut fill[16 + len..]);

    let a = join(writer_a);
    let b = join(writer_b);
    close(tx);
    let mut tail = [0; 128];
    let data_ok = read_exact(rx, &mut tail[..2 * len]);
    let end_ok = eof(rx);
    close(rx);

    let records_ok = tail[..len] == A[..len] && tail[len..2 * len] == B[..len];
    let ready = before_a.as_ref().is_some_and(is_blocked) && before_b.as_ref().is_some_and(is_blocked);
    println!(
        "[TRACE] case=ipc_stage2.p2a event=directed length={} a_woke_at_16={} b_woke_at_16={} records_ok={}",
        len, early_a as u8, early_b as u8, records_ok as u8
    );
    if !first_read || !second_read || !rest_fill || !data_ok || !end_ok || fill != FILL
        || !verify_join(&a, len as isize) || !verify_join(&b, len as isize)
    {
        Err("short_write_data")
    } else if !records_ok {
        Err("short_write_interleaved")
    } else if !ready || !first_completed {
        Err("short_writer_not_blocked")
    } else if early_a || early_b {
        Err("short_writer_woke_early")
    } else {
        Ok(())
    }
}

fn record_byte(writer: u8, sequence: u8, index: usize) -> u8 {
    match index {
        0 => writer,
        1 => sequence,
        n => writer.wrapping_mul(89) ^ sequence.wrapping_mul(31) ^ (n as u8).wrapping_mul(7),
    }
}

fn write_records(fd: usize, len: usize, writer: u8) -> bool {
    let mut data = [0; 64];
    for sequence in 0..32 {
        for (index, byte) in data[..len].iter_mut().enumerate() {
            *byte = record_byte(writer, sequence, index);
        }
        if write(fd, &data[..len]) != len as isize {
            return false;
        }
    }
    true
}

fn record_writer(arg: usize) -> ! {
    let fd = arg >> 8;
    let len = (arg >> 1) & 0x7f;
    let writer = (arg & 1) as u8;
    exit(if write_records(fd, len, writer) { 0 } else { 1 });
}

fn start_record_writer(rx: usize, tx: usize, len: usize, writer: u8, process: bool)
    -> Result<usize, &'static str>
{
    if !process {
        return spawn(record_writer, (tx << 8) | (len << 1) | writer as usize);
    }
    let child = fork();
    if child == 0 {
        close(rx);
        let ok = write_records(tx, len, writer);
        close(tx);
        exit(if ok { 0 } else { 1 });
    }
    (child > 0).then_some(child as usize).ok_or("fork_failed")
}

fn record_race(len: usize, process: bool) -> Check {
    let [rx, tx] = new_pipe()?;
    let mut prefix = [0; CAPACITY];
    if write(tx, &FILL[..19]) != 19
        || !read_exact(rx, &mut prefix[..19])
        || prefix[..19] != FILL[..19]
        || write(tx, &FILL) != CAPACITY as isize
    {
        close(rx);
        close(tx);
        return Err("pipe_fill");
    }

    let [mut a, mut b] = [false; 2];
    let mut ids = [0; 2];
    for (writer, blocked) in [(0, &mut a), (1, &mut b)] {
        let id = start_record_writer(rx, tx, len, writer, process)?;
        ids[writer as usize] = id;
        let (process_id, thread_id) = if process { (id, 0) } else { (pid(), id) };
        *blocked = waiting(process_id, thread_id).as_ref().is_some_and(is_blocked);
    }
    if process {
        close(tx);
    }
    let prefix_ok = read_exact(rx, &mut prefix) && prefix == FILL;
    let mut seen = [0u32; 2];
    let mut mixed = 0;
    let mut record = [0; 64];
    for _ in 0..64 {
        if !read_exact(rx, &mut record[..len]) {
            mixed += 1;
            break;
        }
        let (writer, sequence) = (record[0], record[1]);
        if writer >= 2 || sequence >= 32
            || record[..len].iter().enumerate().any(|(i, &byte)| byte != record_byte(writer, sequence, i))
            || seen[writer as usize] & (1 << sequence) != 0
        {
            mixed += 1;
        } else {
            seen[writer as usize] |= 1 << sequence;
        }
    }
    let mut all_done = true;
    for id in ids {
        all_done &= if process {
            let mut status = -1;
            waitpid(id, &mut status) == id as isize && status == 0
        } else {
            verify_join(&join(id), 0)
        };
    }
    if !process {
        close(tx);
    }
    let end_ok = eof(rx);
    close(rx);
    println!(
        "[METRIC] case=ipc_stage2.p2a topology={} length={} records_per_run=64 mixed_records={}",
        if process { "process" } else { "thread" }, len, mixed
    );
    if mixed != 0 || seen != [u32::MAX; 2] {
        Err("short_write_interleaved")
    } else if !all_done || !end_ok || !prefix_ok {
        Err("short_write_data")
    } else if !a || !b {
        Err("short_writer_not_blocked")
    } else {
        Ok(())
    }
}

fn long_boundary() -> Check {
    let [rx, tx] = new_pipe()?;
    if write(tx, &FILL[..496]) != 496 {
        close(rx);
        close(tx);
        return Err("pipe_fill");
    }
    let a = start_writer(tx, 65, WRITER_A)?;
    let a_blocked = waiting(pid(), a).as_ref().is_some_and(is_blocked);
    let b = start_writer(tx, 16, WRITER_B)?;
    let b_blocked = waiting(pid(), b).as_ref().is_some_and(is_blocked);
    let mut initial = [0; CAPACITY];
    let initial_read = read_exact(rx, &mut initial);
    let partial = initial_read && initial[..496] == FILL[..496] && initial[496..] == A[..16];

    let a_result = join(a);
    let b_result = join(b);
    close(tx);
    let mut rest = [0; 65];
    let read_ok = read_exact(rx, &mut rest);
    let end_ok = eof(rx);
    close(rx);

    let long_then_short = rest[..49] == A[16..] && rest[49..] == B[..16];
    let short_then_long = rest[..16] == B[..16] && rest[16..] == A[16..];
    println!("[METRIC] case=ipc_stage2.p2a long65_partial={}", if partial { 16 } else { 0 });
    (a_blocked && b_blocked && partial && verify_join(&a_result, 65)
        && verify_join(&b_result, 16) && read_ok && end_ok && (long_then_short || short_then_long))
        .then_some(()).ok_or("long_write_boundary")
}

fn p2a() -> Check {
    let short63 = directed_short(63);
    let short64 = directed_short(64);
    let mut race = Ok(());
    for len in [63, 64] {
        for process in [false, true] {
            let run = record_race(len, process);
            race = race.and(run);
        }
    }
    let long = long_boundary();
    short63.and(short64).and(race).and(long)
}

fn p2b() -> Check {
    let [rx, tx] = new_pipe()?;
    if write(tx, &FILL) != CAPACITY as isize {
        close(rx);
        close(tx);
        return Err("pipe_fill");
    }
    let a = start_writer(tx, 64, WRITER_A)?;
    let before_a = waiting(pid(), a);
    let b = start_writer(tx, 16, WRITER_B)?;
    let before_b = waiting(pid(), b);

    let mut fill = [0; CAPACITY];
    let read16 = read_exact(rx, &mut fill[..16]);
    println!("[TRACE] case=ipc_stage2.p2b event=read seq=1 free=16");
    let started = get_time_us();
    let _ = until(|| {
        let after_a = thread_stat(pid(), a)?;
        let after_b = thread_stat(pid(), b)?;
        (before_a.as_ref().is_some_and(|s| after_a.wakeup_cnt > s.wakeup_cnt)
            || after_b.exited != 0).then_some(())
    });
    let after_a = thread_stat(pid(), a);
    let after_b = thread_stat(pid(), b);
    let a_counts = before_a.as_ref().zip(after_a.as_ref()).map(|(before, after)| (
        after.wakeup_cnt - before.wakeup_cnt,
        after.dispatch_cnt - before.dispatch_cnt,
        after.exited,
    ));
    let b_wake = before_b.as_ref().zip(after_b.as_ref())
        .map(|(before, after)| after.wakeup_cnt - before.wakeup_cnt);
    let b_progress = b_wake == Some(1) && after_b.as_ref().is_some_and(|s| s.exited == 1);
    let first_ok = a_counts == Some((0, 0, 0)) && b_progress;
    let b_delay_us = get_time_us().saturating_sub(started);

    let read64 = read_exact(rx, &mut fill[16..80]);
    println!("[TRACE] case=ipc_stage2.p2b event=read seq=2 free_added=64");
    let completed_after64 = first_ok && exited(a).is_some();
    let rest_fill = read_exact(rx, &mut fill[80..]);
    let a_done = join(a);
    let b_done = join(b);
    close(tx);
    let mut tail = [0; 80];
    let tail_ok = read_exact(rx, &mut tail) && tail[..16] == B[..16] && tail[16..] == A[..64];
    let end_ok = eof(rx);
    close(rx);

    let a_next_wake = after_a.as_ref().zip(a_done.as_ref())
        .map(|(before, (_, after))| after.wakeup_cnt - before.wakeup_cnt);
    println!(
        "[METRIC] case=ipc_stage2.p2b a_wake_at_16={} b_wake_at_16={} a_wake_after_64={} a_ret={} b_ret={} phase1_us={}",
        a_counts.map(|(wake, _, _)| wake).unwrap_or(0), b_wake.unwrap_or(0), a_next_wake.unwrap_or(0),
        a_done.as_ref().map(|(ret, _)| *ret).unwrap_or(-1),
        b_done.as_ref().map(|(ret, _)| *ret).unwrap_or(-1), b_delay_us
    );

    if !before_a.as_ref().is_some_and(is_blocked) || !before_b.as_ref().is_some_and(is_blocked) {
        Err("writer_not_blocked")
    } else if a_counts.is_some_and(|(wakes, dispatches, exited)| wakes != 0 || dispatches != 0 || exited != 0) {
        Err("nonfitting_writer_woke")
    } else if !b_progress || !completed_after64 || a_next_wake != Some(1) {
        Err("fitting_writer_not_resumed")
    } else if !read16 || !read64 || !rest_fill || !tail_ok || !end_ok || fill != FILL
        || !verify_join(&a_done, 64) || !verify_join(&b_done, 16)
    {
        Err("writer_data")
    } else {
        Ok(())
    }
}

const STREAM_BYTES: usize = 64 * 1024;
const SEED: u32 = 0x2a71_c9d3;
static WRITE_CRC: AtomicU32 = AtomicU32::new(0);

fn next_byte(state: &mut u32) -> u8 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state as u8
}

fn crc32_byte(mut crc: u32, byte: u8) -> u32 {
    crc ^= byte as u32;
    for _ in 0..8 {
        let poly = if crc & 1 != 0 { 0xedb8_8320 } else { 0 };
        crc = (crc >> 1) ^ poly;
    }
    crc
}

fn stream_writer(fd: usize) -> ! {
    let mut state = SEED;
    let mut crc = u32::MAX;
    let mut chunk = [0; 4096];
    let mut written = 0;
    while written < STREAM_BYTES {
        for byte in &mut chunk {
            *byte = next_byte(&mut state);
            crc = crc32_byte(crc, *byte);
        }
        if write(fd, &chunk) != chunk.len() as isize {
            break;
        }
        written += chunk.len();
    }
    WRITE_CRC.store(!crc, Ordering::Release);
    close(fd);
    exit(if written == STREAM_BYTES { 0 } else { 1 });
}

fn wrap_and_stream() -> Check {
    let [rx, tx] = new_pipe()?;
    let first: [u8; 400] = core::array::from_fn(|i| (i as u8).wrapping_mul(19).wrapping_add(5));
    let second: [u8; 412] = core::array::from_fn(|i| (i as u8).wrapping_mul(53).wrapping_add(17));
    let mut data = [0; CAPACITY];
    let wrapped = write(tx, &first) == 400
        && read_exact(rx, &mut data[..300])
        && data[..300] == first[..300]
        && write(tx, &second) == 412
        && read_exact(rx, &mut data)
        && data[..100] == first[300..]
        && data[100..] == second;
    if !wrapped {
        close(tx);
        close(rx);
        return Err("pipe_wraparound");
    }

    WRITE_CRC.store(0, Ordering::Release);
    let writer = spawn(stream_writer, tx)?;
    let mut state = SEED;
    let mut crc = u32::MAX;
    let mut received = 0;
    let mut checksum_ok = true;
    while received < STREAM_BYTES {
        let len = (STREAM_BYTES - received).min(300);
        if !read_exact(rx, &mut data[..len]) {
            break;
        }
        for &byte in &data[..len] {
            checksum_ok &= byte == next_byte(&mut state);
            crc = crc32_byte(crc, byte);
        }
        received += len;
    }
    let end_ok = eof(rx);
    close(rx);
    let done = verify_join(&join(writer), 0);
    let sent_crc = WRITE_CRC.load(Ordering::Acquire);
    let recv_crc = !crc;
    checksum_ok &= received == STREAM_BYTES && sent_crc == recv_crc;
    println!(
        "[METRIC] case=ipc_stage2.p2c bytes={} checksum_ok={} sender_crc32={:08x} receiver_crc32={:08x}",
        received, checksum_ok as u8, sent_crc, recv_crc
    );
    (done && checksum_ok && end_ok).then_some(()).ok_or("pipe_stream_data")
}

fn error_reader(arg: usize) -> ! {
    let fd = arg >> 1;
    if arg & 1 != 0 {
        exit(raw_syscall(READ, [fd, UNMAPPED, 1]) as i32);
    }
    let mut value = [0];
    let len = read(fd, &mut value);
    exit(if len == 1 && value == [B[0]] { 1 } else { 0 });
}

fn error_handoff(writes: bool) -> Check {
    let [rx, tx] = new_pipe()?;
    if writes && write(tx, &FILL) != CAPACITY as isize {
        close(rx);
        close(tx);
        return Err("pipe_fill");
    }
    let err = if writes { start_writer(tx, 16, BAD_BUFFER)? } else { spawn(error_reader, (rx << 1) | 1)? };
    let err_before = waiting(pid(), err);
    let good = if writes { start_writer(tx, 16, WRITER_B)? } else { spawn(error_reader, rx << 1)? };
    let good_before = waiting(pid(), good);

    let mut initial = [0; 16];
    let triggered = if writes {
        read_exact(rx, &mut initial) && initial == FILL[..16]
    } else {
        write(tx, &B[..1]) == 1
    };
    // Both completions must be observable before cleanup can create another wake.
    let err_done = join(err);
    let good_done = join(good);
    let bad_status = err_done.as_ref().map(|(code, _)| *code).unwrap_or(0);
    let path = if err_before.as_ref().is_some_and(is_blocked) { "handoff" } else { "early_reject" };
    let error_progress = err_before.as_ref().zip(err_done.as_ref()).is_some_and(|(before, (_, after))| {
        if path == "handoff" {
            after.wakeup_cnt > before.wakeup_cnt
        } else {
            before.exited == 1 && before.block_cnt == 0 && before.yield_cnt == 0
        }
    });
    let legal_progress = good_before.as_ref().zip(good_done.as_ref()).is_some_and(|(before, (code, after))| {
        is_blocked(before) && after.wakeup_cnt > before.wakeup_cnt && *code == if writes { 16 } else { 1 }
    });
    println!(
        "[TRACE] case=ipc_stage2.p2c event=progress op={} path={} bad_ret={} legal_completed={}",
        if writes { "write" } else { "read" }, path, bad_status, legal_progress as u8
    );

    let passed = triggered && bad_status == -1 && error_progress && legal_progress;
    if !passed {
        // The phase result is fixed. Closing the counterpart now lets a missed waiter unwind.
        close(if writes { rx } else { tx });
        if err_done.is_none() {
            let _ = join(err);
        }
        if good_done.is_none() {
            let _ = join(good);
        }
        close(if writes { tx } else { rx });
        return Err("peer_not_resumed");
    }

    close(tx);
    let data_ok = if writes {
        let mut final_data = [0; CAPACITY];
        read_exact(rx, &mut final_data) && final_data[..496] == FILL[..496] && final_data[496..] == B[..16]
    } else {
        true
    };
    let end_ok = eof(rx);
    close(rx);
    (data_ok && end_ok).then_some(()).ok_or("bad_buffer_consumed_data")
}

fn p2c() -> Check {
    let stream = wrap_and_stream();
    let read_handoff = error_handoff(false);
    let write_handoff = error_handoff(true);
    stream.and(read_handoff).and(write_handoff)
}

#[no_mangle]
fn main() -> i32 {
    let cases: [(&str, fn() -> Check); 3] = [("P2A", p2a), ("P2B", p2b), ("P2C", p2c)];
    let selector = case_selector();
    if !(b'0'..=b'3').contains(&selector) {
        println!("[FAIL] IPC_STAGE2 reason=bad_selector");
        return 1;
    }
    let mut ok = true;
    for (index, (name, case)) in cases.iter().enumerate() {
        if selector != b'0' && selector != b'1' + index as u8 {
            continue;
        }
        match case() {
            Ok(()) => println!("[PASS] IPC_STAGE2.{}", name),
            Err(reason) => {
                println!("[FAIL] IPC_STAGE2.{} reason={}", name, reason);
                ok = false;
            }
        }
    }
    if selector == b'0' {
        if ok {
            println!("[PASS] IPC_STAGE2");
        } else {
            println!("[FAIL] IPC_STAGE2 reason=subtest_failed");
        }
    }
    if ok { 0 } else { 1 }
}
