//! 国赛镜像中的 RV64 进程、信号和时钟接口。
use super::process::*;
use crate::task::{current_process, current_user_token};
use crate::timer::get_time_us;

pub(super) fn put(ptr: usize, bytes: &[u8]) -> isize {
    if ptr != 0
        && current_process()
            .inner_exclusive_access()
            .memory_set
            .copy_to_user(ptr, bytes)
    {
        0
    } else {
        -14
    }
}
fn words(ptr: usize, w: &[usize]) -> isize {
    let b =
        unsafe { core::slice::from_raw_parts(w.as_ptr().cast::<u8>(), core::mem::size_of_val(w)) };
    put(ptr, b)
}
pub(super) fn get<const N: usize>(ptr: usize) -> Option<[usize; N]> {
    let mut v = [0usize; N];
    let raw = unsafe { core::slice::from_raw_parts_mut(v.as_mut_ptr().cast::<u8>(), N * 8) };
    (ptr != 0 && crate::mm::read_user_bytes(current_user_token(), ptr, raw)).then_some(v)
}
pub(super) fn runner_config(ptr: usize, size: usize) -> isize {
    let Some(cfg) = crate::loader::asset("@commands") else {
        return -2;
    };
    if cfg.len() > size {
        return -7;
    }
    if put(ptr, cfg) == 0 {
        cfg.len() as isize
    } else {
        -14
    }
}
fn uname(ptr: usize) -> isize {
    let mut data = [0u8; 390];
    for (i, s) in [
        // 只向 Linux ABI 进程报告兼容接口，release 字段保留 AhaCore 版本。
        "Linux",
        "qemu-virt",
        concat!("4.15.0-AhaCore-", env!("CARGO_PKG_VERSION")),
        "RV64 OSComp build",
        "riscv64",
        "",
    ]
    .iter()
    .enumerate()
    {
        data[i * 65..i * 65 + s.len()].copy_from_slice(s.as_bytes());
    }
    put(ptr, &data)
}
pub(crate) fn wall() -> usize {
    if !cfg!(oscomp_runner) {
        return get_time_us();
    }
    // 读取 Goldfish 实时时钟低位时会锁存高位。
    let ns = unsafe {
        let lo = core::ptr::read_volatile(0x101000 as *const u32) as usize;
        let hi = core::ptr::read_volatile(0x101004 as *const u32) as usize;
        lo | (hi << 32)
    };
    ns / 1000
}
fn clock_us(id: usize) -> Option<usize> {
    match id as i32 {
        // ALARM 查询与对应的实时时钟、启动时钟共用时间源。
        // 当前平台没有挂起状态，启动时间与单调时间同步推进。
        0 | 5 | 8 => Some(wall()),
        1 | 4 | 6 | 7 | 9 => Some(get_time_us()),
        2 | 3 => {
            let t = current_process().inner_exclusive_access().ticks;
            Some(t[0] + t[1])
        }
        _ => None,
    }
}
fn tv(t: usize) -> [usize; 2] {
    [t / 1000000, t % 1000000]
}
fn times(ptr: usize) -> isize {
    let t = current_process().inner_exclusive_access().ticks;
    if ptr != 0 && words(ptr, &t.map(|n| n / 10000)) != 0 {
        return -14;
    }
    (get_time_us() / 10000) as isize
}
fn random(ptr: usize, len: usize, flags: usize) -> isize {
    if flags & !7 != 0 {
        return -22;
    }
    let n = len.min(4096);
    let Some(bytes) = crate::loader::random_bytes(n) else {
        return -11;
    };
    if put(ptr, bytes) == 0 {
        n as isize
    } else {
        -14
    }
}
fn resource(id: usize, addr: usize) -> isize {
    let t = current_process().inner_exclusive_access().ticks;
    if !matches!(id as i32, -1..=1) {
        return -22;
    }
    let off = if id as i32 == -1 { 2 } else { 0 };
    let mut buf = [0usize; 18];
    buf[..2].copy_from_slice(&tv(t[off]));
    buf[2..4].copy_from_slice(&tv(t[off + 1]));
    words(addr, &buf)
}
fn sigaction(sig: usize, new: usize, old: usize, size: usize) -> isize {
    if size != 8 || !(1..=64).contains(&sig) || sig == 9 || sig == 19 {
        return -22;
    }
    let prev = current_process()
        .inner_exclusive_access()
        .actions
        .get(&sig)
        .copied()
        .unwrap_or_default();
    if old != 0 && words(old, &prev) != 0 {
        return -14;
    }
    if new != 0 {
        let Some(data) = get::<3>(new) else {
            return -14;
        };
        current_process()
            .inner_exclusive_access()
            .actions
            .insert(sig, data);
    }
    0
}
fn sigmask(how: usize, new: usize, old: usize, size: usize) -> isize {
    if size != 8 {
        return -22;
    }
    let t = crate::task::current_task().unwrap();
    let mask = if t.tid == 0 {
        current_process().inner_exclusive_access().signal_mask
    } else {
        t.inner_exclusive_access().signal_mask
    };
    if old != 0 && put(old, &mask.to_le_bytes()) != 0 {
        return -14;
    }
    if new != 0 {
        let Some([bits]) = get::<1>(new) else {
            return -14;
        };
        let next = match how {
            0 => mask | bits as u64,
            1 => mask & !(bits as u64),
            2 => bits as u64,
            _ => return -22,
        };
        let m = next & !(1 << 8 | 1 << 18);
        if t.tid == 0 {
            current_process().inner_exclusive_access().signal_mask = m;
        } else {
            t.inner_exclusive_access().signal_mask = m;
        }
    }
    0
}
fn set_timer(kind: usize, new: usize, old: usize) -> isize {
    if kind > 2 {
        return -22;
    }
    let p = current_process();
    let inner = p.inner_exclusive_access();
    let now = match kind {
        0 => get_time_us(),
        1 => inner.ticks[0],
        _ => inner.ticks[0] + inner.ticks[1],
    };
    let [deadline, period] = if kind == 0 {
        inner.timer
    } else {
        inner.cpu_timers[kind - 1]
    };
    drop(inner);
    let [s, u] = tv(period);
    let [t, v] = tv(deadline.saturating_sub(now));
    if old != 0 && words(old, &[s, u, t, v]) != 0 {
        return -14;
    }
    if new != 0 {
        let Some([s, u, t, v]) = get::<4>(new) else {
            return -14;
        };
        if (s as isize) < 0 || (t as isize) < 0 || u >= 1000000 || v >= 1000000 {
            return -22;
        }
        let deadline = if t == 0 && v == 0 {
            0
        } else {
            now.saturating_add(t.saturating_mul(1000000))
                .saturating_add(v)
        };
        let value = [deadline, s.saturating_mul(1000000).saturating_add(u)];
        let mut inner = p.inner_exclusive_access();
        if kind == 0 {
            inner.timer = value;
        } else {
            inner.cpu_timers[kind - 1] = value;
        }
    }
    0
}

