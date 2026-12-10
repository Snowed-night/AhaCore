//! Observe logical block operations and actual VirtIO queue activity.

use crate::sync::UPSafeCell;
use crate::task::{current_task, wakeup_task, TaskControlBlock};
use alloc::{collections::BTreeMap, sync::Arc, vec::Vec};
use core::ptr::write_volatile;
use lazy_static::lazy_static;
use virtio_drivers::{set_block_observer, BlockEvent, RequestKind};

type Key = (usize, usize);
const CAPACITY: usize = 6144;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Metrics {
    logical_read_blocks: u64,
    logical_write_blocks: u64,
    logical_write_batches: u64,
    logical_flushes: u64,
    virtio_read_publishes: u64,
    virtio_write_publishes: u64,
    virtio_flush_publishes: u64,
    virtio_notify_cnt: u64,
    virtio_completed_cnt: u64,
    virtio_error_cnt: u64,
    virtio_max_in_flight: u64,
    virtio_max_batch_per_notify: u64,
    virtio_desc_backpressure_cnt: u64,
    virtio_free_desc_now: u64,
    ext_irq_cnt: u64,
    ext_irq_ticks: u64,
    io_block_cnt: u64,
    io_wakeup_cnt: u64,
    io_mode: u64,
}
const _: () = assert!(core::mem::size_of::<Metrics>() == 152);

#[derive(Clone, Copy, Default)]
struct Actor { key: Key, call: usize }

impl Actor {
    fn current() -> Self {
        current_task().map_or_else(Self::default, |task| Self {
            key: task.key(),
            call: task.active_syscall().map_or(0, |(_, call)| call),
        })
    }
}

#[derive(Clone, Copy)]
struct Request { token: u16, kind: RequestKind, sector: u32, actor: Actor }

struct Event {
    name: &'static str, request: Request, free: u64,
    in_flight: usize, count: usize, ok: bool,
}

struct Held { sector: u32, doorbell: usize, until: usize, readers: usize }

#[derive(Default)]
struct Order {
    pid: usize, old: Option<Arc<TaskControlBlock>>, payload: bool,
    staged: bool, release_writer: bool, deadline: usize,
}

struct State {
    m: Metrics, trace: Vec<Event>, case: usize, overflow: bool,
    scopes: BTreeMap<Key, (RequestKind, u32)>,
    flying: BTreeMap<u16, Request>, submitted: BTreeMap<usize, Request>,
    unnotified: usize, batch_total: usize, batch_issued: usize, batch_fail: usize,
    read_fail: Option<u32>, injected: Option<usize>, held: Option<Held>, order: Order,
}

impl State {
    fn new() -> Self {
        Self {
            m: Metrics {
                virtio_free_desc_now: 16,
                io_mode: match option_env!("UTCORE_IO_MODE") {
                    Some("A") => 0,
                    Some("B") => 1,
                    _ => 2,
                },
                ..Metrics::default()
            },
            trace: Vec::with_capacity(CAPACITY),
            case: 0,
            overflow: false,
            scopes: BTreeMap::new(),
            flying: BTreeMap::new(),
            submitted: BTreeMap::new(),
            unnotified: 0,
            batch_total: 0,
            batch_issued: 0,
            batch_fail: 0,
            read_fail: None,
            injected: None,
            held: None,
            order: Order::default(),
        }
    }

    fn event(&mut self, name: &'static str, request: Request, count: usize, ok: bool) {
        if self.case == 0 {
            return;
        }
        if self.trace.len() == CAPACITY {
            self.overflow = true;
            return;
        }
        self.trace.push(Event {
            name, request, free: self.m.virtio_free_desc_now,
            in_flight: self.flying.len(), count, ok,
        });
    }

    fn notify(&mut self, actor: Actor) {
        self.m.virtio_notify_cnt += 1;
        self.m.virtio_max_batch_per_notify = self.m.virtio_max_batch_per_notify.max(self.unnotified as u64);
        let count = core::mem::take(&mut self.unnotified);
        self.event("notify", mark(actor), count, true);
    }
}

