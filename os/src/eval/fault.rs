//! One injected allocation failure in the official S3A shared-memory test.

use crate::task::{current_task, ProcessControlBlock};
use core::sync::atomic::{AtomicUsize, Ordering};

const INACTIVE: usize = usize::MAX;
static OWNER_PID: AtomicUsize = AtomicUsize::new(INACTIVE);
static REMAINING: AtomicUsize = AtomicUsize::new(INACTIVE);

/// Whether these bytes are the official, embedded S3A test image.
pub(crate) fn is_test_image(elf: &[u8]) -> bool {
    crate::loader::get_app_data_by_name("ch5b_ipc_stage3")
        .is_some_and(|trusted| core::ptr::eq(trusted, elf))
}

fn official_process() -> Option<alloc::sync::Arc<ProcessControlBlock>> {
    let task = current_task()?;
    if task.tid != 0 {
        return None;
    }
    let process = task.process.upgrade()?;
    process
        .inner_exclusive_access()
        .stage3_test_image()
        .then_some(())?;
    Some(process)
}

pub(super) fn arm(start: usize, len: usize) -> isize {
    let Some(process) = official_process() else {
        return -1;
    };
    let mut inner = process.inner_exclusive_access();
    inner.allocation_fault = Some((start, len));
    inner.allocation_fault_hit = false;
    0
}

pub(super) fn hit() -> isize {
    official_process().map_or(-1, |process| {
        isize::from(process.inner_exclusive_access().allocation_fault_hit)
    })
}

/// Scope the failure to the registered 480 call by the official test thread.
pub(crate) fn with_shm_map_fault(start: usize, len: usize, call: impl FnOnce() -> isize) -> isize {
    let Some(process) = official_process() else {
        return call();
    };
    {
        let mut inner = process.inner_exclusive_access();
        if inner.allocation_fault != Some((start, len)) {
            drop(inner);
            return call();
        }
        inner.allocation_fault = None;
    }
    OWNER_PID.store(process.getpid(), Ordering::Relaxed);
    REMAINING.store(1, Ordering::Relaxed);
    let result = call();
    let hit = REMAINING.swap(INACTIVE, Ordering::Relaxed) == INACTIVE;
    OWNER_PID.store(INACTIVE, Ordering::Relaxed);
    process.inner_exclusive_access().allocation_fault_hit = hit;
    result
}

/// Block the second allocation attempt of a scoped official 480 call exactly once.
pub(crate) fn check_frame_failure() -> bool {
    let remaining = REMAINING.load(Ordering::Relaxed);
    if remaining == INACTIVE {
        return false;
    }
    let owner = OWNER_PID.load(Ordering::Relaxed);
    if !current_task().is_some_and(|task| task.tid == 0 && task.getpid() == owner) {
        return false;
    }
    if remaining == 0 {
        REMAINING.store(INACTIVE, Ordering::Relaxed);
        true
    } else {
        REMAINING.store(remaining - 1, Ordering::Relaxed);
        false
    }
}
