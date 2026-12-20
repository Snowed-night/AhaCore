#![no_std]
#![no_main]

//! 验证继承共享页、管道EOF及线程退出后的描述符释放。
#[macro_use]
extern crate user_lib;

use core::sync::atomic::{AtomicBool, Ordering};
use user_lib::{close, exit, fork, mmap, munmap, pipe, read, sleep_blocking, thread_create, waitpid, write, yield_};

const SHARED: usize = 0x4300_0000;
const PRIVATE: usize = SHARED + 4096;
static READER_ENTERED: AtomicBool = AtomicBool::new(false);

fn byte(addr: usize) -> u8 { unsafe { (addr as *const u8).read_volatile() } }
fn put(addr: usize, value: u8) { unsafe { (addr as *mut u8).write_volatile(value) } }

fn blocked_reader(fd: usize) -> ! {
    READER_ENTERED.store(true, Ordering::Release);
    let mut byte = [0];
    let _ = read(fd, &mut byte);
    exit(0);
}

#[no_mangle]
fn main() -> i32 {
    let result: isize;
    unsafe {
        core::arch::asm!("ecall", inlateout("a0") SHARED => result, in("a1") 4096usize, in("a7") 480usize);
    }
    assert_eq!(result, 0);
    assert_eq!(mmap(PRIVATE, 4096, 3), 0);
    put(PRIVATE, 11);
    let mut message = [0; 2];
    let mut reply = [0; 2];
    assert_eq!(pipe(&mut message), 0);
    assert_eq!(pipe(&mut reply), 0);
    let child = fork();
    assert!(child >= 0);
    if child == 0 {
        close(message[1]);
        close(reply[0]);
        let mut control = [0; 1];
        assert_eq!(read(message[0], &mut control), 1);
        assert_eq!(byte(SHARED), 25);
        assert_eq!(byte(PRIVATE), 11);
        put(SHARED, 33);
        put(PRIVATE, 99);
        assert_eq!(write(reply[1], &[1]), 1);
        assert_eq!(read(message[0], &mut control), 0);
        let mut private_pipe = [0; 2];
        assert_eq!(pipe(&mut private_pipe), 0);
        assert!(thread_create(blocked_reader as usize, private_pipe[0]) > 0);
        while !READER_ENTERED.load(Ordering::Acquire) { yield_(); }
        exit(17);
    }
    close(message[0]);
    close(reply[1]);
    put(SHARED, 25);
    assert_eq!(write(message[1], &[1]), 1);
    let mut control = [0; 1];
    assert_eq!(read(reply[0], &mut control), 1);
    assert_eq!(byte(SHARED), 33);
    assert_eq!(byte(PRIVATE), 11);
    close(message[1]);
    let mut status = 0;
    assert_eq!(waitpid(child as usize, &mut status), child);
    assert_eq!(status, 17);
    assert_eq!(read(reply[0], &mut control), 0);
    assert_eq!(byte(SHARED), 33);
    assert_eq!(munmap(SHARED, 4096), 0);
    sleep_blocking(20);
    println!("IPC_TEST PASS");
    0
}
