//! Timer-driven test task feed for 411, using process ownership.

use crate::sync::UPSafeCell;
use crate::task::{current_process, current_user_token, ProcessControlBlock};
use alloc::sync::{Arc, Weak};
use alloc::vec::Vec;
use lazy_static::lazy_static;

#[repr(C)]
#[derive(Clone, Copy)]
struct FeedSpec {
    app_name_ptr: u64,
    start_delay_us: u64,
    period_us: u64,
    count: u64,
}

struct FeedPlan {
    elf: &'static [u8],
    parent: Weak<ProcessControlBlock>,
    next_due_us: usize,
    period_us: usize,
    remaining: usize,
}

lazy_static! {
    static ref PLANS: UPSafeCell<Vec<FeedPlan>> = unsafe { UPSafeCell::new(Vec::new()) };
}

pub(super) fn feed_from_user(ptr: usize) -> isize {
    let token = current_user_token();
    let mut data = [0; core::mem::size_of::<FeedSpec>()];
    if ptr == 0 || !crate::mm::read_user_bytes(token, ptr, &mut data) {
        return -1;
    }
    let spec = unsafe { core::ptr::read_unaligned(data.as_ptr().cast::<FeedSpec>()) };
    if !(1..=4096).contains(&spec.count) {
        return -1;
    }
    let Some(next_due_us) = crate::timer::get_time_us().checked_add(spec.start_delay_us as usize)
    else {
        return -1;
    };
    let Some(name) = crate::mm::read_user_cstr(token, spec.app_name_ptr as *const u8, 256) else {
        return -1;
    };
    let Some(elf) = crate::loader::get_app_data_by_name(name.as_str()) else {
        return -1;
    };
    let parent = current_process();
    parent.inner_exclusive_access().last_feed_pid = None;
    PLANS.exclusive_access().push(FeedPlan {
        elf,
        parent: Arc::downgrade(&parent),
        next_due_us,
        period_us: spec.period_us as usize,
        remaining: spec.count as usize,
    });
    0
}

pub(super) fn feed_stop() {
    let process = current_process();
    PLANS
        .exclusive_access()
        .retain(|plan| plan.parent.as_ptr() != Arc::as_ptr(&process));
}

/// Dispatch due test feed plans before timer scheduling and when the CPU is idle.
pub(crate) fn poll_due(now: usize) {
    let mut plans = PLANS.exclusive_access();
    plans.retain_mut(|plan| {
        let Some(parent) = plan.parent.upgrade() else {
            return false;
        };
        if parent.inner_exclusive_access().exiting.is_some() {
            return false;
        }
        if plan.next_due_us > now {
            return true;
        }
        let count = if plan.period_us == 0 {
            plan.remaining
        } else {
            1
        };
        for _ in 0..count {
            let child = ProcessControlBlock::new(plan.elf);
            let pid = child.getpid();
            parent.attach_child(&child);
            parent.inner_exclusive_access().last_feed_pid = Some(pid);
            super::thread_trace::push(
                (pid, 0),
                now,
                super::thread_trace::Event::Feed {
                    parent_pid: parent.getpid(),
                },
            );
            child.start();
        }
        plan.remaining -= count;
        plan.next_due_us = now.saturating_add(plan.period_us);
        plan.remaining != 0
    });
}