fn nanosleep(clock: usize, flags: usize, req: usize, rem: usize) -> isize {
    // 读取 ALARM 时钟不要求唤醒硬件。休眠接口不能承诺从挂起状态唤醒。
    if matches!(clock as i32, 3..=6 | 8 | 9) {
        return -95;
    }
    let Some(now) = clock_us(clock) else {
        return -22;
    };
    if flags > 1 {
        return -22;
    }
    let Some([sec, ns]) = get::<2>(req) else {
        return -14;
    };
    if ns >= 1000000000 || (sec as isize) < 0 {
        return -22;
    }
    let us = sec
        .saturating_mul(1000000)
        .saturating_add(ns.div_ceil(1000));
    let delay = if flags == 1 {
        us.saturating_sub(now)
    } else {
        us
    };
    let end = get_time_us().saturating_add(delay);
    loop {
        let now = get_time_us();
        if now >= end {
            return 0;
        }
        let p = current_process();
        let inner = p.inner_exclusive_access();
        let t = crate::task::current_task().unwrap();
        let ti = t.inner_exclusive_access();
        let mask = if t.tid == 0 {
            inner.signal_mask
        } else {
            ti.signal_mask
        };
        let alarm = inner.timer[0];
        let unmasked = alarm != 0 && mask & (1 << 13) == 0;
        let interrupted = (inner.pending | ti.pending) & !mask != 0 || (unmasked && now >= alarm);
        drop(ti);
        drop(t);
        drop(inner);
        drop(p);
        if interrupted {
            let left = end - now;
            if flags == 0 && rem != 0 && words(rem, &[left / 1000000, left % 1000000 * 1000]) != 0 {
                return -14;
            }
            return -4;
        }
        let wake = if unmasked { alarm.min(end) } else { end };
        crate::timer::sleep_until_us(wake);
    }
}
pub(super) fn dispatch(id: usize, a: [usize; 6]) -> isize {
    let [x, y, z, u, v, _] = a;
    match id {
        93 | 94 => sys_exit((x & 255) as i32),
        96 => {
            crate::task::current_task()
                .unwrap()
                .inner_exclusive_access()
                .clear_tid = x;
            super::linux_thread::tid() as isize
        }
        98 => super::linux_thread::futex(a),
        101 => nanosleep(1, 0, x, y),
        102 => {
            if y == 0 && x <= 2 {
                -14
            } else {
                set_timer(x, 0, y)
            }
        }
        103 => set_timer(x, y, z),
        113 => match clock_us(x) {
            Some(t) => words(y, &[t / 1000000, (t % 1000000) * 1000]),
            None => -22,
        },
        114 => {
            if clock_us(x).is_none() {
                -22
            } else if y == 0 {
                0
            } else {
                words(y, &[0, 1000])
            }
        }
        115 => nanosleep(x, y, z, u),
        116 => match x {
            3 => {
                let data = crate::console::kernel_log(z);
                if put(y, &data) == 0 {
                    data.len() as isize
                } else {
                    -14
                }
            }
            10 => 4096,
            _ => -38,
        },
        118 | 119 => -1, // the course scheduler has no POSIX real-time class
        121 if y == 0 => -22,
        120 | 121 => {
            if (x as i32) < 0 {
                return -22;
            }
            if x != 0
                && x != sys_getpid() as usize
                && x != super::linux_thread::tid()
                && process_group(155, x, 0) < 0
            {
                return -3;
            }
            if id == 121 {
                put(y, &0i32.to_ne_bytes())
            } else {
                0
            }
        }
        122 => {
            if x != 0 && x != sys_getpid() as usize {
                -3
            } else if y < 8 {
                -22
            } else {
                if let Some([mask]) = get::<1>(z) {
                    if mask & 1 == 1 {
                        0
                    } else {
                        -22
                    }
                } else {
                    -14
                }
            }
        }
        123 => {
            if x != 0 && x != sys_getpid() as usize {
                -3
            } else if y < 8 {
                -22
            } else if words(z, &[1]) == 0 {
                8
            } else {
                -14
            }
        }
        124 => sys_yield(),
        // 仅报告优先级范围，调度器仍拒绝 FIFO 和 RR 请求。
        125 | 126 => match x {
            0 | 3 | 5 | 6 => 0,
            1 | 2 => {
                if id == 125 {
                    99
                } else {
                    1
                }
            }
            _ => -22,
        },
        129 => send(x, y),
        130 => send_thread(x, y),
        131 => {
            if x == sys_getpid() as usize {
                send_thread(y, z)
            } else if x == y {
                send(y, z)
            } else {
                -3
            }
        }
        99 => {
            if y != 24 {
                return -22;
            }
            crate::task::current_task()
                .unwrap()
                .inner_exclusive_access()
                .robust = x;
            0
        }
        100 => {
            let task = crate::task::current_task().unwrap();
            if x != 0 && x != super::linux_thread::tid() {
                return -3;
            }
            let head = task.inner_exclusive_access().robust;
            if words(y, &[head]) == 0 && words(z, &[24]) == 0 {
                0
            } else {
                -14
            }
        }

        136 => {
            if y != 8 {
                return -22;
            }
            let p = current_process();
            let inner = p.inner_exclusive_access();
            let t = crate::task::current_task().unwrap();
            let ti = t.inner_exclusive_access();
            let mask = if t.tid == 0 {
                inner.signal_mask
            } else {
                ti.signal_mask
            };
            let bits = (inner.pending | ti.pending) & mask;
            drop(ti);
            drop(inner);
            put(x, &bits.to_le_bytes())
        }
        137 => wait_signal(x, y, z, u),
        139 => restore_signal(),
        134 => sigaction(x, y, z, u),
        135 => sigmask(x, y, z, u),
        153 => times(x),
        154..=157 => process_group(id, x, y),
        168 => {
            if (x != 0 && put(x, &0u32.to_ne_bytes()) != 0)
                || (y != 0 && put(y, &0u32.to_ne_bytes()) != 0)
            {
                -14
            } else {
                0
            }
        }
        160 => uname(x),
        163 => {
            if y == 0 {
                -14
            } else {
                dispatch(261, [0, x, 0, y, 0, 0])
            }
        }
        164 => {
            if y == 0 {
                -14
            } else {
                dispatch(261, [0, x, y, 0, 0, 0])
            }
        }
        165 => resource(x, y),
        169 => {
            if y != 0 && words(y, &[0]) != 0 {
                return -14;
            }
            if x != 0 {
                words(x, &tv(wall()))
            } else {
                0
            }
        }
        172 => sys_getpid(),
        178 => super::linux_thread::tid() as isize,
        173 => linux_getppid(),
        143..=152 | 158 | 159 | 174..=177 => super::linux_identity::dispatch(id, x, y, z),
        179 => {
            let mut data = [0usize; 14];
            data[0] = get_time_us() / 1000000;
            data[4] = crate::config::MEMORY_END - 0x80000000;
            data[5] = crate::mm::available_frames() * 4096;
            data[13] = 1;
            words(x, &data)
        }
        220 if x & 0x10000 != 0 => super::linux_thread::clone_thread(a),
        220 => clone_process(a),
        221 => sys_exec(x as *const u8, y, z),
        259 => {
            unsafe { core::arch::asm!("fence.i") };
            0
        }
        260 => {
            if x == i32::MIN as usize {
                -3
            } else if z & !3 != 0 {
                -22
            } else {
                wait_child(x as isize, y as *mut i32, z & 1 != 0, z & 2 != 0)
            }
        }
        261 => {
            if x != 0 && x != sys_getpid() as usize {
                return -3;
            }
            if y == 4 {
                // 子进程继承 core 文件大小限制。
                // 异常退出时按软限制写入，等待状态由实际转储结果决定。
                let p = current_process();
                let old = p.inner_exclusive_access().core_limit;
                if z != 0 {
                    let Some([soft, hard]) = get::<2>(z) else {
                        return -14;
                    };
                    if soft > hard {
                        return -22;
                    }
                    if hard > old[1] {
                        return -1;
                    }
                    p.inner_exclusive_access().core_limit = [soft, hard];
                }
                return if u == 0 { 0 } else { words(u, &old) };
            }
            if y == 7 {
                let p = current_process();
                let old = p.inner_exclusive_access().nofile;
                if z != 0 {
                    let Some([soft, hard]) = get::<2>(z) else {
                        return -14;
                    };
                    if soft > hard {
                        return -22;
                    }
                    if hard > old[1] {
                        return -1;
                    }
                    p.inner_exclusive_access().nofile = [soft, hard];
                }
                return if u == 0 { 0 } else { words(u, &old) };
            }
            // 当前内核没有单独统计的资源按无限额处理。
            // 不提供实时调度或常驻内存配额。
            if y > 15 {
                return -22;
            }
            if !matches!(y, 3 | 9) {
                let max = match y {
                    8 | 13 | 14 => 0,
                    _ => usize::MAX,
                };
                if z != 0 {
                    let Some([soft, hard]) = get::<2>(z) else {
                        return -14;
                    };
                    if soft > hard {
                        return -22;
                    }
                    if soft != max || hard != max {
                        return -1;
                    }
                }
                return if u == 0 { 0 } else { words(u, &[max, max]) };
            }
            let old = current_process().inner_exclusive_access().stack_size;
            if z != 0 {
                if y != 3 {
                    return -1;
                }
                let Some([soft, hard]) = get::<2>(z) else {
                    return -14;
                };
                if soft > hard || hard > 2097152 || soft < 4096 {
                    return -22;
                }
                current_process().inner_exclusive_access().stack_size = soft;
            }
            let max = match y {
                3 => 2097152,
                7 => 1024,
                9 => crate::config::MEMORY_END - 0x80000000,
                _ => return -22,
            };
            if u != 0 {
                words(u, &[if y == 3 { old } else { max }, max])
            } else {
                0
            }
        }
        278 => random(x, y, z),
        _ => {
            let _ = v;
            -38
        }
    }
}

