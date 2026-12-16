//! Linux 线程沿用课程的调度器、用户页表和内核栈。
//! 用户栈、线程指针和退出时清零的地址由运行库提供。
use super::linux::{get, put, wall};
use crate::sync::UPSafeCell;
use crate::task::{
    block_current_and_run_next, current_process, current_task, wakeup_task, TaskControlBlock,
};
use alloc::{
    sync::{Arc, Weak},
    vec::Vec,
};
use core::sync::atomic::{AtomicBool, Ordering};

pub(super) fn tid() -> usize {
    let t = current_task().unwrap();
    linux_tid(&t)
}

pub(super) fn linux_tid(t: &TaskControlBlock) -> usize {
    if t.tid == 0 {
        t.getpid()
    } else {
        t.inner_exclusive_access().linux_tid
    }
}

pub(super) fn clone_thread(a: [usize; 6]) -> isize {
    let [flags, sp, ptid, tls, ctid, _] = a;
    if flags & 0x10900 != 0x10900 || sp == 0 || sp >= 1 << 38 {
        return -22;
    }
    let p = current_process();
    match p.linux_thread(sp, tls, flags, ptid, ctid) {
        Some(n) => n as isize,
        None => -11,
    }
}

struct Wait {
    key: (usize, usize),
    mask: u32,
    task: Weak<TaskControlBlock>,
    signalled: Arc<AtomicBool>,
}
lazy_static::lazy_static! {
    static ref WAITERS:UPSafeCell<Vec<Wait>>=unsafe{UPSafeCell::new(Vec::new())};
}

fn key(addr: usize, private: bool) -> Option<(usize, usize)> {
    let p = current_process();
    if private {
        return Some((p.getpid(), addr));
    }
    let ppn = p
        .inner_exclusive_access()
        .memory_set
        .translate(crate::mm::VirtAddr::from(addr).floor())?
        .ppn()
        .0;
    Some((usize::MAX, (ppn << 12) | (addr & 4095)))
}
fn wake(key: (usize, usize), count: usize, mask: u32) -> usize {
    let mut total = 0;
    WAITERS.exclusive_access().retain(|wait| {
        let Some(t) = wait.task.upgrade() else {
            return false;
        };
        if total < count && key == wait.key && mask & wait.mask != 0 {
            if wakeup_task(t) {
                wait.signalled.store(true, Ordering::Relaxed);
                total += 1;
            }
            return false;
        }
        true
    });
    total
}
pub(crate) fn clear_tid() {
    let t = current_task().unwrap();
    let addr = t.inner_exclusive_access().clear_tid;
    let head = t.inner_exclusive_access().robust;
    if head != 0 {
        robust_cleanup(head);
    }
    if addr != 0 && put(addr, &0u32.to_ne_bytes()) == 0 {
        for private in [true, false] {
            if let Some(k) = key(addr, private) {
                wake(k, 1, u32::MAX);
            }
        }
    }
}
pub(super) fn futex(a: [usize; 6]) -> isize {
    let [addr, op, val, time, addr2, val3] = a;
    if addr & 3 != 0 {
        return -22;
    }
    let cmd = op & 0x7f;
    let mask = if matches!(cmd, 9 | 10) {
        val3 as u32
    } else {
        u32::MAX
    };
    if mask == 0 {
        return -22;
    }
    let private = op & 128 != 0;
    let Some(k) = key(addr, private) else {
        return -14;
    };
    let read = || {
        let mut word = [0u8; 4];
        crate::mm::read_user_bytes(crate::task::current_user_token(), addr, &mut word)
            .then_some(u32::from_le_bytes(word))
    };
    match cmd {
        0 | 9 => {
            let Some(current) = read() else {
                return -14;
            };
            if current != val as u32 {
                return -11;
            }
            let deadline = if time != 0 {
                let Some([s, n]) = get::<2>(time) else {
                    return -14;
                };
                if n >= 1000000000 || (s as isize) < 0 {
                    return -22;
                }
                let us = s.saturating_mul(1000000).saturating_add(n / 1000);
                let delay = if cmd == 0 {
                    us
                } else {
                    us.saturating_sub(if op & 256 != 0 {
                        wall()
                    } else {
                        crate::timer::get_time_us()
                    })
                };
                if delay == 0 {
                    return -110;
                }
                Some(crate::timer::get_time_us().saturating_add(delay))
            } else {
                None
            };
            let flag = Arc::new(AtomicBool::new(false));
            WAITERS.exclusive_access().push(Wait {
                key: k,
                mask,
                task: Arc::downgrade(&current_task().unwrap()),
                signalled: flag.clone(),
            });
            if let Some(end) = deadline {
                crate::timer::sleep_until_us(end);
            } else {
                block_current_and_run_next();
            }
            if flag.load(Ordering::Relaxed) {
                return 0;
            }
            WAITERS
                .exclusive_access()
                .retain(|w| !Arc::ptr_eq(&w.signalled, &flag));
            if deadline.is_some_and(|end| crate::timer::get_time_us() >= end) {
                -110
            } else {
                -4
            }
        }
        1 | 10 => wake(k, val, mask) as isize,
        3 | 4 => {
            if cmd == 4 && read() != Some(val3 as u32) {
                return -11;
            }
            let Some(k2) = key(addr2, private) else {
                return -14;
            };
            let mut changed = wake(k, val, mask);
            for wait in WAITERS
                .exclusive_access()
                .iter_mut()
                .filter(|w| w.key == k)
                .take(time)
            {
                wait.key = k2;
                changed += 1;
            }
            changed as isize
        }
        _ => -38,
    }
}

fn robust_cleanup(head: usize) {
    // 释放用户栈前，遍历当前线程登记的健壮互斥锁链表。
    let Some([mut next, delta, pending]) = get::<3>(head) else {
        return;
    };
    let id = tid() as u32;
    let mark = |node: usize| {
        let Some(addr) = node.checked_add_signed(delta as isize) else {
            return;
        };
        let mut raw = [0u8; 4];
        if !crate::mm::read_user_bytes(crate::task::current_user_token(), addr, &mut raw) {
            return;
        }
        let word = u32::from_le_bytes(raw);
        if word & 0x3fff_ffff != id {
            return;
        }
        let dead = 0x4000_0000 | (word & 0x8000_0000);
        if put(addr, &dead.to_le_bytes()) == 0 && word & 0x8000_0000 != 0 {
            for private in [true, false] {
                if let Some(k) = key(addr, private) {
                    wake(k, 1, u32::MAX);
                }
            }
        }
    };
    for _ in 0..2048 {
        if next == head || next == 0 || next & 1 != 0 {
            break;
        }
        let Some([link]) = get::<1>(next) else {
            break;
        };
        mark(next);
        next = link;
    }
    if pending != 0 && pending & 1 == 0 {
        mark(pending);
    }
}
