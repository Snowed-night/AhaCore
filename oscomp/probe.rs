//! 在来宾中验证兼容接口与真实副作用。独立编译，不放入国赛命令清单。
#![no_std]
#![no_main]

use core::arch::asm;

fn call(n: usize, args: &[usize]) -> isize {
    let mut a = [0usize; 6];
    a[..args.len()].copy_from_slice(args);
    let mut ret = a[0];
    unsafe {
        asm!("ecall", in("a7") n, inlateout("a0") ret, in("a1") a[1], in("a2") a[2],
             in("a3") a[3], in("a4") a[4], in("a5") a[5], options(nostack));
    }
    ret as isize
}

fn log(s: &str) {
    call(64, &[1, s.as_ptr() as usize, s.len()]);
}

fn leave(code: usize) -> ! {
    call(93, &[code]);
    loop {
        core::hint::spin_loop()
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    log("probe panicked\n");
    leave(99);
}

macro_rules! check {
    ($cond:expr) => {
        if !$cond {
            log(concat!("FAIL ", line!(), " ", stringify!($cond), "\n"));
            leave(1);
        }
    };
}

const CWD: usize = -100isize as usize;
const KEEP: usize = usize::MAX;
fn path(s: &[u8]) -> usize {
    s.as_ptr() as usize
}

fn wait(pid: isize) -> i32 {
    let mut status = 0i32;
    check!(pid > 0 && call(260, &[pid as usize, &mut status as *mut _ as usize, 0, 0]) == pid);
    status
}

fn clocks() {
    let mut t = [0usize; 2];
    let p = t.as_mut_ptr() as usize;
    let read = |id| {
        check!(call(113, &[id, p]) == 0);
        unsafe {
            *(p as *const usize) as u128 * 1_000_000_000 + *((p as *const usize).add(1)) as u128
        }
    };
    for (src, alarm) in [(0, 8), (7, 9)] {
        let (a, b, c) = (read(src), read(alarm), read(src));
        check!(a <= b && b <= c);
        check!(call(114, &[alarm, p]) == 0 && t[0] == 0 && t[1] > 0);
        check!(call(114, &[alarm, 0]) == 0 && call(114, &[alarm, 1]) == -14);
        check!(call(115, &[alarm, 0, p, 0]) == -95);
    }
    check!(call(114, &[KEEP, p]) == -22);
    log("PASS clock sources, resolution and rejection\n");
}

fn limits() {
    let mut old = [0usize; 2];
    let out = old.as_mut_ptr() as usize;
    check!(call(163, &[9, out]) == 0);
    let init = old;
    check!(init[0] >= 8 * 1024 * 1024);
    let base = call(222, &[0, 4096, 3, 0x22, KEEP, 0]);
    check!(base > 0);
    let addr = base as usize;
    let brk = call(214, &[0]);
    check!(brk > 0);
    let small = [4096usize, init[1]];
    check!(call(261, &[0, 9, small.as_ptr() as usize, out]) == 0 && old == init);
    check!(call(222, &[0, 4096, 3, 0x22, KEEP, 0]) == -12);
    check!(call(216, &[addr, 4096, 8192, 1]) == -12);
    check!(call(214, &[brk as usize + 4096]) == brk);
    check!(call(222, &[addr, 4096, 3, 0x32, KEEP, 0]) == base);
    unsafe { (addr as *mut u8).write_volatile(42) }
    let pid = call(220, &[17]);
    if pid == 0 {
        check!(call(163, &[9, out]) == 0 && old == small);
        check!(call(164, &[9, init.as_ptr() as usize]) == 0);
        check!(call(222, &[0, 4096, 3, 0x22, KEEP, 0]) > 0);
        leave(0);
    }
    check!(wait(pid) == 0);
    check!(call(163, &[9, out]) == 0 && old == small);
    check!(unsafe { (addr as *const u8).read_volatile() } == 42);
    check!(call(215, &[addr, 4096]) == 0);
    check!(call(164, &[9, init.as_ptr() as usize]) == 0);
    log("PASS address space limit, fork, mmap, mremap and brk\n");
}

fn identity() {
    let dir = path(b"private\0");
    let name = path(b"private/file\0");
    check!(call(34, &[CWD, dir, 0o700]) == 0);
    let fd = call(56, &[CWD, name, 0o302, 0o600]);
    check!(fd >= 0);
    check!(call(57, &[fd as usize]) == 0);
    check!(call(147, &[KEEP, 65534, KEEP]) == 0);
    check!(call(175, &[]) == 65534 && call(174, &[]) == 0);
    check!(call(56, &[CWD, name, 0]) == -13);
    check!(call(147, &[KEEP, 0, KEEP]) == 0);
    let pid = call(220, &[17]);
    if pid == 0 {
        check!(call(144, &[65534]) == 0 && call(146, &[65534]) == 0);
        check!(call(176, &[]) == 65534 && call(174, &[]) == 65534);
        check!(call(146, &[0]) == -1);
        leave(0);
    }
    check!(wait(pid) == 0 && call(175, &[]) == 0);
    log("PASS directory search, effective ID and privilege drop\n");
}

fn sparse() {
    let fd = call(56, &[CWD, path(b"sparse\0"), 0o302, 0o600]);
    check!(fd >= 0);
    let fd = fd as usize;
    let end = 64 * 1024 * 1024;
    check!(call(62, &[fd, end, 0]) == end as isize);
    check!(call(64, &[fd, path(b"x"), 1]) == 1);
    check!(call(62, &[fd, 0, 3]) == end as isize);
    check!(call(62, &[fd, 0, 4]) == 0);
    let mut bytes = [0xffu8; 2];
    check!(call(67, &[fd, bytes.as_mut_ptr() as usize, 2, end - 1]) == 2 && bytes == [0, b'x']);
    check!(call(46, &[fd, 0]) == 0 && call(62, &[fd, 0, 3]) == -6);
    check!(call(57, &[fd]) == 0);
    log("PASS sparse 64 MiB boundary, hole read and truncate\n");
}

// 在子进程栈上留一个可辨认的值，校验转储中的 PT_LOAD 确实对应用户页。
#[inline(never)]
fn terminate(sig: usize) -> ! {
    let mut sentinel = 0u64;
    unsafe { core::ptr::write_volatile(&mut sentinel, 0x9ae4fc0719a3b283) };
    call(129, &[call(172, &[]) as usize, sig]);
    unsafe {
        core::ptr::read_volatile(&sentinel);
    }
    leave(3)
}

fn word(d: &[u8], off: usize) -> usize {
    usize::from_le_bytes(d[off..off + 8].try_into().unwrap())
}

#[inline(never)]
fn read_core(pid: isize) {
    let fd = call(56, &[CWD, path(b"core\0"), 0]);
    check!(fd >= 0);
    let mut d = [0u8; 4097];
    let n = call(63, &[fd as usize, d.as_mut_ptr() as usize, d.len()]);
    check!((840..=4096).contains(&n));
    check!(&d[..6] == b"\x7fELF\x02\x01" && d[16..20] == [4, 0, 243, 0]);
    let ph = word(&d, 32);
    check!(word(&d, ph) as u32 == 4);
    let note = word(&d, ph + 8);
    check!(word(&d, note + 8) as u32 == 1 && &d[note + 12..note + 16] == b"CORE");
    let desc = note + 20;
    check!(word(&d, desc + 32) as i32 == pid as i32 && word(&d, desc + 12) as u16 == 6);
    let sp = word(&d, desc + 128);
    let mut found = false;
    for i in 1..u16::from_le_bytes([d[56], d[57]]) as usize {
        let h = ph + i * 56;
        let (offset, addr, len) = (word(&d, h + 8), word(&d, h + 16), word(&d, h + 32));
        check!(offset + len <= n as usize);
        if (addr..addr + len).contains(&sp) && word(&d, h) as u32 == 1 {
            found = d[offset..offset + len]
                .windows(8)
                .any(|s| s == 0x9ae4fc0719a3b283u64.to_le_bytes());
        }
    }
    check!(found && call(57, &[fd as usize]) == 0);
}

fn dumps() {
    for (cap, sig, denied) in [
        (0, 6, false),
        (4095, 6, false),
        (4096, 15, false),
        (4096, 6, true),
        (4096, 6, false),
    ] {
        let pid = call(220, &[17]);
        if pid == 0 {
            let limit = [cap, KEEP];
            check!(call(261, &[0, 4, limit.as_ptr() as usize, 0]) == 0);
            if denied {
                check!(call(147, &[KEEP, 65534, KEEP]) == 0);
            }
            terminate(sig);
        }
        let status = wait(pid);
        if cap == 4096 && sig == 6 && !denied {
            check!(status == 134);
            read_core(pid);
            check!(call(35, &[CWD, path(b"core\0"), 0]) == 0);
        } else {
            check!(status == sig as i32 && call(56, &[CWD, path(b"core\0"), 0]) == -2);
        }
    }
    log("PASS ELF core, register and stack contents, rlimit, permissions, wait status\n");
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    clocks();
    identity();
    sparse();
    dumps();
    limits();
    leave(0)
}
