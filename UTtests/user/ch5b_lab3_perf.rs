#![no_std]
#![no_main]

extern crate alloc;
#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use alloc::vec;
use eval_abi::{case_selector, fs_metrics, get_time_us, raw_syscall, thread_stat};
use user_lib::{close, exit, fork, open, pipe, read, sleep_blocking, waitpid, write, OpenFlags};

const BLOCK_SIZE: usize = 512;
const BULK_CHUNK: usize = 4096;
const BULK_CALLS: usize = 16;
const AT_FDCWD: usize = -100isize as usize;

type Check = Result<(), &'static str>;

fn require(condition: bool, reason: &'static str) -> Check {
    condition.then_some(()).ok_or(reason)
}

fn fd(path: &str, flags: OpenFlags) -> Result<usize, &'static str> {
    let result = open(path, flags);
    (result >= 0).then_some(result as usize).ok_or("open_failed")
}

fn mkdir(path: &str) -> isize {
    raw_syscall(34, [AT_FDCWD, path.as_ptr() as usize, 0])
}

fn chdir(path: &str) -> isize {
    raw_syscall(49, [path.as_ptr() as usize, 0, 0])
}

fn trace_begin(case: usize) -> Check {
    require(raw_syscall(411, [6, 6, case]) == 0, "trace_start")
}

fn trace_end() -> Check {
    require(raw_syscall(411, [6, 7, 0]) >= 0, "trace_stop")
}

fn create_file(path: &str, bytes: &[u8]) -> Check {
    let fd = fd(path, OpenFlags::CREATE | OpenFlags::WRONLY)?;
    let count = write(fd, bytes);
    let closed = close(fd);
    require(count == bytes.len() as isize && closed == 0, "fixture_write")
}

fn read_marker(path: &str, expected: u8) -> Check {
    let fd = fd(path, OpenFlags::RDONLY)?;
    let mut byte = [0];
    let count = read(fd, &mut byte);
    let closed = close(fd);
    require(count == 1 && byte[0] == expected && closed == 0, "lookup_depth_mismatch")
}

fn lookup_depth() -> Check {
    for path in [
        "/d\0", "/d/d\0", "/d/d/d\0", "/d/d/d/d\0", "/d/d/d/d/d\0",
        "/d/d/d/d/d/d\0", "/d/d/d/d/d/d/d\0", "/d/d/d/d/d/d/d/d\0",
    ] {
        require(mkdir(path) == 0, "fixture_mkdir")?;
    }
    let cases = [
        (1, "/d/mark\0", 0x41),
        (4, "/d/d/d/d/mark\0", 0x44),
        (8, "/d/d/d/d/d/d/d/d/mark\0", 0x48),
    ];
    for (_, path, marker) in cases {
        create_file(path, &[marker])?;
    }

    for (depth, path, marker) in cases {
        require(chdir("/\0") == 0, "fixture_chdir")?;
        let before = fs_metrics().ok_or("fs_metrics_read")?;
        let start = get_time_us();
        for variant in [path, &path[1..]] {
            for _ in 0..16 {
                read_marker(variant, marker)?;
            }
        }
        let elapsed = get_time_us() - start;
        let after = fs_metrics().ok_or("fs_metrics_read")?;
        let opens = after.fs_open_cnt - before.fs_open_cnt;
        require(opens == 32, "lookup_open_count")?;
        println!(
            "[METRIC] case=perf.c_lookup engine=qemu depth={} opens={} dev_read_blocks={} elapsed_us={} data_ok=1",
            depth, opens, after.dev_read_blocks - before.dev_read_blocks, elapsed
        );
    }
    Ok(())
}

fn round_seed(args: &[&str]) -> Result<u32, &'static str> {
    args.get(1).map_or(Ok(37), |seed| seed.parse().map_err(|_| "invalid_seed"))
}

fn bulk_byte(seed: u32, offset: usize) -> u8 {
    (seed as usize + 131 * offset + 17 * (offset / BLOCK_SIZE)) as u8
}

