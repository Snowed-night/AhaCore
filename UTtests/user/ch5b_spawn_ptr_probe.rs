//! 验证 spawn / exec 收到无效路径指针时返回 -1，而不是让内核 panic。
#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use user_lib::{spawn, syscall, wait, SYSCALL_EXEC, SYSCALL_SPAWN};

/// 一段全是 'A' 的静态数据，用来构造「前 256 字节没有结束符」的路径。
static UNTERMINATED: [u8; 4096] = [b'A'; 4096];
/// 用户地址空间里肯定没有映射的地址，用来构造无法翻译的指针。
const UNMAPPED: usize = 0x7000_0000;

#[no_mangle]
pub fn main() -> i32 {
    let mut failures = 0;

    // 空指针：以前会走进 translated_str 的 unwrap 把内核打死。
    let null_ret = syscall(SYSCALL_SPAWN, [0, 0, 0]);
    println!("SPAWN_PTR null={}", null_ret);
    if null_ret != -1 {
        failures += 1;
    }

    // 无法翻译的地址。
    let unmapped_ret = syscall(SYSCALL_SPAWN, [UNMAPPED, 0, 0]);
    println!("SPAWN_PTR unmapped={}", unmapped_ret);
    if unmapped_ret != -1 {
        failures += 1;
    }

    // 可读但没有结束符：必须靠长度上限收住，不能一路读下去。
    let unterminated_ret = syscall(SYSCALL_SPAWN, [UNTERMINATED.as_ptr() as usize, 0, 0]);
    println!("SPAWN_PTR unterminated={}", unterminated_ret);
    if unterminated_ret != -1 {
        failures += 1;
    }

    // exec 走的是同一套用户指针读取，空指针同样只能返回 -1。
    let exec_ret = syscall(SYSCALL_EXEC, [0, 0, 0]);
    println!("SPAWN_PTR exec_null={}", exec_ret);
    if exec_ret != -1 {
        failures += 1;
    }

    // 有效名字必须照常工作，否则「一律返回 -1」也能让上面几条通过。
    let pid = spawn("ch5b_exit");
    let mut code = -1;
    let waited = wait(&mut code);
    println!("SPAWN_PTR child={} waited={} code={}", pid, waited, code);
    if pid <= 0 || waited != pid || code != 0 {
        failures += 1;
    }

    if failures > 0 {
        println!("SPAWN_PTR FAIL count={}", failures);
        return 1;
    }
    println!("SPAWN_PTR PASS");
    0
}
