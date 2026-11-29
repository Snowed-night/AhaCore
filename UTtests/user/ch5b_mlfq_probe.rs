//! 以同级启动、短时让出和持续运行触发 MLFQ 调度事件。
#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;

use user_lib::{exit, fork, get_time, getpid, waitpid, yield_};

fn run_for(ms: isize) {
    let end = get_time() + ms;
    while get_time() < end {
        core::hint::spin_loop();
    }
}

fn wait_for(pid: isize) {
    let mut code = -1;
    assert_eq!(waitpid(pid as usize, &mut code), pid);
    assert_eq!(code, 0);
}

fn exercise_scheduler() {
    for _ in 0..8 {
        run_for(3);
        yield_();
    }

    // 低层任务在运行中创建新的 Q0 任务。分散创建时刻，让测例覆盖多次检查。
    let mut children = [0; 8];
    for child in &mut children {
        run_for(13);
        *child = fork();
        assert!(*child >= 0);
        if *child == 0 {
            exit(0);
        }
    }
    // 跨过至少一次全局提升周期，再回收子进程。
    run_for(160);
    for child in children {
        wait_for(child);
    }
}

#[no_mangle]
pub fn main() -> i32 {
    let first = fork();
    assert!(first >= 0);
    if first == 0 {
        println!("MLFQ_TEST RUN pid={}", getpid());
        exercise_scheduler();
        return 0;
    }

    let second = fork();
    assert!(second >= 0);
    if second == 0 {
        println!("MLFQ_TEST RUN pid={}", getpid());
        return 0;
    }
    println!("MLFQ_TEST CHILDREN first={} second={}", first, second);
    wait_for(first);
    wait_for(second);
    println!("MLFQ_TEST PASS");
    0
}
