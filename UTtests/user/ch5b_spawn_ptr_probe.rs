//! 验证 spawn 创建子进程，以及 spawn 和 exec 拒绝无效路径。
#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use user_lib::{spawn, syscall, waitpid, SYSCALL_EXEC, SYSCALL_SPAWN};

static UNTERMINATED: [u8; 4096] = [b'A'; 4096];
const UNMAPPED: usize = 0x7000_0000;

#[no_mangle]
pub fn main() -> i32 {
    assert_eq!(syscall(SYSCALL_SPAWN, [0, 0, 0]), -1, "null path");
    assert_eq!(syscall(SYSCALL_SPAWN, [UNMAPPED, 0, 0]), -1, "unmapped path");
    assert_eq!(
        syscall(SYSCALL_SPAWN, [UNTERMINATED.as_ptr() as usize, 0, 0]),
        -1,
        "unterminated path"
    );
    assert_eq!(syscall(SYSCALL_EXEC, [0, 0, 0]), -1, "exec with null path");
    assert_eq!(spawn("missing-ahacore-app\0"), -1, "unknown program");

    let pid = spawn("ch5b_exit\0");
    assert!(pid > 0);
    let mut code = -1;
    assert_eq!(waitpid(pid as usize, &mut code), pid);
    assert_eq!(code, 0);

    println!("SPAWN_PTR PASS");
    0
}