fn bulk(seed: u32, writing: bool) -> Check {
    let mode = if writing { OpenFlags::WRONLY } else { OpenFlags::RDONLY };
    let file = fd("/blob\0", mode)?;
    let mut buffer = vec![0u8; BULK_CHUNK];
    let before = fs_metrics().ok_or("fs_metrics_read")?;
    trace_begin(8)?;
    let mut elapsed = 0;
    let result: Check = (|| {
        for call in 0..BULK_CALLS {
            let offset = call * BULK_CHUNK;
            if writing {
                for (i, value) in buffer.iter_mut().enumerate() {
                    *value = bulk_byte(seed, offset + i);
                }
            }
            let start = get_time_us();
            let count = if writing { write(file, &buffer) } else { read(file, &mut buffer) };
            elapsed += get_time_us() - start;
            require(count == BULK_CHUNK as isize, "bulk_short_io")?;
            if !writing {
                require(
                    buffer.iter().enumerate().all(|(i, &value)| value == bulk_byte(seed, offset + i)),
                    "bulk_payload_mismatch",
                )?;
            }
        }
        Ok(())
    })();
    let after = fs_metrics();
    let stopped = trace_end();
    let eof = if writing { 0 } else { read(file, &mut [0]) };
    let closed = close(file);

    result?;
    stopped?;
    require(eof == 0 && closed == 0, "bulk_eof_or_close")?;
    let after = after.ok_or("fs_metrics_read")?;
    let mib_s = (BULK_CALLS * BULK_CHUNK) as f64 * 1_000_000.0 / (1_048_576.0 * elapsed.max(1) as f64);
    println!(
        "[METRIC] case=perf.c_bulk engine=qemu path={} seed={} bytes={} calls={} dev_read_blocks={} dev_write_blocks={} dev_flushes={} elapsed_us={} mib_s={:.6} data_ok=1",
        if writing { "write" } else { "restart_read" }, seed, BULK_CALLS * BULK_CHUNK, BULK_CALLS,
        after.dev_read_blocks - before.dev_read_blocks, after.dev_write_blocks - before.dev_write_blocks,
        after.dev_flushes - before.dev_flushes, elapsed, mib_s
    );
    Ok(())
}

fn read_ahead(reopen: bool) -> Check {
    let first = fd("/record\0", OpenFlags::RDONLY)?;
    let files = if reopen {
        [first, fd("/record\0", OpenFlags::RDONLY)?, fd("/record\0", OpenFlags::RDONLY)?]
    } else {
        [first; 3]
    };
    let mut buffer = [0; BLOCK_SIZE];
    let mut dev_reads = [0; 4];
    let mut previous = fs_metrics().ok_or("fs_metrics_read")?.dev_read_blocks;
    trace_begin(if reopen { 10 } else { 3 })?;
    let start = get_time_us();
    let result: Check = (|| {
        for (index, file) in files.iter().copied().enumerate() {
            let count = read(file, &mut buffer);
            let now = fs_metrics().ok_or("fs_metrics_read")?.dev_read_blocks;
            dev_reads[index] = now - previous;
            previous = now;
            require(count == BLOCK_SIZE as isize, "read_ahead_short_read")?;
            let block = if reopen { 0 } else { index };
            require(
                buffer.iter().enumerate().all(|(i, &byte)| byte == (0x44 + block + 23 * i) as u8),
                "read_ahead_data_mismatch",
            )?;
        }
        if !reopen {
            let eof = read(first, &mut [0]);
            dev_reads[3] = fs_metrics().ok_or("fs_metrics_read")?.dev_read_blocks - previous;
            require(eof == 0, "read_ahead_eof")?;
        }
        Ok(())
    })();
    let elapsed = get_time_us() - start;
    let stopped = trace_end();
    let mut closed = close(first) == 0;
    if reopen {
        for &file in &files[1..] {
            closed &= close(file) == 0;
        }
    }

    result?;
    stopped?;
    require(closed, "read_ahead_close")?;
    println!(
        "[METRIC] case={} path={} read1_blocks={} read2_blocks={} read3_blocks={} eof_blocks={} elapsed_us={} data_ok=1",
        if reopen { "perf.d_ra" } else { "ext4.e2" },
        if reopen { "separate_open" } else { "readahead" },
        dev_reads[0], dev_reads[1], dev_reads[2], dev_reads[3], elapsed
    );
    Ok(())
}

