#![no_std]
#![no_main]

#[macro_use]
extern crate user_lib;
use user_lib::{fork, syscall, waitpid};

// 每次启动只读一份命令表，子进程在 exec 前继承参数字符串。
static mut CONF: [u8; 262144] = [0; 262144];

/// 在来宾内设置工作目录和环境，按原始参数执行测试程序。
fn child(path: &str, args: &str, dir: &str) -> i32 {
    let mut a = [0usize; 96];
    for (i, v) in args.split_terminator('\0').enumerate() {
        a[i] = v.as_ptr() as usize;
    }
    let env = [
        b"PATH=.:/bin:/usr/bin\0".as_ptr(),
        b"HOME=/tmp\0".as_ptr(),
        b"LANG=C\0".as_ptr(),
        b"LD_LIBRARY_PATH=.:/lib\0".as_ptr(),
        b"TZ=UTC0\0".as_ptr(),
        b"UB_BINDIR=./\0".as_ptr(),
        core::ptr::null(),
    ];
    if syscall(49, [dir.as_ptr() as usize, 0, 0]) < 0 {
        println!("@@CHDIRFAIL");
        return 126;
    }
    let ret = syscall(
        221,
        [
            path.as_ptr() as usize,
            a.as_ptr() as usize,
            env.as_ptr() as usize,
        ],
    );
    println!("@@EXECFAIL {}", ret);
    127
}
fn run(conf: &str) -> i32 {
    let mut lines = conf.split_terminator('\n');
    let group = lines.next().unwrap();
    let script = group.starts_with('@');
    if !script {
        println!("#### OS COMP TEST GROUP START {} ####", group);
    }
    for line in lines {
        let mut parts = line.split('\x1e');
        let id = parts.next().unwrap();
        let prefix = parts.next().unwrap();
        let label = parts.next().unwrap();
        let dir = parts.next().unwrap();
        let path = parts.next().unwrap();
        let args = parts.next().unwrap();
        if !script {
            println!("@@BEGIN {} {}", group, id);
        }
        if !prefix.is_empty() {
            println!("{}", prefix);
        }
        if group.starts_with("ltp-") {
            println!("RUN LTP CASE {}", label);
        }
        user_lib::flush();
        let pid = fork();
        if pid == 0 {
            return child(path, args, dir);
        }
        if pid < 0 {
            println!("@@END {} {} EXECFAIL", group, id);
            continue;
        }
        let mut code = 0;
        if waitpid(pid as usize, &mut code) != pid {
            return 125;
        }
        if script {
            println!("@@SCRIPT_EXIT {}", code);
            return code;
        }
        if group.starts_with("busybox-") {
            let ok = code == 0 || (label == "false" && code == 1);
            println!(
                "\ntestcase busybox {} {}",
                label,
                if ok { "success" } else { "fail" }
            );
        } else if group.starts_with("lua-") {
            if id == "file_io" || id == "remove" {
                let mut buf = [0u8; 100];
                let n = dir.len() - 1;
                buf[..n].copy_from_slice(&dir.as_bytes()[..n]);
                buf[n..n + 10].copy_from_slice(b"/test.txt\0");
                let fd = syscall(56, [(-100isize) as usize, buf.as_ptr() as usize, 0]);
                if fd >= 0 {
                    syscall(57, [fd as usize, 0, 0]);
                }
                println!(
                    "@@FILE test.txt {}",
                    if fd >= 0 { "present" } else { "absent" }
                );
            }
            println!(
                "testcase lua {} {}",
                label,
                if code == 0 { "success" } else { "fail" }
            );
        } else if group.starts_with("ltp-") {
            println!("FAIL LTP CASE {} : {}", label, code);
        } else if group.starts_with("cyclictest-")
            || group.starts_with("iperf-")
            || group.starts_with("netperf-")
        {
            if prefix.starts_with("====== ") && prefix.ends_with(" begin ======") {
                println!(
                    "{} end: {} ======",
                    &prefix[..prefix.len() - 13],
                    if code == 0 { "success" } else { "fail" }
                );
            }
        }
        println!("\n@@END {} {} {}", group, id, code);
        user_lib::flush();
    }
    println!("#### OS COMP TEST GROUP END {} ####", group);
    0
}
#[no_mangle]
fn main() -> i32 {
    let addr = unsafe { core::ptr::addr_of_mut!(CONF) as *mut u8 };
    let n = syscall(1000, [addr as usize, 262144, 0]);
    if n < 0 {
        println!("@@CONFIGFAIL {}", n);
        return 1;
    }
    let conf =
        core::str::from_utf8(unsafe { core::slice::from_raw_parts(addr, n as usize) }).unwrap();
    let pid = fork();
    if pid == 0 {
        return run(conf);
    }
    let mut code = 0;
    assert_eq!(waitpid(pid as usize, &mut code), pid);
    code
}
