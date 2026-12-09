#![no_std]
#![no_main]

extern crate alloc;
#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use alloc::vec;
use eval_abi::{case_selector, get_time_us, raw_syscall};
use user_lib::{close, exit, fork, open, pipe, read, waitpid, write, yield_, OpenFlags};

const AT_FDCWD: usize = -100isize as usize;
const TRACE_D1D: usize = 2;
const RECORD_BYTES: usize = 28 * 512 + 15;
const RECORD_DIR: &str = "/d1c/a/b/c\0";
const CREATE: OpenFlags = OpenFlags::CREATE;

type Check = Result<(), &'static str>;

fn mkdir(path: &str) -> isize {
    raw_syscall(34, [AT_FDCWD, path.as_ptr() as usize, 0])
}

fn chdir(path: &str) -> isize {
    raw_syscall(49, [path.as_ptr() as usize, 0, 0])
}

fn require(condition: bool, reason: &'static str) -> Check {
    condition.then_some(()).ok_or(reason)
}

fn make_pipe() -> Result<[usize; 2], &'static str> {
    let mut fds = [0; 2];
    require(pipe(&mut fds) == 0, "pipe_setup")?;
    Ok(fds)
}

fn put_byte(path: &str, byte: u8) -> Check {
    let fd = open(path, CREATE | OpenFlags::WRONLY);
    require(fd >= 0, "sentinel_create")?;
    let count = write(fd as usize, &[byte]);
    let closed = close(fd as usize);
    require(count == 1 && closed == 0, "sentinel_write")
}

fn has_byte(path: &str, expected: u8) -> bool {
    let fd = open(path, OpenFlags::RDONLY);
    if fd < 0 {
        return false;
    }
    let fd = fd as usize;
    let mut byte = [0];
    let correct = read(fd, &mut byte) == 1 && byte[0] == expected && read(fd, &mut byte) == 0;
    close(fd) == 0 && correct
}

fn d1a() -> Check {
    let start = get_time_us();
    require(mkdir("/d1a\0") == 0, "mkdir_root")?;
    require(mkdir("/d1a/alpha\0") == 0, "mkdir_alpha")?;
    require(chdir("/d1a/alpha\0") == 0, "chdir_alpha")?;
    require(mkdir("deep\0") == 0, "relative_mkdir")?;
    put_byte("/probe\0", 0x11)?;
    put_byte("./deep/probe\0", 0x22)?;

    require(has_byte("./deep/../deep/probe\0", 0x22), "relative_path")?;
    require(has_byte("/d1a//alpha/deep/./probe\0", 0x22), "absolute_path")?;
    require(chdir("./deep/\0") == 0 && has_byte("./probe\0", 0x22), "trailing_slash")?;
    require(chdir("..\0") == 0 && has_byte("deep/probe\0", 0x22), "parent_path")?;
    require(chdir("/../../\0") == 0 && has_byte("probe\0", 0x11), "root_parent")?;
    require(chdir("/d1a/alpha/deep/\0") == 0, "chdir_deep")?;

    let [rx, tx] = make_pipe()?;
    let child = fork();
    if child == 0 {
        let _ = close(rx);
        if !has_byte("probe\0", 0x22) {
            exit(1);
        }
        if chdir("/..\0") != 0 || !has_byte("probe\0", 0x11) {
            exit(2);
        }
        if write(tx, &[1]) != 1 || close(tx) != 0 {
            exit(3);
        }
        exit(0);
    }
    let closed_tx = close(tx);
    if child < 0 {
        let _ = close(rx);
        return Err("fork_failed");
    }
    let mut done = [0];
    let count = read(rx, &mut done);
    let closed_rx = close(rx);
    let parent_cwd_ok = has_byte("probe\0", 0x22);
    let mut status = -1;
    require(waitpid(child as usize, &mut status) == child, "waitpid_child")?;
    match status {
        0 => (),
        1 => return Err("cwd_not_inherited"),
        2 => return Err("child_root_parent"),
        _ => return Err("child_exit"),
    }
    require(count == 1 && done == [1] && closed_tx == 0 && closed_rx == 0, "control_pipe")?;
    require(parent_cwd_ok, "parent_cwd_changed")?;

    println!(
        "[METRIC] case=fs_stage1.d1a path_ok=1 root_parent_ok=1 fork_cwd_ok=1 elapsed_us={}",
        get_time_us() - start
    );
    Ok(())
}

fn reject_open(path: &str, flags: OpenFlags, reason: &'static str) -> Check {
    let fd = open(path, flags);
    if fd >= 0 {
        let _ = close(fd as usize);
    }
    require(fd == -1, reason)
}