lazy_static! {
    static ref IO: UPSafeCell<State> = unsafe { UPSafeCell::new(State::new()) };
}

fn label(kind: RequestKind) -> &'static str {
    match kind {
        RequestKind::Read => "read",
        RequestKind::Write => "write",
        RequestKind::Flush => "flush",
    }
}

fn mark(actor: Actor) -> Request {
    Request { token: u16::MAX, kind: RequestKind::Flush, sector: 0, actor }
}

fn block_event(event: BlockEvent) -> bool {
    let actor = Actor::current();
    let mut state = IO.exclusive_access();
    match event {
        BlockEvent::Publish(id, token, kind, sector, free) => {
            let request = Request { token, kind, sector, actor };
            state.flying.insert(token, request);
            state.submitted.insert(id, request);
            state.unnotified += 1;
            state.m.virtio_free_desc_now = free as u64;
            state.m.virtio_max_in_flight = state.m.virtio_max_in_flight.max(state.flying.len() as u64);
            match kind {
                RequestKind::Read => {
                    state.m.virtio_read_publishes += 1;
                    if state.read_fail == Some(sector) {
                        state.read_fail = None;
                        state.injected = Some(id);
                    }
                }
                RequestKind::Write => {
                    state.m.virtio_write_publishes += 1;
                    if state.batch_total != 0 {
                        state.batch_issued += 1;
                        if state.batch_fail == state.batch_issued {
                            state.batch_fail = 0;
                            state.injected = Some(id);
                        }
                    }
                }
                RequestKind::Flush => state.m.virtio_flush_publishes += 1,
            }
            state.event("publish", request, 1, true);
        }
        BlockEvent::Complete(token, free) => {
            state.m.virtio_free_desc_now = free as u64;
            if let Some(request) = state.flying.remove(&token) {
                state.m.virtio_completed_cnt += 1;
                state.event("complete", request, 1, true);
            }
        }
        BlockEvent::Notify(address) => {
            let held = state.held.as_ref().is_some_and(|held| held.doorbell != 0 ||
                state.flying.values().any(|r| r.kind == RequestKind::Read && r.sector == held.sector));
            if held {
                let target = state.held.as_mut().unwrap();
                if target.doorbell == 0 {
                    target.doorbell = address;
                    target.until = crate::timer::get_time_us() + 10_000;
                }
                return true;
            }
            state.notify(actor);
        }
        BlockEvent::Available(free) => {
            state.m.virtio_free_desc_now = free as u64;
            if free < 3 && state.batch_total > state.batch_issued {
                state.m.virtio_desc_backpressure_cnt += 1;
                state.event("backpressure", mark(actor), 1, true);
            }
        }
        BlockEvent::Result(id, ok, old) => {
            let injected = state.injected == Some(id);
            if injected {
                state.injected = None;
            }
            if !ok || injected {
                state.m.virtio_error_cnt += 1;
            }
            if let Some(request) = state.submitted.remove(&id) {
                if old && state.order.pid == request.actor.key.0 && request.actor.key.1 == 2 {
                    state.order.payload = true;
                }
                state.event("result", request, 1, ok && !injected);
            }
            return injected;
        }
    }
    false
}

/// Install the observer before mounting the device.
pub(crate) fn register() {
    set_block_observer(block_event);
}

/// Authorize hooks for the embedded course probes.
pub(crate) fn is_test_image(elf: &[u8]) -> bool {
    [
        "ch5b_io_stage1", "ch5b_io_stage2", "ch5b_io_stage3",
        "ch5b_lab4_perf", "ch5b_fs_read_after_write",
    ].iter().any(|name| crate::loader::get_app_data_by_name(name)
        .is_some_and(|embedded| core::ptr::eq(embedded, elf)))
}

fn trusted() -> bool {
    current_task().filter(|task| task.tid == 0)
        .and_then(|task| task.process.upgrade())
        .is_some_and(|process| process.inner_exclusive_access().io_test_image())
}

