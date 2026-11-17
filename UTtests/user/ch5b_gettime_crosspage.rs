//! 验证 `TimeVal` 正好压在两页交界时，`get_time` 仍能把 16 字节完整写回。
//!
//! 内核的 `copy_to_user` 是逐页翻译再拷贝的，只按第一页算长度就会丢掉后半段，
//! 所以这里把 `TimeVal` 的起点放在页内偏移 4088：前 8 字节（`sec`）在页尾，
//! 后 8 字节（`usec`）在下一页开头。
#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use core::ptr;
use user_lib::{syscall, SYSCALL_GETTIMEOFDAY};

const PAGE_SIZE: usize = 4096;
const BUF_LEN: usize = 3 * PAGE_SIZE;
/// `TimeVal` 在 rv64 上是两个 usize。
const TIMEVAL_LEN: usize = 16;

/// 三页的零初始化缓冲区：无论链接器把它放在哪，内部一定有一条页交界。
static mut BUF: [u8; BUF_LEN] = [0; BUF_LEN];

fn gettimeofday_raw(addr: usize) -> isize {
    syscall(SYSCALL_GETTIMEOFDAY, [addr, 0, 0])
}

#[no_mangle]
pub fn main() -> i32 {
    let base = unsafe { ptr::addr_of!(BUF) as usize };
    // 第一条「距离 base 至少 16 字节」的页交界，再往回退 8 字节：
    // 起点一定严格落在 base 之后（前后各留一个字节做越界检查），
    // 且跨页那一半一定还在缓冲区里。
    let boundary = (base + TIMEVAL_LEN + PAGE_SIZE - 1) / PAGE_SIZE * PAGE_SIZE;
    let addr = boundary - 8;
    if addr <= base || addr % PAGE_SIZE != PAGE_SIZE - 8 || addr + TIMEVAL_LEN >= base + BUF_LEN {
        println!("CROSSPAGE FAIL layout base={} addr={}", base, addr);
        return 1;
    }
    println!(
        "CROSSPAGE range base={} addr={} offset={}",
        base,
        addr,
        addr % PAGE_SIZE
    );

    if gettimeofday_raw(addr) != 0 {
        println!("CROSSPAGE FAIL ret");
        return 1;
    }

    let sec = unsafe { ptr::read_unaligned(addr as *const usize) };
    let usec = unsafe { ptr::read_unaligned((addr + 8) as *const usize) };
    println!("CROSSPAGE value sec={} usec={}", sec, usec);
    if usec >= 1_000_000 {
        println!("CROSSPAGE FAIL usec={} too large", usec);
        return 1;
    }

    // 结构体前后各一个字节必须还是 0，说明写回没有溢出到边界之外。
    let before = unsafe { ptr::read_volatile((addr - 1) as *const u8) };
    let after = unsafe { ptr::read_volatile((addr + TIMEVAL_LEN) as *const u8) };
    if before != 0 || after != 0 {
        println!("CROSSPAGE FAIL overflow before={} after={}", before, after);
        return 1;
    }

    println!("CROSSPAGE PASS");
    0
}