fn d1b() -> Check {
    const MAX_NAME: &str = "界界界界界界界界界\0";
    const LONG_NAME: &str = "海海海海海海海海海x\0";
    const LONG_PREFIX: &str = "海海海海海海海海海\0";

    let start = get_time_us();
    require(mkdir("/d1b\0") == 0 && chdir("/d1b\0") == 0, "fixture_d1b")?;
    require(mkdir("dupe\0") == 0, "fixture_dupe")?;
    put_byte("plain\0", 0x6d)?;

    require(mkdir(MAX_NAME) == 0, "max_name_rejected")?;
    require(chdir(MAX_NAME) == 0 && chdir("..\0") == 0, "max_name_lookup")?;
    require(chdir(LONG_PREFIX) == -1, "long_prefix_exists")?;
    require(mkdir(LONG_NAME) == -1, "overlong_name_accepted")?;
    require(chdir(LONG_PREFIX) == -1, "overlong_name_truncated")?;

    for path in ["\0", ".\0", "..\0", "dupe\0", "plain\0", "plain/leaf\0", "missing/leaf\0"] {
        require(mkdir(path) == -1, "invalid_mkdir_accepted")?;
    }
    reject_open("plain/leaf\0", CREATE | OpenFlags::WRONLY, "file_as_parent")?;
    reject_open("plain/\0", OpenFlags::RDONLY, "file_slash_accepted")?;

    for (path, reason) in [
        ("\0", "chdir_empty_accepted"),
        ("plain\0", "chdir_file_accepted"),
        ("plain/\0", "chdir_file_slash_accepted"),
        ("plain/.\0", "chdir_file_dot_accepted"),
        ("plain/..\0", "chdir_file_parent_accepted"),
        ("missing\0", "chdir_missing_accepted"),
    ] {
        require(chdir(path) == -1, reason)?;
        require(has_byte("plain\0", 0x6d), "cwd_or_sentinel_changed")?;
    }
    require(chdir("dupe/\0") == 0 && chdir("..\0") == 0, "directory_slash")?;
    require(has_byte("plain\0", 0x6d), "parent_lookup")?;

    println!(
        "[METRIC] case=fs_stage1.d1b max_name_bytes=27 overlong_rejected=1 file_slash_rejected=1 cwd_preserved=1 elapsed_us={}",
        get_time_us() - start
    );
    Ok(())
}

fn record_byte(seed: u32, offset: usize) -> u8 {
    ((seed as usize % 251 + 131 * offset + 17 * (offset / 512)) % 251) as u8
}

fn d1c_write(seed: u32) -> Check {
    for path in ["/d1c\0", "/d1c/a\0", "/d1c/a/b\0", RECORD_DIR] {
        require(mkdir(path) == 0, "mkdir_chain")?;
    }
    require(chdir(RECORD_DIR) == 0, "chdir_record_dir")?;
    for number in 1..=18 {
        let name = [b'f', b'0' + number / 10, b'0' + number % 10, 0];
        let path = core::str::from_utf8(&name).expect("ASCII file name");
        let fd = open(path, CREATE | OpenFlags::WRONLY);
        require(fd >= 0, "filler_create")?;
        require(close(fd as usize) == 0, "filler_close")?;
    }

    let fd = open("./record\0", CREATE | OpenFlags::WRONLY);
    require(fd >= 0, "record_create")?;
    let fd = fd as usize;
    let mut buffer = vec![0u8; 4096];
    let mut written = 0;
    let start = get_time_us();
    for len in [4096, 4096, 4096, RECORD_BYTES - 3 * 4096] {
        for (i, value) in buffer[..len].iter_mut().enumerate() {
            *value = record_byte(seed, written + i);
        }
        let count = write(fd, &buffer[..len]);
        if count != len as isize {
            let _ = close(fd);
            return Err("record_short_write");
        }
        written += len;
    }
    let elapsed = get_time_us() - start;
    require(close(fd) == 0, "record_close")?;
    println!(
        "[METRIC] case=fs_stage1.d1c phase=write seed={} bytes_written={} write_us={}",
        seed, written, elapsed
    );
    Ok(())
}

fn verify_record(path: &str, seed: u32) -> Check {
    let fd = open(path, OpenFlags::RDONLY);
    require(fd >= 0, "record_open")?;
    let fd = fd as usize;
    let mut buffer = [0u8; 1024];
    let mut offset = 0;
    let verified = (|| {
        while offset < RECORD_BYTES {
            let expected = buffer.len().min(RECORD_BYTES - offset);
            require(read(fd, &mut buffer) == expected as isize, "record_short_read")?;
            for (index, value) in buffer[..expected].iter().copied().enumerate() {
                if value != record_byte(seed, offset + index) {
                    println!("record mismatch offset={}", offset + index);
                    return Err("reboot_mismatch");
                }
            }
            offset += expected;
        }
        require(read(fd, &mut buffer[..1]) == 0, "record_eof")
    })();
    let closed = close(fd);
    verified?;
    require(closed == 0, "record_close")
}