/// Open a logical device operation around the real driver call.
pub(crate) fn begin(kind: RequestKind, sector: u32, count: usize, batch: bool) {
    let actor = Actor::current();
    let mut state = IO.exclusive_access();
    state.scopes.insert(actor.key, (kind, sector));
    match kind {
        RequestKind::Read => {
            state.m.logical_read_blocks += 1;
            if let Some(held) = state.held.as_mut().filter(|held| held.sector == sector) {
                held.readers += 1;
            }
        }
        RequestKind::Write => {
            state.m.logical_write_blocks += count as u64;
            if batch {
                state.m.logical_write_batches += 1;
                state.batch_total = count;
                state.batch_issued = 0;
            }
        }
        RequestKind::Flush => state.m.logical_flushes += 1,
    }
    state.event(if batch { "upper_batch" } else { "upper" },
                Request { kind, sector, ..mark(actor) }, count, true);
}

/// Close the logical operation after the device call returns.
pub(crate) fn end(batch: bool, ok: bool) {
    let actor = Actor::current();
    let mut state = IO.exclusive_access();
    if let Some((kind, sector)) = state.scopes.remove(&actor.key) {
        state.event("upper_return", Request { kind, sector, ..mark(actor) }, 1, ok);
    }
    if batch {
        state.batch_total = 0;
        state.batch_fail = 0;
    }
}

/// Attribute a real blocked transition to a device operation.
pub(crate) fn schedule_block(key: Key, active: Option<(usize, usize)>) {
    wait_event(key, active, false);
}

/// Attribute a real wake to a device operation.
pub(crate) fn schedule_wake(key: Key, active: Option<(usize, usize)>) {
    wait_event(key, active, true);
}

fn wait_event(key: Key, active: Option<(usize, usize)>, waking: bool) {
    let mut state = IO.exclusive_access();
    if let Some(&(kind, sector)) = state.scopes.get(&key) {
        let actor = Actor { key, call: active.map_or(0, |(_, call)| call) };
        let event = if waking {
            state.m.io_wakeup_cnt += 1;
            "wake"
        } else {
            state.m.io_block_cnt += 1;
            "block"
        };
        state.event(event, Request { kind, sector, ..mark(actor) }, 1, true);
    }
}

/// Record an external interrupt and service time.
pub(crate) fn irq(ticks: u64) {
    let actor = Actor::current();
    let mut state = IO.exclusive_access();
    state.m.ext_irq_cnt += 1;
    state.m.ext_irq_ticks += ticks;
    state.event("irq", mark(actor), ticks as usize, true);
}

/// Defer the old-data reader of the dedicated order probe.
pub(crate) fn defer_wake(task: &Arc<TaskControlBlock>) -> bool {
    let key = task.key();
    let mut state = IO.exclusive_access();
    if state.order.pid != 0 && key == (state.order.pid, 2) && state.order.payload
        && state.order.old.is_none() && state.scopes.contains_key(&key)
    {
        state.order.payload = false;
        state.order.old = Some(Arc::clone(task));
        state.order.release_writer = true;
        state.event("order_old_completed", mark(Actor { key, call: 0 }), 1, true);
        return true;
    }
    false
}

/// Yield after staging a transaction, letting the course order probe run its older read.
pub(crate) fn transaction_yield() {
    let task = current_task();
    let mut state = IO.exclusive_access();
    let selected = task.as_ref().is_some_and(|t| {
        state.order.pid != 0 && t.key() == (state.order.pid, 1) && !state.order.staged
    });
    if selected {
        state.order.staged = true;
    }
    drop(state);
    if selected {
        let process = task.and_then(|task| task.process.upgrade()).unwrap();
        let semaphores = process.inner_exclusive_access().semaphore_list.clone();
        if let [ready, resume, _] = semaphores.as_slice() {
            ready.up();
            resume.down();
        }
    }
    crate::task::suspend_current_and_run_next();
}