fn live_file() -> Check {
    use user_lib::{link, unlink};

    const SOURCE: &str = "/data/source\0";
    const ALIAS: &str = "/data/alias\0";
    const SOFT: &str = "/data/by-name\0";

    require(mkdir("/data\0") == 0, "fixture_mkdir")?;
    let source = fd(SOURCE, OpenFlags::CREATE | OpenFlags::RDWR)?;
    require(link(SOURCE, ALIAS) == 0, "hard_link")?;
    require(
        raw_syscall(36, ["source\0".as_ptr() as usize, AT_FDCWD, SOFT.as_ptr() as usize]) == 0,
        "symbolic_link",
    )?;
    let soft = fd(SOFT, OpenFlags::RDWR)?;
    let alias = fd(ALIAS, OpenFlags::WRONLY)?;
    let count = write(alias, b"shared");
    let closed = close(alias);
    require(count == 6 && closed == 0, "alias_write")?;
    require(unlink(SOURCE) == 0, "unlink_source")?;
    let dangling = open(SOFT, OpenFlags::RDONLY);
    if dangling >= 0 {
        let _ = close(dangling as usize);
    }
    require(dangling == -1, "dangling_symlink_opened")?;
    require(unlink(SOFT) == 0 && unlink(ALIAS) == 0, "unlink_remaining")?;

    let mut shared = [0; 6];
    require(read(soft, &mut shared) == 6 && &shared == b"shared", "pinned_inode_reclaimed")?;
    require(write(soft, b"!") == 1, "unlinked_fd_write")?;
    let mut appended = [0; 7];
    require(
        read(source, &mut appended) == 7 && &appended == b"shared!" && read(source, &mut [0]) == 0,
        "unlinked_fd_readback",
    )?;
    let closed_soft = close(soft);
    let closed_source = close(source);
    require(closed_soft == 0 && closed_source == 0, "unlinked_fd_close")?;
    println!("[METRIC] case=ext4.e1 hard_shared=1 live_fd_bytes=7 data_ok=1");
    Ok(())
}

const LEFT: &str = "/left\0";
const RIGHT: &str = "/right\0";
const LEFT_DATA: &[u8] = b"left";
const RIGHT_DATA: &[u8] = b"right";

fn make_pipe() -> Result<[usize; 2], &'static str> {
    let mut fds = [0; 2];
    require(pipe(&mut fds) == 0, "pipe_setup")?;
    Ok(fds)
}

fn group_child(left: usize, ready: [usize; 2], gate: [usize; 2]) -> ! {
    if close(left) != 0 || close(ready[0]) != 0 || close(gate[1]) != 0 {
        exit(2);
    }
    let right = match fd(RIGHT, OpenFlags::WRONLY) {
        Ok(file) => file,
        Err(_) => exit(2),
    };
    let mut token = [0];
    if write(ready[1], &[1]) != 1 || read(gate[0], &mut token) != 1 || token != [1] {
        exit(2);
    }
    let success = write(right, RIGHT_DATA) == RIGHT_DATA.len() as isize;
    let reported = write(ready[1], &[u8::from(success)]) == 1;
    // The parent closes the gate after its end snapshot.
    let finished = read(gate[0], &mut token) == 0;
    let closed_file = close(right);
    let closed_ready = close(ready[1]);
    let closed_gate = close(gate[0]);
    exit(if success && reported && finished && closed_file == 0 && closed_ready == 0 && closed_gate == 0 {
        0
    } else {
        1
    });
}

fn wait_for_gate(child: usize) -> Check {
    let start = get_time_us();
    loop {
        if let Some(stat) = thread_stat(child, 0) {
            if stat.block_cnt > stat.wakeup_cnt && stat.exited == 0 {
                return Ok(());
            }
        }
        if get_time_us() - start >= 1_000_000 {
            return Err("writer_not_waiting");
        }
        sleep_blocking(1);
    }
}

fn verify_group_files() -> Check {
    for (path, prefix) in [(LEFT, LEFT_DATA), (RIGHT, RIGHT_DATA)] {
        let file = fd(path, OpenFlags::RDONLY)?;
        let mut bytes = [0; BLOCK_SIZE];
        let count = read(file, &mut bytes);
        let eof = read(file, &mut [0]);
        let closed = close(file);
        require(count == BLOCK_SIZE as isize && eof == 0 && closed == 0, "group_file_length")?;
        require(
            bytes.starts_with(prefix) && bytes[prefix.len()..].iter().all(|&byte| byte == 0),
            "group_data_mismatch",
        )?;
    }
    Ok(())
}

