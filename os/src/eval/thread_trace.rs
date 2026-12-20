//! Bounded thread scheduler trace. Exported to the serial log by 411.

use super::TaskKey;
use crate::sync::UPSafeCell;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicBool, Ordering};
use lazy_static::lazy_static;

const CAPACITY: usize = 4096;

/// One event from the scheduler's actual transition points.
pub(crate) enum Event {
    Charge {
        level: usize,
        before: usize,
        elapsed: usize,
        after: usize,
    },
    Enqueue {
        level: usize,
        remaining: usize,
        front: bool,
        reason: &'static str,
    },
    Dispatch {
        level: usize,
        remaining: usize,
    },
    Block {
        level: usize,
        remaining: usize,
    },
    Wake {
        level_before: usize,
        level_after: usize,
        remaining_before: usize,
        remaining_after: usize,
        blocked_at: usize,
        last_boost_us: usize,
    },
    Boost,
    Feed {
        parent_pid: usize,
    },
    Exit {
        level: usize,
        remaining: usize,
    },
}

struct Entry {
    key: TaskKey,
    time_us: usize,
    event: Event,
}

struct Trace {
    entries: Vec<Entry>,
    phase: usize,
    next_seq: usize,
    overflow: bool,
}

static ENABLED: AtomicBool = AtomicBool::new(false);

lazy_static! {
    static ref TRACE: UPSafeCell<Trace> = unsafe {
        UPSafeCell::new(Trace {
            entries: Vec::with_capacity(CAPACITY),
            phase: 0,
            next_seq: 0,
            overflow: false,
        })
    };
}

/// Capture a transition if the thread trace is active.
pub(crate) fn push(key: TaskKey, time_us: usize, event: Event) {
    if !ENABLED.load(Ordering::Relaxed) {
        return;
    }
    let mut trace = TRACE.exclusive_access();
    if trace.entries.len() == CAPACITY {
        trace.overflow = true;
        return;
    }
    trace.entries.push(Entry {
        key,
        time_us,
        event,
    });
}

pub(super) fn control(cmd: usize, arg: usize) {
    match cmd {
        0 => ENABLED.store(false, Ordering::Relaxed),
        1 => {
            TRACE.exclusive_access().phase = arg;
            ENABLED.store(true, Ordering::Relaxed);
        }
        2 => {
            let mut trace = TRACE.exclusive_access();
            trace.entries.clear();
            trace.next_seq = 0;
            trace.overflow = false;
        }
        _ => {}
    }
}

pub(super) fn dump() -> isize {
    let mut trace = TRACE.exclusive_access();
    if trace.overflow {
        return -1;
    }
    let phase = match trace.phase {
        1 => "demote",
        2 => "preempt",
        3 => "boost",
        4 => "same_epoch",
        _ => "default",
    };
    let start = trace.next_seq;
    let count = trace.entries.len();
    trace.next_seq += count;
    for (
        index,
        Entry {
            key: (pid, tid),
            time_us,
            event,
        },
    ) in trace.entries.drain(..).enumerate()
    {
        let seq = start + index;
        macro_rules! emit {
            ($name:literal, $fields:literal $(, $value:expr)*) => {
                crate::console::print(format_args!(
                    concat!(
                        "[TRACE] case=lab2_reg.r2 event=", $name,
                        " seq={} phase={} pid={} tid={} time_us={} ",
                        $fields, "\n"
                    ),
                    seq, phase, pid, tid, time_us $(, $value)*
                ))
            };
        }
        match event {
            Event::Charge { level, before, elapsed, after } => emit!(
                "charge", "level={} remaining_us_before={} run_us={} deducted_us={} remaining_us_after={} exhausted={}",
                level, before, elapsed, before - after, after, usize::from(after == 0)
            ),
            Event::Enqueue { level, remaining, front, reason } => emit!(
                "enqueue", "level={} remaining_us={} position={} reason={}",
                level, remaining, if front { "front" } else { "back" }, reason
            ),
            Event::Dispatch { level, remaining } => emit!(
                "dispatch", "level={} remaining_us={}",
                level, remaining
            ),
            Event::Block { level, remaining } => emit!(
                "block", "level={} remaining_us={} blocked_at={}",
                level, remaining, time_us
            ),
            Event::Wake { level_before, level_after, remaining_before, remaining_after, blocked_at, last_boost_us } => emit!(
                "wake", "level_before={} level_after={} remaining_us_before={} remaining_us_after={} blocked_at={} last_boost_us={}",
                level_before, level_after, remaining_before, remaining_after, blocked_at, last_boost_us
            ),
            Event::Boost => emit!(
                "boost", "last_boost_us={}",
                time_us
            ),
            Event::Feed { parent_pid } => emit!(
                "feed", "parent_pid={}",
                parent_pid
            ),
            Event::Exit { level, remaining } => emit!(
                "exit", "level={} remaining_us={}",
                level, remaining
            ),
        }
    }
    count as isize
}
