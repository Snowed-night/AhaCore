//! Bounded device and filesystem lock traces, controlled by 411.

use super::fs_disk::{Header, Region};
use crate::{
    sync::UPSafeCell,
    task::{current_task, TaskControlBlock},
};
use alloc::{boxed::Box, collections::BTreeMap, vec::Vec};
use core::{
    fmt,
    sync::atomic::{AtomicUsize, Ordering},
};
use easy_fs::Block;
use lazy_static::lazy_static;

const CASES: [&str; 10] = [
    "fs_stage3.j3d",
    "fs_stage1.d1d",
    "ext4.e2",
    "ext4.e3",
    "fs_stage2.l2b",
    "perf.a",
    "perf.b",
    "perf.c_bulk",
    "perf.d_group",
    "perf.d_ra",
];
const CAPACITY: usize = 4096;
static ACTIVE: AtomicUsize = AtomicUsize::new(0);

#[derive(Default)]
struct Actor {
    pid: usize,
    tid: usize,
    syscall: usize,
    call: usize,
}

impl Actor {
    fn task(task: &TaskControlBlock) -> Self {
        let (pid, tid) = task.key();
        let (syscall, call) = task.active_syscall().unwrap_or_default();
        Self {
            pid,
            tid,
            syscall,
            call,
        }
    }

    fn current() -> Self {
        current_task()
            .as_deref()
            .map_or_else(Self::default, Self::task)
    }
}

enum Event {
    Disk {
        kind: &'static str,
        block: Option<u32>,
        region: Region,
        header: Header,
        count: usize,
        completed: usize,
        ok: bool,
        image: Option<Box<Block>>,
    },
    Lock {
        kind: &'static str,
        lock_id: usize,
        write: bool,
        readers: usize,
        writer: bool,
    },
    Syscall {
        kind: &'static str,
        ret: Option<isize>,
    },
}

struct Trace {
    entries: Vec<(Actor, Event)>,
    locks: BTreeMap<usize, usize>,
    overflow: bool,
}

lazy_static! {
    static ref TRACE: UPSafeCell<Trace> = unsafe {
        UPSafeCell::new(Trace {
            entries: Vec::with_capacity(CAPACITY),
            locks: BTreeMap::new(),
            overflow: false,
        })
    };
}

impl Trace {
    fn push(&mut self, actor: Actor, event: Event) {
        if self.entries.len() < CAPACITY {
            self.entries.push((actor, event));
        } else {
            self.overflow = true;
        }
    }
}

pub(super) fn start(case: usize) -> isize {
    if !(1..=CASES.len()).contains(&case) || ACTIVE.load(Ordering::Relaxed) != 0 {
        return -1;
    }
    let mut trace = TRACE.exclusive_access();
    trace.entries.clear();
    trace.locks.clear();
    trace.overflow = false;
    ACTIVE.store(case, Ordering::Relaxed);
    0
}

pub(super) fn stop_and_dump() -> isize {
    let case = ACTIVE.swap(0, Ordering::Relaxed);
    if case == 0 {
        return -1;
    }
    let label = CASES[case - 1];
    let mut trace = TRACE.exclusive_access();
    if trace.overflow {
        trace.entries.clear();
        return -1;
    }
    let count = trace.entries.len();
    for (seq, (actor, event)) in trace.entries.drain(..).enumerate() {
        println!(
            "[TRACE] case={} seq={} pid={} tid={} syscall={} call={} {}",
            label, seq, actor.pid, actor.tid, actor.syscall, actor.call, event
        );
    }
    count as isize
}

#[allow(clippy::too_many_arguments)]
pub(super) fn disk(
    kind: &'static str,
    block: Option<u32>,
    region: Region,
    header: Header,
    count: usize,
    completed: usize,
    ok: bool,
    image: Option<&Block>,
) {
    let case = ACTIVE.load(Ordering::Relaxed);
    if case == 0 || case == 2 {
        return;
    }
    let image = if matches!(case, 1 | 7) && ok {
        image.map(|image| Box::new(*image))
    } else {
        None
    };
    TRACE.exclusive_access().push(
        Actor::current(),
        Event::Disk {
            kind,
            block,
            region,
            header,
            count,
            completed,
            ok,
            image,
        },
    );
}

pub(crate) fn lock(
    kind: &'static str,
    address: usize,
    write: bool,
    readers: usize,
    writer: bool,
    target: Option<&TaskControlBlock>,
) {
    if ACTIVE.load(Ordering::Relaxed) != 2 {
        return;
    }
    let actor = target.map_or_else(Actor::current, Actor::task);
    let mut trace = TRACE.exclusive_access();
    let next_id = trace.locks.len() + 1;
    let lock_id = *trace.locks.entry(address).or_insert(next_id);
    trace.push(
        actor,
        Event::Lock {
            kind,
            lock_id,
            write,
            readers,
            writer,
        },
    );
}

fn group_case() -> bool {
    matches!(ACTIVE.load(Ordering::Relaxed), 4 | 9)
}

pub(crate) fn syscall_enter(number: usize) {
    if number == 64 && group_case() {
        TRACE.exclusive_access().push(
            Actor::current(),
            Event::Syscall {
                kind: "sys_enter",
                ret: None,
            },
        );
    }
}

pub(crate) fn syscall_exit(number: usize, result: isize) {
    if number == 64 && group_case() {
        TRACE.exclusive_access().push(
            Actor::current(),
            Event::Syscall {
                kind: "sys_exit",
                ret: Some(result),
            },
        );
    }
}

pub(crate) fn yielding() {
    if group_case() {
        let actor = Actor::current();
        if actor.syscall == 64 {
            TRACE.exclusive_access().push(
                actor,
                Event::Syscall {
                    kind: "yield",
                    ret: None,
                },
            );
        }
    }
}

impl fmt::Display for Event {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Disk {
                kind,
                block,
                region,
                header,
                count,
                completed,
                ok,
                image,
            } => {
                write!(f, "event={kind} block=")?;
                match block {
                    Some(id) => write!(f, "{id}")?,
                    None => write!(f, "na")?,
                }
                write!(
                    f,
                    " region={} header={} count={count} completed={completed} ok={}",
                    region.name(),
                    header.name(),
                    usize::from(*ok)
                )?;
                if let Header::Commit { targets, len } = header {
                    write!(f, " targets={}", targets[0])?;
                    for target in &targets[1..*len] {
                        write!(f, ",{target}")?;
                    }
                }
                if let Some(bytes) = image {
                    write!(f, " image=")?;
                    for byte in bytes.iter() {
                        write!(f, "{byte:02x}")?;
                    }
                }
            }
            Self::Lock {
                kind,
                lock_id,
                write,
                readers,
                writer,
            } => write!(
                f,
                "event={kind} lock_id={lock_id} mode={} readers={readers} writer={}",
                if *write { "write" } else { "read" },
                usize::from(*writer)
            )?,
            Self::Syscall { kind, ret } => {
                write!(f, "event={kind}")?;
                if let Some(ret) = ret {
                    write!(f, " ret={ret}")?;
                }
            }
        }
        Ok(())
    }
}