fn group_write(concurrent: bool) -> Check {
    let left = fd(LEFT, OpenFlags::WRONLY)?;
    let ready = make_pipe()?;
    let gate = make_pipe()?;
    let child = fork();
    if child == 0 {
        group_child(left, ready, gate);
    }
    require(child > 0, "fork_failed")?;
    let closed_ready = close(ready[1]);
    let closed_gate = close(gate[0]);
    let mut token = [0];
    let report = (|| {
        require(closed_ready == 0 && closed_gate == 0, "control_pipe")?;
        require(read(ready[0], &mut token) == 1 && token == [1], "writer_not_ready")?;
        wait_for_gate(child as usize)?;

        let before = fs_metrics().ok_or("fs_metrics_read")?;
        trace_begin(4)?;
        let start = get_time_us();
        let writes: Check = (|| {
            if concurrent {
                require(write(gate[1], &[1]) == 1, "writer_release")?;
            }
            require(write(left, LEFT_DATA) == LEFT_DATA.len() as isize, "left_short_write")?;
            if !concurrent {
                require(write(gate[1], &[1]) == 1, "writer_release")?;
            }
            require(read(ready[0], &mut token) == 1 && token == [1], "right_short_write")
        })();
        let elapsed = get_time_us() - start;
        let after = fs_metrics();
        let stopped = trace_end();
        writes?;
        stopped?;
        let after = after.ok_or("fs_metrics_read")?;
        Ok::<_, &'static str>((before, after, elapsed))
    })();
    let closed_gate = close(gate[1]);
    let closed_ready = close(ready[0]);
    let closed_file = close(left);
    let mut status = -1;
    let waited = waitpid(child as usize, &mut status);

    let (before, after, elapsed) = report?;
    require(waited == child && status == 0, "group_child_exit")?;
    require(closed_gate == 0 && closed_ready == 0 && closed_file == 0, "group_close")?;
    verify_group_files()?;
    println!(
        "[METRIC] case=ext4.e3 phase={} writes=2 dev_write_blocks={} dev_flushes={} journal_header_writes={} journal_data_writes={} data_area_writes={} elapsed_us={} data_ok=1",
        if concurrent { "concurrent" } else { "serial" },
        after.dev_write_blocks - before.dev_write_blocks, after.dev_flushes - before.dev_flushes,
        after.journal_header_writes - before.journal_header_writes,
        after.journal_data_writes - before.journal_data_writes,
        after.data_area_writes - before.data_area_writes, elapsed
    );
    Ok(())
}

fn group_read() -> Check {
    let start = get_time_us();
    verify_group_files()?;
    println!(
        "[METRIC] case=ext4.e3 phase=read bytes_verified={} read_us={} data_ok=1",
        2 * BLOCK_SIZE, get_time_us() - start
    );
    Ok(())
}

#[no_mangle]
fn main(_argc: usize, args: &[&str]) -> i32 {
    let (label, result) = match case_selector() {
        b'1' => ("LAB3_PERF.P3", lookup_depth()),
        b'2' => ("LAB3_PERF.P4", round_seed(args).and_then(|seed| bulk(seed, true))),
        b'3' => ("LAB3_PERF.P4", round_seed(args).and_then(|seed| bulk(seed, false))),
        b'4' => ("EXT4.E2", read_ahead(false)),
        b'5' => ("EXT4.E3", group_write(true)),
        b'6' => ("EXT4.E3", group_write(false)),
        b'7' => ("EXT4.E3", group_read()),
        b'8' => ("EXT4.E1", live_file()),
        b'9' => ("EXT4.E2", read_ahead(true)),
        _ => ("LAB3_PERF", Err("invalid_case")),
    };
    match result {
        Ok(()) => {
            println!("[PASS] {}", label);
            0
        }
        Err(reason) => {
            println!("[FAIL] {} reason={}", label, reason);
            1
        }
    }
}