/// Release deferred notifications and order-test waiters outside the driver borrow.
pub(crate) fn scheduler_poll() {
    let now = crate::timer::get_time_us();
    let (doorbell, writer, old) = {
        let mut state = IO.exclusive_access();
        let needed = match state.case { 41 => 1, 44 => 4, _ => 2 };
        let doorbell = if state.held.as_ref().is_some_and(|held| held.doorbell != 0
            && (held.readers >= needed || now >= held.until))
        {
            let held = state.held.take().unwrap();
            state.event("hold_release", mark(Actor::default()), held.readers, true);
            state.notify(Actor::default());
            held.doorbell
        } else {
            0
        };
        let writer = if core::mem::take(&mut state.order.release_writer) {
            state.order.old.as_ref().and_then(|task| task.process.upgrade())
        } else {
            None
        };
        let old = if now >= state.order.deadline { state.order.old.take() } else { None };
        (doorbell, writer, old)
    };
    if doorbell != 0 {
        unsafe { write_volatile(doorbell as *mut u32, 0) };
    }
    if let Some(process) = writer {
        let resume = process.inner_exclusive_access().semaphore_list.get(1).cloned();
        if let Some(resume) = resume {
            resume.up();
        }
    }
    if let Some(old) = old {
        wakeup_task(old);
    }
}

/// 415 snapshots, reset and targeted course-device injection.
pub(crate) fn syscall(cmd: usize, arg1: usize, arg2: usize) -> isize {
    match (cmd, arg1, arg2) {
        (0, ptr, 0) if ptr & 7 == 0 => {
            let metrics = IO.exclusive_access().m;
            if super::copy_out(ptr, &metrics) { 0 } else { -1 }
        }
        (1, 0, 0) => {
            let mut state = IO.exclusive_access();
            if !state.flying.is_empty() {
                return -1;
            }
            state.m = Metrics {
                virtio_free_desc_now: state.m.virtio_free_desc_now,
                io_mode: state.m.io_mode,
                ..Metrics::default()
            };
            0
        }
        (2, hook, value) if trusted() && value <= u32::MAX as usize => {
            let mut state = IO.exclusive_access();
            match hook {
                1 if state.held.is_none() => {
                    state.held = Some(Held { sector: value as u32, doorbell: 0, until: 0, readers: 0 });
                }
                2 if state.read_fail.is_none() => state.read_fail = Some(value as u32),
                3 if value != 0 && state.batch_fail == 0 => state.batch_fail = value,
                _ => return -1,
            }
            0
        }
        _ => -1,
    }
}

/// Start a fresh bounded trace requested by an official test binary.
pub(crate) fn trace_start(case: usize) -> isize {
    if !trusted() || !matches!(case, 11..=14 | 21..=24 | 31..=35 | 41..=45) {
        return -1;
    }
    let actor = Actor::current();
    let mut state = IO.exclusive_access();
    if state.case != 0 {
        return -1;
    }
    state.trace = Vec::with_capacity(CAPACITY);
    state.overflow = false;
    state.case = case;
    if case == 23 {
        state.order = Order {
            pid: actor.key.0,
            deadline: crate::timer::get_time_us() + 2_000_000,
            ..Order::default()
        };
    }
    0
}

/// Stop tracing and print the recorded events outside the observer borrow.
pub(crate) fn trace_dump() -> isize {
    if !trusted() {
        return -1;
    }
    let (case, entries, overflow, old) = {
        let mut state = IO.exclusive_access();
        let case = core::mem::take(&mut state.case);
        let order = core::mem::take(&mut state.order);
        (case, core::mem::take(&mut state.trace), state.overflow, order.old)
    };
    if let Some(old) = old {
        wakeup_task(old);
    }
    for (seq, entry) in entries.into_iter().enumerate() {
        let r = entry.request;
        println!("[TRACE] case={} seq={} event={} pid={} tid={} call={} kind={} sector={} token={} free={} in_flight={} count={} ok={}",
            case, seq, entry.name, r.actor.key.0, r.actor.key.1, r.actor.call, label(r.kind),
            r.sector, r.token, entry.free, entry.in_flight, entry.count, usize::from(entry.ok));
    }
    if overflow { -1 } else { 0 }
}
