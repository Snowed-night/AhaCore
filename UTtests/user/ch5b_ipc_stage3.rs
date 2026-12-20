#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

#[path = "../eval_abi.rs"]
mod eval_abi;

use core::mem::size_of;
use core::slice::{from_raw_parts, from_raw_parts_mut};
use eval_abi::{case_selector, ipc_read, raw_syscall, rd_time, MemCowStat, StoreDelta, StoreSamples};
use user_lib::{close, exit, fork, mmap, munmap, pipe, read, waitpid, write};

const P: usize = 4096;
const BASE: usize = 0x4300_0000;
const USER_END: usize = 1 << 38;
const SUITE: &str = "IPC_STAGE3";
static mut SAMPLES: StoreSamples = StoreSamples::new();

enum Failure {
    Other(&'static str),
    SharedCow(&'static str, StoreDelta),
    Payload(usize, usize),
}

impl From<&'static str> for Failure {
    fn from(reason: &'static str) -> Self {
        Self::Other(reason)
    }
}

type Check = Result<(), Failure>;

fn shm_map(start: usize, len: usize) -> isize {
    raw_syscall(480, [start, len, 0])
}

struct Mapping {
    start: usize,
    len: usize,
}

impl Mapping {
    fn new(start: usize, len: usize, shared: bool) -> Result<Self, Failure> {
        let ret = if shared { shm_map(start, len) } else { mmap(start, len, 3) };
        if ret != 0 {
            return Err("map_failed".into());
        }
        Ok(Self { start, len })
    }

