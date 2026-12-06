#![no_std]
#![no_main]

//! 两个写者竞争同一管道，检查短记录在回绕和缓冲区满时保持完整。
#[macro_use]
extern crate user_lib;

use user_lib::{close, exit, fork, pipe, read, waitpid, write};

#[no_mangle]
fn main() -> i32 {
    let mut fds = [0; 2];
    assert_eq!(pipe(&mut fds), 0);
    let mut children = [0; 2];
    for (index, child) in children.iter_mut().enumerate() {
        let pid = fork();
        assert!(pid >= 0);
        if pid == 0 {
            close(fds[0]);
            let record = [index as u8 + 1; 63];
            for _ in 0..32 {
                assert_eq!(write(fds[1], &record), record.len() as isize);
            }
            close(fds[1]);
            exit(0);
        }
        *child = pid as usize;
    }
    close(fds[1]);
    let mut counts = [0; 2];
    let mut record = [0; 63];
    for _ in 0..64 {
        assert_eq!(read(fds[0], &mut record), record.len() as isize);
        assert!((1..=2).contains(&record[0]));
        assert!(record.iter().all(|&value| value == record[0]));
        counts[record[0] as usize - 1] += 1;
    }
    assert_eq!(counts, [32, 32]);
    assert_eq!(read(fds[0], &mut record), 0);
    for pid in children {
        let mut code = -1;
        assert_eq!(waitpid(pid, &mut code), pid as isize);
        assert_eq!(code, 0);
    }
    println!("PIPE_ATOMIC PASS");
    0
}