#[derive(Clone)]
pub(crate) struct SignalFrame {
    addr: usize,
}
fn send(pid: usize, sig: usize) -> isize {
    if sig > 64 {
        return -22;
    }
    let me = current_process();
    let target = if pid == me.getpid() {
        Some(me.clone())
    } else {
        let inner = me.inner_exclusive_access();
        inner
            .children
            .iter()
            .find(|c| c.getpid() == pid)
            .cloned()
            .or_else(|| {
                inner
                    .parent
                    .as_ref()
                    .and_then(|p| p.upgrade())
                    .filter(|p| p.getpid() == pid)
            })
    };
    let target = target.or_else(|| {
        let parent = me.inner_exclusive_access().parent.as_ref()?.upgrade()?;
        let sibling = parent
            .inner_exclusive_access()
            .children
            .iter()
            .find(|c| c.getpid() == pid)
            .cloned();
        sibling
    });
    let Some(p) = target else {
        return -3;
    };
    // 信号 0 也需要检查权限。SIGCONT 允许来自同一会话的进程。
    let (sender, sid) = {
        let inner = me.inner_exclusive_access();
        (inner.credentials.uid, inner.sid)
    };
    if sender.effective != 0 && me.getpid() != p.getpid() {
        let inner = p.inner_exclusive_access();
        let receiver = inner.credentials.uid;
        if !(sig == 18 && sid == inner.sid)
            && ![sender.real, sender.effective].iter().any(|&uid| {
                uid == receiver.real || uid == receiver.saved
            })
        {
            return -1;
        }
    }
    if sig == 0 {
        return 0;
    }
    let mut inner = p.inner_exclusive_access();
    if !inner.linux_abi {
        return -1;
    }
    if sig == 18 || sig == 9 {
        inner.stopped = false;
        inner.stop_notice = false;
        inner.pending &= !(1 << 18);
    }
    if sig == 19 {
        inner.pending &= !(1 << 17);
    }
    inner.pending |= 1u64 << (sig - 1);
    let thread = inner.threads.get(&0).cloned();
    drop(inner);
    if sig != 17 {
        if let Some(thread) = thread {
            crate::task::wakeup_task(thread);
        }
    }
    0
}
fn send_thread(tid: usize, sig: usize) -> isize {
    if sig > 64 {
        return -22;
    }
    let p = current_process();
    let inner = p.inner_exclusive_access();
    let Some(t) = inner
        .threads
        .values()
        .find(|t| super::linux_thread::linux_tid(t) == tid)
        .cloned()
    else {
        return -3;
    };
    if sig == 0 {
        return 0;
    }
    let mut ti = t.inner_exclusive_access();
    let bit = 1u64 << (sig - 1);
    ti.pending |= bit;
    ti.directed |= bit;
    let mask = if t.tid == 0 {
        inner.signal_mask
    } else {
        ti.signal_mask
    };
    drop(ti);
    drop(inner);
    drop(p);
    if mask & bit == 0 {
        crate::task::wakeup_task(t);
    }
    0
}
fn wait_signal(set: usize, info: usize, timeout: usize, size: usize) -> isize {
    if size != 8 {
        return -22;
    }
    let Some([selection]) = get::<1>(set) else {
        return -14;
    };
    let end = if timeout == 0 {
        usize::MAX
    } else {
        let Some([sec, ns]) = get::<2>(timeout) else {
            return -14;
        };
        if ns >= 1000000000 {
            return -22;
        }
        get_time_us()
            .saturating_add(sec.saturating_mul(1000000))
            .saturating_add(ns / 1000)
    };
    let p = current_process();
    loop {
        {
            let mut inner = p.inner_exclusive_access();
            let matches = inner.pending & selection as u64;
            if matches != 0 {
                let idx = matches.trailing_zeros();
                inner.pending &= !(1u64 << idx);
                let pid = if idx == 16 {
                    inner
                        .children
                        .iter()
                        .find(|c| c.inner_exclusive_access().exit_code.is_some())
                        .map_or(0, |c| c.getpid())
                } else {
                    p.getpid()
                };
                drop(inner);
                if info != 0 {
                    let mut data = [0usize; 16];
                    data[0] = idx as usize + 1;
                    data[2] = pid;
                    if idx == 16 {
                        data[1] = 1;
                    }
                    if words(info, &data) != 0 {
                        return -14;
                    }
                }
                return (idx + 1) as isize;
            }
        }
        if get_time_us() >= end {
            return -11;
        }
        crate::timer::sleep(1);
    }
}
pub(crate) fn deliver() {
    let p = current_process();
    let mut inner = p.inner_exclusive_access();
    if !inner.linux_abi {
        return;
    }
    let now = get_time_us();
    for i in 0..2 {
        let ticks = inner.ticks[0] + if i == 1 { inner.ticks[1] } else { 0 };
        let [end, period] = inner.cpu_timers[i];
        if end != 0 && ticks >= end {
            inner.pending |= 1 << (25 + i);
            inner.cpu_timers[i][0] = if period > 0 {
                ticks.saturating_add(period)
            } else {
                0
            };
        }
    }
    let [end, period] = inner.timer;
    if end != 0 && now >= end {
        inner.pending |= 1 << 13;
        inner.timer[0] = if period > 0 {
            now.saturating_add(period)
        } else {
            0
        };
    }
    let t = crate::task::current_task().unwrap();
    let mut ti = t.inner_exclusive_access();
    let old = if t.tid == 0 {
        inner.signal_mask
    } else {
        ti.signal_mask
    };
    // 从信号返回时，短周期定时器可能已经再次到期。
    // 让原先被打断的指令先执行，防止反复进入信号处理函数。
    // 本次暂缓的定时器信号仍保留在待处理集合中。
    let mut ready = (inner.pending | ti.pending) & !old;
    if core::mem::take(&mut ti.sigreturn) {
        ready &= !(1 << 13 | 1 << 25 | 1 << 26);
    }
    if ready == 0 {
        return;
    }
    let idx = ready.trailing_zeros() as usize;
    let directed = ti.directed & (1u64 << idx) != 0;
    ti.directed &= !(1u64 << idx);
    if ti.pending & (1u64 << idx) != 0 {
        ti.pending &= !(1u64 << idx);
    } else {
        inner.pending &= !(1u64 << idx);
    }
    let sig = idx + 1;
    if sig == 19 {
        // SIGSTOP 只改变进程状态，保留子进程记录。
        // 父进程可通过 WUNTRACED 观察停止事件，之后用 SIGCONT 恢复。
        inner.stopped = true;
        inner.stop_notice = true;
        let parent = inner.parent.as_ref().and_then(|p| p.upgrade());
        drop(ti);
        drop(t);
        drop(inner);
        if let Some(parent) = parent {
            let mut parent = parent.inner_exclusive_access();
            if parent.linux_abi {
                parent.pending |= 1 << 16;
            }
            parent.wait_children.wake_matching(p.getpid());
        }
        loop {
            crate::task::block_current_and_run_next();
            if !p.inner_exclusive_access().stopped {
                break;
            }
        }
        if p.inner_exclusive_access().pending & (1 << 8) != 0 {
            drop(p);
            crate::task::exit_current_and_run_next(-128 - 9);
        }
        return;
    }
    let [handler, flags, mask] = inner.actions.get(&sig).copied().unwrap_or_default();
    if handler == 1 || (handler == 0 && matches!(sig, 17 | 18 | 23 | 28)) {
        return;
    }
    if handler == 0 || ti.saved.len() >= 8 {
        drop(ti);
        drop(t);
        drop(inner);
        drop(p);
        crate::task::exit_current_and_run_next(-128 - (sig as i32))
    }
    let cx = ti.get_trap_cx();
    let mut next = old | mask as u64;
    if flags & 0x40000000 == 0 {
        next |= 1u64 << idx;
    }
    if t.tid == 0 {
        inner.signal_mask = next;
    } else {
        ti.signal_mask = next;
    }
    if flags & 0x80000000 != 0 {
        inner.actions.remove(&sig);
    }
    // RV64 信号帧先保存 siginfo，再保存 ucontext。
    // 按 16 字节对齐，只恢复用户态寄存器，保留内核字段。
    let frame = (cx.x[2].saturating_sub(1280)) & !15;
    let mut context = [0usize; 160];
    context[0] = sig;
    if directed {
        context[1] = (-6i32 as u32) as usize;
    } // SI_TKILL
    context[2] = p.getpid();
    context[21] = old as usize;
    context[38] = cx.sepc;
    context[39..70].copy_from_slice(&cx.x[1..]);
    context[70..103].copy_from_slice(&cx.fp);
    let bytes = unsafe { core::slice::from_raw_parts(context.as_ptr().cast::<u8>(), 1280) };
    // 向写时复制的栈页写入时，记账逻辑会访问当前线程。
    // 复制信号帧前先释放线程借用，避免再次借用同一线程。
    drop(ti);
    if !inner.memory_set.copy_to_user(frame, bytes) {
        drop(t);
        drop(inner);
        drop(p);
        crate::task::exit_current_and_run_next(-2)
    }
    t.inner_exclusive_access().saved.push(SignalFrame { addr: frame });
    cx.x[2] = frame;
    cx.x[1] = 0x3fffffe000;
    cx.x[10] = sig;
    cx.x[11] = frame;
    cx.x[12] = frame + 128;
    cx.sepc = handler;
}
fn restore_signal() -> isize {
    let t = crate::task::current_task().unwrap();
    let mut ti = t.inner_exclusive_access();
    ti.sigreturn = true;
    let Some(frame) = ti.saved.pop() else {
        return -22;
    };
    let Some(context) = get::<103>(frame.addr) else {
        return -14;
    };
    let cx = ti.get_trap_cx();
    if context[38] >= 1usize << 38 {
        return -14;
    }
    let m = context[21] as u64 & !(1 << 8 | 1 << 18);
    if t.tid == 0 {
        current_process().inner_exclusive_access().signal_mask = m;
    } else {
        ti.signal_mask = m;
    }
    cx.x[1..].copy_from_slice(&context[39..70]);
    cx.fp.copy_from_slice(&context[70..103]);
    cx.sepc = context[38];
    cx.x[10] as isize
}
pub(crate) fn user_fault() -> bool {
    let p = current_process();
    let inner = p.inner_exclusive_access();
    if !inner.linux_abi || !inner.actions.get(&11).is_some_and(|action| action[0] > 1) {
        return false;
    }
    let t = crate::task::current_task().unwrap();
    let mut ti = t.inner_exclusive_access();
    if (if t.tid == 0 {
        inner.signal_mask
    } else {
        ti.signal_mask
    }) & (1 << 10)
        != 0
    {
        return false;
    }
    ti.pending |= 1 << 10;
    drop(ti);
    drop(t);
    drop(inner);
    true
}
fn clone_process(a: [usize; 6]) -> isize {
    let [flags, stack, ptid, tls, ctid, _] = a;
    // 子进程使用独立的 COW 地址空间，只有 vfork 允许带共享地址空间标志。
    if flags & !(0x01000000 | 0x00200000 | 0x00100000 | 0x00080000 | 0x4100 | 0xff) != 0
        || flags & 0xff != 17
        || flags & 0x4100 == 0x100
    {
        return -38;
    }
    let p = current_process();
    let Some(child) = p.fork(stack) else {
        return -12;
    };
    let pid = child.getpid();
    let mut valid = true;
    {
        let mut inner = child.inner_exclusive_access();
        if flags & 0x80000 != 0 {
            inner.threads[&0].inner_exclusive_access().get_trap_cx().x[4] = tls;
        }
        if flags & 0x200000 != 0 {
            inner.threads[&0].inner_exclusive_access().clear_tid = ctid;
        }
        if flags & 0x1000000 != 0 {
            valid = inner
                .memory_set
                .copy_to_user(ctid, &(pid as i32).to_le_bytes());
        }
    }
    if !valid || (flags & 0x100000 != 0 && put(ptid, &(pid as i32).to_le_bytes()) != 0) {
        p.inner_exclusive_access()
            .children
            .retain(|c| c.getpid() != pid);
        return -14;
    }
    child.start();
    pid as isize
}