    fn unmap(mut self) -> Check {
        let ret = munmap(self.start, self.len);
        self.len = 0;
        if ret != 0 {
            return Err("munmap_failed".into());
        }
        Ok(())
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        if self.len != 0 {
            munmap(self.start, self.len);
        }
    }
}

struct Fd(usize);

impl Drop for Fd {
    fn drop(&mut self) {
        close(self.0);
    }
}

fn endpoints() -> Result<[Fd; 2], Failure> {
    let mut fds = [0; 2];
    if pipe(&mut fds) != 0 {
        return Err("pipe_failed".into());
    }
    Ok([Fd(fds[0]), Fd(fds[1])])
}

fn send(fd: &Fd, token: u8) -> bool {
    write(fd.0, &[token]) == 1
}

fn receive(fd: &Fd) -> Option<u8> {
    let mut token = [0];
    (read(fd.0, &mut token) == 1).then_some(token[0])
}

fn eof(fd: &Fd) -> bool {
    read(fd.0, &mut [0]) == 0
}

fn reap(child: isize, status: &mut i32) -> bool {
    let ret = raw_syscall(260, [child as usize, status as *mut i32 as usize, 0]);
    if ret == -2 {
        // Reap even if a broken waitpid returns early so another subtest can run.
        waitpid(child as usize, status);
    }
    ret == child
}

fn memory() -> Result<MemCowStat, Failure> {
    let mut stat = MemCowStat::default();
    if raw_syscall(412, [0, &mut stat as *mut MemCowStat as usize, 0]) != 0 {
        return Err("mem_stat_failed".into());
    }
    Ok(stat)
}

fn store(address: usize, value: u8) -> Option<StoreDelta> {
    unsafe { (&mut *core::ptr::addr_of_mut!(SAMPLES)).store(address, value) }
}

fn byte(address: usize) -> u8 {
    unsafe { (address as *const u8).read_volatile() }
}

fn put(address: usize, value: u8) {
    unsafe { (address as *mut u8).write_volatile(value) }
}

fn pattern(page: usize, generation: u64) -> (u64, u64) {
    let first = generation ^ (page as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    (first, first.rotate_left(29) ^ 0x4f37_56a2_d922_1fc7)
}

fn stamp(start: usize, pages: usize, generation: u64) {
    for page in 0..pages {
        let address = start + page * P;
        let (first, last) = pattern(page, generation);
        unsafe {
            (address as *mut u64).write_volatile(first);
            ((address + P - 8) as *mut u64).write_volatile(last);
        }
    }
}

fn stamped(start: usize, pages: usize, generation: u64) -> bool {
    (0..pages).all(|page| {
        let address = start + page * P;
        let (first, last) = pattern(page, generation);
        unsafe {
            (address as *const u64).read_volatile() == first
                && ((address + P - 8) as *const u64).read_volatile() == last
        }
    })
}

struct Anchors(Mapping, Mapping);

impl Anchors {
    fn new() -> Result<Self, Failure> {
        let private = Mapping::new(BASE + P, P, false)?;
        let shared = Mapping::new(BASE + 3 * P, P, true)?;
        stamp(private.start, 1, 0x1357);
        stamp(shared.start, 1, 0x2468);
        Ok(Self(private, shared))
    }

    fn intact(&self) -> bool {
        stamped(self.0.start, 1, 0x1357) && stamped(self.1.start, 1, 0x2468)
    }
}

fn exercise_mapping(start: usize, len: usize) -> Check {
    let mapping = Mapping::new(start, len, true)?;
    let pages = len.div_ceil(P);
    stamp(start, pages, 0xabcdef);
    if !stamped(start, pages, 0xabcdef) {
        return Err("remap_payload".into());
    }
    mapping.unmap()
}

fn reject(label: &str, start: usize, len: usize) -> Check {
    let before = memory()?;
    let began = rd_time();
    let ret = shm_map(start, len);
    let elapsed_us = (rd_time() - began) / 10;
    let after = memory()?;
    let available = after.available_frames as i64 - before.available_frames as i64;
    let allocated = after.total_alloc_frames - before.total_alloc_frames;
    println!(
        "[TRACE] case=ipc_stage3.s3a event=precheck target={} ret={} avail_delta={} alloc_delta={} elapsed_us={}",
        label, ret, available, allocated, elapsed_us
    );
    if ret != -1 {
        return Err("invalid_mapping_accepted".into());
    }
    if available != 0 || allocated != 0 {
        return Err("precheck_allocated".into());
    }
    Ok(())
}

fn s3a_precheck() -> Check {
    let anchors = Anchors::new()?;
    exercise_mapping(USER_END - P, P)?;
    // An aligned start and a partial final page form a valid two-page mapping.
    exercise_mapping(BASE + 6 * P, P + 1)?;
    let invalid = [
        ("zero", BASE + 11 * P, 0),
        ("unaligned_start", BASE + 8 * P + 1, P),
        ("at_user_end", USER_END, P),
        ("cross_user_end", USER_END - P, 2 * P),
        ("kernel_address", 0xffff_ffff_ffff_e000, P),
        ("overflow", BASE, usize::MAX & !(P - 1)),
        ("overlap_private", BASE, 2 * P),
        ("overlap_shared", BASE + 2 * P, 2 * P),
    ];
    for (label, start, len) in invalid {
        reject(label, start, len)?;
        if !anchors.intact() {
            return Err("sentinel_corrupted".into());
        }
    }
    exercise_mapping(BASE, P)?;
    exercise_mapping(BASE + 2 * P, P)?;

    let available = memory()?.available_frames as usize;
    let request_pages = available.checked_add(1).ok_or("capacity_layout")?;
    let len = request_pages.checked_mul(P).ok_or("capacity_layout")?;
    let start = 0x5000_0000usize;
    if !start.checked_add(len).is_some_and(|end| end <= USER_END) {
        return Err("capacity_layout".into());
    }
    reject("capacity", start, len)?;
    exercise_mapping(start, P)?;
    println!(
        "[METRIC] case=ipc_stage3.s3a phase=precheck invalid_ok={} rounded_len_ok=1 oom_precheck_ret=-1 request_pages={} available_before={} oom_avail_delta=0 remap_ok=1",
        invalid.len(), request_pages, available
    );
    Ok(())
}

fn s3a_inject() -> Check {
    const START: usize = BASE + 4 * P;
    const LEN: usize = 3 * P;
    let anchors = Anchors::new()?;
    if raw_syscall(412, [2, START, LEN]) != 0 {
        return Err("injection_setup_failed".into());
    }
    let before = memory()?;
    let began = rd_time();
    let ret = shm_map(START, LEN);
    let elapsed_us = (rd_time() - began) / 10;
    let after = memory()?;
    let hits = raw_syscall(412, [3, 0, 0]);
    let available = after.available_frames as i64 - before.available_frames as i64;
    let allocated = after.total_alloc_frames - before.total_alloc_frames;
    let deallocated = after.total_dealloc_frames - before.total_dealloc_frames;
    let remap = if ret == -1 {
        exercise_mapping(START, LEN)
    } else {
        if ret == 0 {
            munmap(START, LEN);
        }
        Err("rollback_return".into())
    };
    println!(
        "[METRIC] case=ipc_stage3.s3a phase=injection ret={} inject_hits={} rollback_alloc={} rollback_dealloc={} rollback_avail_delta={} remap_ok={} elapsed_us={}",
        ret, hits, allocated, deallocated, available, remap.is_ok() as u8, elapsed_us
    );
    if hits != 1 {
        return Err("injection_not_hit".into());
    }
    if ret != -1 {
        return Err("rollback_return".into());
    }
    if available != 0 || allocated == 0 || allocated != deallocated {
        return Err("rollback_frame_leak".into());
    }
    if !anchors.intact() {
        return Err("sentinel_corrupted".into());
    }
    remap
}

#[repr(C)]
#[derive(Default)]
struct WriteReport {
    shared: StoreDelta,
    private: StoreDelta,
    values_ok: u64,
    samples_ok: u64,
}

const _: [(); 96] = [(); size_of::<WriteReport>()];

impl WriteReport {
    fn bytes(&self) -> &[u8] {
        // StoreDelta and the status fields consist entirely of initialized u64s.
        unsafe { from_raw_parts(self as *const Self as *const u8, size_of::<Self>()) }
    }

    fn bytes_mut(&mut self) -> &mut [u8] {
        unsafe { from_raw_parts_mut(self as *mut Self as *mut u8, size_of::<Self>()) }
    }
}

fn shared_writer(command: Fd, reply: Fd) -> ! {
    let initial_ok = byte(BASE) == 7 && byte(BASE + P) == 11;
    let mut control = [0];
    unsafe {
        (&mut *core::ptr::addr_of_mut!(SAMPLES)).prepare();
        core::ptr::write_volatile(control.as_mut_ptr(), 0);
    }
    if !send(&reply, 1) || read(command.0, &mut control) != 1 || control[0] != 2 {
        exit(1);
    }
    let observed_parent = byte(BASE) == 25 && byte(BASE + P) == 11;
    let shared = store(BASE, 33);
    let private = store(BASE + P, 99);
    let report = WriteReport {
        shared: shared.unwrap_or_default(),
        private: private.unwrap_or_default(),
        samples_ok: (shared.is_some() && private.is_some()) as u64,
        values_ok: (initial_ok && observed_parent && byte(BASE) == 33 && byte(BASE + P) == 99) as u64,
    };
    if write(reply.0, report.bytes()) != size_of::<WriteReport>() as isize
        || read(command.0, &mut control) != 0
    {
        exit(2);
    }
    drop(reply);
    exit(17);
}

fn s3b() -> Check {
    let shared = Mapping::new(BASE, P, true)?;
    let private = Mapping::new(BASE + P, P, false)?;
    put(BASE, 7);
    put(BASE + P, 11);
    let [command_in, command_out] = endpoints()?;
    let [reply_in, reply_out] = endpoints()?;
    let child = fork();
    if child < 0 {
        return Err("fork_failed".into());
    }
    if child == 0 {
        drop(command_out);
        drop(reply_in);
        shared_writer(command_in, reply_out);
    }
    drop(command_in);
    drop(reply_out);
    let ready = receive(&reply_in) == Some(1);
    let parent = ready.then(|| store(BASE, 25)).flatten();
    let mut report = WriteReport::default();
    let exchanged = ready
        && send(&command_out, 2)
        && read(reply_in.0, report.bytes_mut()) == size_of::<WriteReport>() as isize;
    let final_shared = byte(BASE);
    let final_private = byte(BASE + P);
    drop(command_out);
    let mut status = 0;
    let reaped = reap(child, &mut status);
    let reply_eof = eof(&reply_in);
    let unmapped_shared = shared.unmap();
    let unmapped_private = private.unmap();
    let parent_delta = parent.unwrap_or_default();
    println!(
        "[METRIC] case=ipc_stage3.s3b parent_shm_cow_delta={} parent_shm_alloc_delta={} parent_shm_elapsed_us={} child_shm_cow_delta={} child_shm_alloc_delta={} child_shm_elapsed_us={} child_private_cow_delta={} child_private_copy_delta={} child_private_reuse_delta={} child_private_alloc_delta={} child_private_elapsed_us={} parent_shared_final={} parent_private_final={}",
        parent_delta.cow, parent_delta.alloc, parent_delta.elapsed_us,
        report.shared.cow, report.shared.alloc, report.shared.elapsed_us,
        report.private.cow, report.private.copy, report.private.reuse, report.private.alloc,
        report.private.elapsed_us, final_shared, final_private
    );
    if parent.is_some_and(|delta| !delta.is_shared_write()) {
        return Err(Failure::SharedCow("parent", parent_delta));
    }
    if exchanged && !report.shared.is_shared_write() {
        return Err(Failure::SharedCow("child", report.shared));
    }
    if !exchanged || !reaped || status != 17 || !reply_eof {
        return Err("control_exchange".into());
    }
    if parent.is_none() || report.samples_ok != 1 {
        return Err("mem_stat_failed".into());
    }
    if !report.private.is_cow_copy() {
        return Err("private_write_cow".into());
    }
    if report.values_ok != 1 || final_shared != 33 || final_private != 11 {
        return Err("visibility_failed".into());
    }
    unmapped_shared.and(unmapped_private)
}

fn s3c() -> Check {
    const PAGES: usize = 8;
    const LEN: usize = PAGES * P;
    exercise_mapping(BASE, P)?;
    let mut status = 0;
    unsafe { core::ptr::write_volatile(&mut status, -1) };
    let a0 = memory()?.available_frames as i64;
    let started = rd_time();
    let shared = Mapping::new(BASE, LEN, true)?;
    stamp(BASE, PAGES, 0x11);
    let child = fork();
    if child < 0 {
        return Err("fork_failed".into());
    }
    if child == 0 {
        if !stamped(BASE, PAGES, 0x11) {
            exit(1);
        }
        stamp(BASE, PAGES, 0x22);
        let grandchild = fork();
        if grandchild < 0 {
            exit(2);
        }
        if grandchild == 0 {
            if !stamped(BASE, PAGES, 0x22) {
                exit(3);
            }
            stamp(BASE, PAGES, 0x33);
            exit(if shared.unmap().is_ok() { 32 } else { 4 });
        }
        let mut status = 0;
        if !reap(grandchild, &mut status) || status != 32 {
            exit(10 + status);
        }
        exit(if stamped(BASE, PAGES, 0x33) { 31 } else { 5 });
    }
    let reaped = reap(child, &mut status);
    let data_ok = stamped(BASE, PAGES, 0x33);
    let owned = memory()?.available_frames as i64;
    shared.unmap()?;
    let a1 = memory()?.available_frames as i64;
    println!(
        "[METRIC] case=ipc_stage3.s3c pages={} a0={} a_owned={} a1={} final_delta={} last_release_delta={} child_status={} elapsed_us={}",
        PAGES, a0, owned, a1, a1 - a0, a1 - owned, status, (rd_time() - started) / 10
    );
    if !reaped || status != 31 || !data_ok {
        return Err("inheritance_lifecycle".into());
    }
    if a1 - owned < PAGES as i64 || (a1 - a0).abs() > 3 {
        return Err("frame_watermark".into());
    }
    Ok(())
}

const DATA_PAGES: usize = 16;
const DATA_LEN: usize = DATA_PAGES * P;
const ROUNDS: u8 = 2;

fn payload(offset: usize, round: u8) -> u8 {
    let page = offset / P;
    let index = offset % P;
    let mut x = 0x43c2_91d7u32
        ^ (page as u32 + 1).wrapping_mul(0x9e37_79b9)
        ^ (index as u32 + 1).wrapping_mul(0x85eb_ca6b);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    (x as u8).wrapping_add(round.wrapping_mul(0x53))
}

fn data_reader(ready: Fd, ack: Fd) -> ! {
    let mut crcs = [0; ROUNDS as usize];
    for round in 1..=ROUNDS {
        if receive(&ready) != Some(round) {
            exit(2);
        }
        let mut crc = u32::MAX;
        for offset in 0..DATA_LEN {
            let value = byte(BASE + offset);
            if value != payload(offset, round) {
                send(&ack, 0xff);
                exit(100 + (round as usize * DATA_LEN + offset) as i32);
            }
            crc ^= value as u32;
            for _ in 0..8 {
                crc = (crc >> 1) ^ ((crc & 1).wrapping_neg() & 0xedb8_8320);
            }
        }
        crcs[round as usize - 1] = !crc;
        if !send(&ack, round) {
            exit(3);
        }
    }
    for round in 1..=ROUNDS {
        println!(
            "[TRACE] case=ipc_stage3.s3d round={} event=ack control_byte={} verified_bytes={} crc32={:08x}",
            round, round, DATA_LEN, crcs[round as usize - 1]
        );
    }
    exit(19);
}

fn s3d() -> Check {
    let shared = Mapping::new(BASE, DATA_LEN, true)?;
    let [ready_in, ready_out] = endpoints()?;
    let [ack_in, ack_out] = endpoints()?;
    let before = ipc_read().ok_or("ipc_stat_failed")?;
    let started = rd_time();
    let child = fork();
    if child < 0 {
        return Err("fork_failed".into());
    }
    if child == 0 {
        drop(ready_out);
        drop(ack_in);
        data_reader(ready_in, ack_out);
    }
    drop(ready_in);
    drop(ack_out);
    let mut verified = 0;
    for round in 1..=ROUNDS {
        for offset in 0..DATA_LEN {
            put(BASE + offset, payload(offset, round));
        }
        if !send(&ready_out, round) || receive(&ack_in) != Some(round) {
            break;
        }
        verified += 1;
    }
    let after = ipc_read();
    let elapsed_us = (rd_time() - started) / 10;
    drop(ready_out);
    drop(ack_in);
    let mut status = 0;
    let reaped = reap(child, &mut status);
    let unmapped = shared.unmap();
    let after = after.ok_or("ipc_stat_failed")?;
    let counts = [
        after.pipe_read_calls - before.pipe_read_calls,
        after.pipe_write_calls - before.pipe_write_calls,
        after.pipe_read_bytes - before.pipe_read_bytes,
        after.pipe_write_bytes - before.pipe_write_bytes,
    ];
    println!(
        "[METRIC] case=ipc_stage3.s3d pages={} rounds={} data_bytes={} pipe_read_calls={} pipe_write_calls={} pipe_read_bytes={} pipe_write_bytes={} elapsed_us={}",
        DATA_PAGES, verified, verified * DATA_LEN, counts[0], counts[1], counts[2], counts[3], elapsed_us
    );
    if status >= 100 {
        let mismatch = (status - 100) as usize;
        return Err(Failure::Payload(mismatch / DATA_LEN, mismatch % DATA_LEN));
    }
    if !reaped || status != 19 || verified != ROUNDS as usize {
        return Err("control_exchange".into());
    }
    if counts != [4; 4] {
        return Err("control_pipe_count".into());
    }
    unmapped
}

fn report(case: &str, result: Check) -> bool {
    match result {
        Ok(()) => {
            println!("[PASS] {}.{}", SUITE, case);
            true
        }
        Err(Failure::Other(reason)) => {
            println!("[FAIL] {}.{} reason={}", SUITE, case, reason);
            false
        }
        Err(Failure::SharedCow(actor, delta)) => {
            println!(
                "[FAIL] {}.{} reason=shared_write_cow actor={} cow_delta={} alloc_delta={}",
                SUITE, case, actor, delta.cow, delta.alloc
            );
            false
        }
        Err(Failure::Payload(round, offset)) => {
            println!("[FAIL] {}.{} reason=payload_mismatch round={} offset={}", SUITE, case, round, offset);
            false
        }
    }
}

#[no_mangle]
fn main() -> i32 {
    let selection = case_selector();
    if selection == b'5' {
        return (!report("S3A", s3a_inject())) as i32;
    }
    let cases: [(&str, fn() -> Check); 4] = [
        ("S3A", s3a_precheck), ("S3B", s3b), ("S3C", s3c), ("S3D", s3d),
    ];
    let mut passed = true;
    for (index, &(name, run)) in cases.iter().enumerate() {
        if selection == b'0' || selection == b'1' + index as u8 {
            passed &= report(name, run());
        }
    }
    if selection == b'0' {
        if passed {
            println!("[PASS] {}", SUITE);
        } else {
            println!("[FAIL] {} reason=subtest_failed", SUITE);
        }
    } else if !(b'1'..=b'4').contains(&selection) {
        println!("[FAIL] {} reason=invalid_selection", SUITE);
        return 1;
    }
    (!passed) as i32
}