fn d1c_read(seed: u32) -> Check {
    let start = get_time_us();
    verify_record("/d1c/a/b/c/record\0", seed)?;
    require(chdir(RECORD_DIR) == 0, "chdir_record_dir")?;
    verify_record("../c/record\0", seed)?;
    println!(
        "[METRIC] case=fs_stage1.d1c phase=read seed={} bytes_verified_per_open={} eof_ok=1 read_us={}",
        seed, RECORD_BYTES, get_time_us() - start
    );
    Ok(())
}

fn parallel<const N: usize>(jobs: [fn() -> i32; N]) -> Result<[i32; N], &'static str> {
    let [rx, tx] = make_pipe()?;
    let mut children = [0; N];
    let mut spawned = 0;
    for job in jobs {
        let pid = fork();
        if pid == 0 {
            let mut start = [0];
            if close(tx) != 0 || read(rx, &mut start) != 1 || close(rx) != 0 {
                exit(2);
            }
            exit(job());
        }
        if pid < 0 {
            break;
        }
        children[spawned] = pid;
        spawned += 1;
    }

    let closed_rx = close(rx);
    let released = spawned == N && write(tx, &[1; N]) == N as isize;
    let closed_tx = close(tx);
    let mut statuses = [-1; N];
    let mut joined = true;
    for (&pid, status) in children[..spawned].iter().zip(&mut statuses) {
        joined &= waitpid(pid as usize, status) == pid;
    }
    require(spawned == N, "fork_failed")?;
    require(closed_rx == 0 && released && closed_tx == 0, "control_pipe")?;
    require(joined, "waitpid_child")?;
    Ok(statuses)
}

fn directory_reader(path: &str) -> i32 {
    for _ in 0..8 {
        if chdir(path) != 0 {
            return 1;
        }
        yield_();
    }
    if has_byte("stamp\0", 0x57) { 0 } else { 1 }
}

fn race_writer() -> i32 {
    match mkdir("/d1d/base/race\0") {
        0 => 0,
        -1 => 1,
        _ => 2,
    }
}

fn d1d_load() -> Check {
    let statuses = parallel([
        || directory_reader("/d1d/base\0"),
        || directory_reader("/d1d/base/\0"),
        || if mkdir("/d1d/base/new\0") == 0 { 0 } else { 1 },
    ])?;
    require(statuses == [0; 3], "concurrent_directory_operations")?;

    let race = parallel([race_writer, race_writer])?;
    require(matches!(race, [0, 1] | [1, 0]), "mkdir_race_result")?;
    Ok(())
}

fn d1d() -> Check {
    require(mkdir("/d1d\0") == 0 && mkdir("/d1d/base\0") == 0, "fixture_d1d")?;
    put_byte("/d1d/base/stamp\0", 0x57)?;

    require(raw_syscall(411, [6, 6, TRACE_D1D]) == 0, "trace_start")?;
    let start = get_time_us();
    let workload = d1d_load();
    let elapsed = get_time_us() - start;
    let stopped = raw_syscall(411, [6, 7, 0]);
    workload?;
    require(stopped >= 0, "trace_stop")?;

    for path in ["/d1d/base/new/\0", "/d1d/base/race/\0"] {
        require(chdir(path) == 0, "mkdir_result_lookup")?;
        require(has_byte("../stamp\0", 0x57), "directory_inconsistent")?;
    }
    println!(
        "[METRIC] case=fs_stage1.d1d race_winners=1 data_ok=1 elapsed_us={}",
        elapsed
    );
    Ok(())
}

fn round_seed(args: &[&str]) -> Result<u32, &'static str> {
    args.get(1).map_or(Ok(37), |seed| seed.parse().map_err(|_| "invalid_seed"))
}

#[no_mangle]
fn main(_argc: usize, args: &[&str]) -> i32 {
    let (case, result) = match case_selector() {
        b'1' => ("FS_STAGE1.D1A", d1a()),
        b'2' => ("FS_STAGE1.D1B", d1b()),
        b'3' => ("FS_STAGE1.D1C", round_seed(args).and_then(d1c_write)),
        b'4' => ("FS_STAGE1.D1D", d1d()),
        b'5' => ("FS_STAGE1.D1C", round_seed(args).and_then(d1c_read)),
        _ => ("FS_STAGE1", Err("invalid_case")),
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