fn process_group(id: usize, pid: usize, group: usize) -> isize {
    let me = current_process();
    let subject = if id == 157 || pid == 0 || pid == me.getpid() {
        me.clone()
    } else {
        let target = me
            .inner_exclusive_access()
            .children
            .iter()
            .find(|c| c.getpid() == pid)
            .cloned();
        if let Some(child) = target {
            child
        } else if id == 154 {
            return -3;
        } else {
            let mut current = me.clone();
            loop {
                let next = current
                    .inner_exclusive_access()
                    .parent
                    .as_ref()
                    .and_then(|p| p.upgrade());
                let Some(next) = next else {
                    return -3;
                };
                if next.getpid() == pid {
                    break next;
                }
                current = next;
            }
        }
    };
    let caller_session = me.inner_exclusive_access().sid;
    let caller_group = me.inner_exclusive_access().pgid;
    let mut inner = subject.inner_exclusive_access();
    match id {
        154 => {
            if (group as i32) < 0 {
                return -22;
            }
            let next = if group == 0 { subject.getpid() } else { group };
            if inner.sid != caller_session
                || inner.sid == subject.getpid()
                || (next != subject.getpid() && next != caller_group)
            {
                return -1;
            }
            inner.pgid = next;
            0
        }
        155 => inner.pgid as isize,
        156 => inner.sid as isize,
        _ => {
            if inner.pgid == subject.getpid() {
                return -1;
            }
            inner.sid = subject.getpid();
            inner.pgid = subject.getpid();
            inner.sid as isize
        }
    }
}
