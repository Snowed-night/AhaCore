//! Thread-level scheduler ledger shared by 410, 411, and 413.

use super::ipc_stat::{self, ThreadWaitStat};
use super::trace::{self, SchedTraceEntry};
use super::TaskKey;
use crate::sync::UPSafeCell;
use crate::timer::get_time_us;
use alloc::collections::{BTreeMap, VecDeque};
use core::sync::atomic::{AtomicU64, Ordering};
use lazy_static::lazy_static;

/// `410` 写回用户态的任务调度统计（共 14 × 8 = 112 字节）。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct TaskSchedStat {
    /// 子进程 PID。
    pub pid: u64,
    /// 首次进入就绪队列的微秒时间戳。
    pub created_us: u64,
    /// 首次被调度运行的微秒时间戳。
    pub first_run_us: u64,
    /// 退出时刻微秒时间戳。
    pub finished_us: u64,
    /// 累计实际占用 CPU 的总微秒数（含最后一段退出结算）。
    pub total_run_us: u64,
    /// 累计处于就绪队列等待调度的总微秒数。
    pub total_wait_us: u64,
    /// 单次连续在就绪队列等待的最长微秒数（防饥饿核心指标）。
    pub max_wait_us: u64,
    /// 退出前所处的队列层级（0/1/2）。
    pub final_level: u64,
    /// 主动调用 `sys_yield` 的次数。
    pub yield_cnt: u64,
    /// 观察到的从高层降入低层的累计次数。
    pub demote_cnt: u64,
    /// 被更高优先级抢占放回本级队首的累计次数。
    pub preempt_cnt: u64,
    /// 在全局周期提升中被提拔回 Q0 的累计次数。
    pub boost_cnt: u64,
    /// 被调度器选中切入运行的总次数。
    pub dispatch_cnt: u64,
    /// 进程退出码（符号扩展为 `i64`）。
    pub exit_code: i64,
}

/// `411 cmd=0` 写回用户态的全局调度指标。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct GlobalSchedMetrics {
    /// 全局调度切换（换入新任务）总次数。
    pub ctx_switch_cnt: u64,
    /// 调度器 `fetch()` 调用总次数。
    pub fetch_cnt: u64,
    /// 正常调度路径 `fetch()` 累计已执行指令数。
    pub fetch_total_instret: u64,
    /// 正常调度路径 `fetch()` 累计 CPU 周期数。
    pub fetch_total_cycles: u64,
    /// 时钟中断触发总次数。
    pub timer_irq_cnt: u64,
    /// 时钟中断处理累计耗时（10MHz 硬件 tick 数）。
    pub timer_irq_ticks: u64,
    /// 累计配额超支微秒数。
    pub total_overrun_us: u64,
    /// 单次最大配额超支微秒数。
    pub max_overrun_us: u64,
    /// 记录到超支事件的样本次数。
    pub overrun_samples: u64,
    /// 上次 `RESET` 的微秒时间戳。
    pub window_start_us: u64,
    /// 窗口内已退出完成任务总数。
    pub completed_tasks: u64,
    /// 当前编译调度算法：0=rr，1=stride，2=mlfq。
    pub sched_algo: u64,
    /// 当前编译时钟频率（Hz）。
    pub timer_hz: u64,
    /// 当前编译全局提升周期（微秒，0 表示关闭）。
    pub boost_us: u64,
}

/// `411 cmd=2` 写回用户态的选队微基准结果。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct FetchBenchResult {
    /// 调度算法：0=rr，1=stride，2=mlfq。
    pub algo: u64,
    /// 队列规模 N。
    pub n: u64,
    /// 固定迭代次数。
    pub iters: u64,
    /// 总执行指令数（主判据）。
    pub total_instret: u64,
    /// 单次平均执行指令数。
    pub avg_instret: u64,
    /// 总周期数（辅助）。
    pub total_cycles: u64,
    /// 单次平均周期数。
    pub avg_cycles: u64,
}

/// `411 cmd=8` 写回用户态的调用者实时调度状态。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct SelfSched {
    /// 截止调用瞬间的实时累计运行微秒（含当前未切出片段）。
    pub total_run_us: u64,
    /// 当前所在层级（0/1/2）。
    pub level: u64,
    /// 当前累计被调度次数。
    pub dispatch_cnt: u64,
}

struct Ledger {
    sched: TaskSchedStat,
    wait: ThreadWaitStat,
    running_since: Option<u64>,
    segment_start: u64,
    segment_level: u64,
    ready_since: Option<u64>,
    pending_wake: Option<(u64, u64)>,
}

impl Ledger {
    fn new(key: TaskKey, level: usize, now: u64) -> Self {
        Self {
            sched: TaskSchedStat {
                pid: key.0 as u64,
                created_us: now,
                final_level: level as u64,
                ..TaskSchedStat::default()
            },
            wait: ThreadWaitStat::new(key),
            running_since: None,
            segment_start: now,
            segment_level: level as u64,
            ready_since: Some(now),
            pending_wake: None,
        }
    }

    fn note_level(&mut self, level: usize) {
        let level = level as u64;
        if level > self.sched.final_level {
            self.sched.demote_cnt += 1;
        } else if level < self.sched.final_level {
            self.sched.boost_cnt += 1;
        }
        self.sched.final_level = level;
    }

    fn close_segment(&self, now: u64, out_kind: u64) {
        trace::push(SchedTraceEntry {
            pid: self.sched.pid,
            level: self.segment_level,
            start_us: self.segment_start,
            end_us: now,
            out_kind,
            cum_run_us: self.sched.total_run_us,
        });
    }

    fn total_run_us(&self) -> u64 {
        self.sched.total_run_us
            + self
                .running_since
                .map_or(0, |since| (get_time_us() as u64).saturating_sub(since))
    }

    fn wait_snapshot(&self) -> ThreadWaitStat {
        let mut stat = self.wait;
        stat.dispatch_cnt = self.sched.dispatch_cnt;
        stat.yield_cnt = self.sched.yield_cnt;
        stat.total_run_us = self.total_run_us();
        stat.final_level = self.sched.final_level;
        stat
    }
}

const EXIT_CAPACITY: usize = 4096;

lazy_static! {
    static ref LIVE: UPSafeCell<BTreeMap<TaskKey, Ledger>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
    static ref EXITED: UPSafeCell<VecDeque<(TaskKey, Ledger)>> =
        unsafe { UPSafeCell::new(VecDeque::new()) };
}

static CTX_SWITCH_CNT: AtomicU64 = AtomicU64::new(0);
static FETCH_CNT: AtomicU64 = AtomicU64::new(0);
static FETCH_TOTAL_INSTRET: AtomicU64 = AtomicU64::new(0);
static FETCH_TOTAL_CYCLES: AtomicU64 = AtomicU64::new(0);
static TIMER_IRQ_CNT: AtomicU64 = AtomicU64::new(0);
static TIMER_IRQ_TICKS: AtomicU64 = AtomicU64::new(0);
static TOTAL_OVERRUN_US: AtomicU64 = AtomicU64::new(0);
static MAX_OVERRUN_US: AtomicU64 = AtomicU64::new(0);
static OVERRUN_SAMPLES: AtomicU64 = AtomicU64::new(0);
static WINDOW_START_US: AtomicU64 = AtomicU64::new(0);
static COMPLETED_TASKS: AtomicU64 = AtomicU64::new(0);

pub(crate) fn on_add(key: TaskKey, level: usize, now: usize) {
    let mut exits = EXITED.exclusive_access();
    if let Some(index) = exits.iter().position(|(old_key, _)| *old_key == key) {
        exits.remove(index);
    }
    LIVE.exclusive_access()
        .insert(key, Ledger::new(key, level, now as u64));
}

pub(crate) fn on_fetch(instret_delta: u64, cycle_delta: u64) {
    FETCH_CNT.fetch_add(1, Ordering::Relaxed);
    FETCH_TOTAL_INSTRET.fetch_add(instret_delta, Ordering::Relaxed);
    FETCH_TOTAL_CYCLES.fetch_add(cycle_delta, Ordering::Relaxed);
}

pub(crate) fn on_dispatch(key: TaskKey, level: usize, now: usize) {
    CTX_SWITCH_CNT.fetch_add(1, Ordering::Relaxed);
    let now = now as u64;
    let mut ledgers = LIVE.exclusive_access();
    let Some(ledger) = ledgers.get_mut(&key) else {
        return;
    };
    ledger.note_level(level);
    if ledger.sched.dispatch_cnt == 0 {
        ledger.sched.first_run_us = now;
    }
    ledger.sched.dispatch_cnt += 1;
    if let Some(since) = ledger.ready_since.take() {
        let waited = now.saturating_sub(since);
        ledger.sched.total_wait_us += waited;
        ledger.sched.max_wait_us = ledger.sched.max_wait_us.max(waited);
    }
    if let Some((epoch, ready_us)) = ledger.pending_wake.take() {
        let delay = now.saturating_sub(ready_us);
        ledger.wait.max_wakeup_delay_us = ledger.wait.max_wakeup_delay_us.max(delay);
        ipc_stat::dispatch(key, epoch, ready_us, now);
    }
    ledger.segment_level = level as u64;
    ledger.segment_start = now;
    ledger.running_since = Some(now);
}

pub(crate) fn on_charge(key: TaskKey, elapsed: usize) {
    if let Some(ledger) = LIVE.exclusive_access().get_mut(&key) {
        ledger.sched.total_run_us += elapsed as u64;
        ledger.running_since = None;
    }
}

pub(crate) fn on_resume(key: TaskKey, now: usize) {
    if let Some(ledger) = LIVE.exclusive_access().get_mut(&key) {
        ledger.running_since = Some(now as u64);
    }
}

pub(crate) fn on_level(key: TaskKey, level: usize) {
    if let Some(ledger) = LIVE.exclusive_access().get_mut(&key) {
        ledger.note_level(level);
    }
}

pub(crate) fn on_requeue(key: TaskKey, level: usize, front: bool, now: usize) {
    if let Some(ledger) = LIVE.exclusive_access().get_mut(&key) {
        ledger.close_segment(now as u64, if front { 2 } else { 1 });
        ledger.sched.preempt_cnt += u64::from(front);
        ledger.note_level(level);
        ledger.ready_since = Some(now as u64);
    }
}

pub(crate) fn on_yield(key: TaskKey) {
    if let Some(ledger) = LIVE.exclusive_access().get_mut(&key) {
        ledger.sched.yield_cnt += 1;
    }
}

pub(crate) fn on_block(key: TaskKey, level: usize, now: usize) {
    ipc_stat::block();
    if let Some(ledger) = LIVE.exclusive_access().get_mut(&key) {
        ledger.close_segment(now as u64, 1);
        ledger.note_level(level);
        ledger.wait.block_cnt += 1;
    }
}

pub(crate) fn on_wake(key: TaskKey, level: usize, now: usize) {
    let epoch = ipc_stat::wake();
    if let Some(ledger) = LIVE.exclusive_access().get_mut(&key) {
        ledger.note_level(level);
        ledger.ready_since = Some(now as u64);
        ledger.pending_wake = Some((epoch, now as u64));
        ledger.wait.wakeup_cnt += 1;
    }
}

pub(crate) fn on_exit(key: TaskKey, level: usize, code: i32, now: usize) {
    COMPLETED_TASKS.fetch_add(1, Ordering::Relaxed);
    let Some(mut ledger) = LIVE.exclusive_access().remove(&key) else {
        return;
    };
    ledger.close_segment(now as u64, 0);
    ledger.note_level(level);
    ledger.sched.finished_us = now as u64;
    ledger.sched.exit_code = code as i64;
    ledger.pending_wake = None;
    ledger.wait.exited = 1;
    let mut exited = EXITED.exclusive_access();
    if exited.len() == EXIT_CAPACITY {
        exited.pop_front();
    }
    exited.push_back((key, ledger));
}

pub(super) fn exit_sched(key: TaskKey) -> Option<TaskSchedStat> {
    EXITED
        .exclusive_access()
        .iter()
        .rev()
        .find(|(id, _)| *id == key)
        .map(|(_, ledger)| ledger.sched)
}

pub(super) fn thread_stat(key: TaskKey) -> Option<ThreadWaitStat> {
    if let Some(ledger) = LIVE.exclusive_access().get(&key) {
        return Some(ledger.wait_snapshot());
    }
    EXITED
        .exclusive_access()
        .iter()
        .rev()
        .find(|(id, _)| *id == key)
        .map(|(_, ledger)| ledger.wait_snapshot())
}

pub(super) fn self_sched(key: TaskKey) -> Option<SelfSched> {
    LIVE.exclusive_access().get(&key).map(|ledger| SelfSched {
        total_run_us: ledger.total_run_us(),
        level: ledger.sched.final_level,
        dispatch_cnt: ledger.sched.dispatch_cnt,
    })
}

/// 记录一次配额超支（必须在扣减 `remaining_us` **之前**调用）。
pub fn record_overrun(elapsed_us: u64, remaining_us: u64) {
    let overrun = elapsed_us.saturating_sub(remaining_us);
    if overrun == 0 {
        return;
    }
    TOTAL_OVERRUN_US.fetch_add(overrun, Ordering::Relaxed);
    OVERRUN_SAMPLES.fetch_add(1, Ordering::Relaxed);
    MAX_OVERRUN_US.fetch_max(overrun, Ordering::Relaxed);
}

/// 记录一次时钟中断及其处理耗时（10MHz 硬件 tick）。
pub fn on_timer_irq(ticks: u64) {
    TIMER_IRQ_CNT.fetch_add(1, Ordering::Relaxed);
    TIMER_IRQ_TICKS.fetch_add(ticks, Ordering::Relaxed);
}

/// 读取全局调度指标（`411 cmd=0`）。
pub fn read_global() -> GlobalSchedMetrics {
    GlobalSchedMetrics {
        ctx_switch_cnt: CTX_SWITCH_CNT.load(Ordering::Relaxed),
        fetch_cnt: FETCH_CNT.load(Ordering::Relaxed),
        fetch_total_instret: FETCH_TOTAL_INSTRET.load(Ordering::Relaxed),
        fetch_total_cycles: FETCH_TOTAL_CYCLES.load(Ordering::Relaxed),
        timer_irq_cnt: TIMER_IRQ_CNT.load(Ordering::Relaxed),
        timer_irq_ticks: TIMER_IRQ_TICKS.load(Ordering::Relaxed),
        total_overrun_us: TOTAL_OVERRUN_US.load(Ordering::Relaxed),
        max_overrun_us: MAX_OVERRUN_US.load(Ordering::Relaxed),
        overrun_samples: OVERRUN_SAMPLES.load(Ordering::Relaxed),
        window_start_us: WINDOW_START_US.load(Ordering::Relaxed),
        completed_tasks: COMPLETED_TASKS.load(Ordering::Relaxed),
        sched_algo: 2,
        timer_hz: crate::timer::TICKS_PER_SEC as u64,
        boost_us: crate::task::BOOST_INTERVAL_US as u64,
    }
}

/// 清零全局计数并重置窗口起点（`411 cmd=1`）。
pub fn reset_global() {
    CTX_SWITCH_CNT.store(0, Ordering::Relaxed);
    FETCH_CNT.store(0, Ordering::Relaxed);
    FETCH_TOTAL_INSTRET.store(0, Ordering::Relaxed);
    FETCH_TOTAL_CYCLES.store(0, Ordering::Relaxed);
    TIMER_IRQ_CNT.store(0, Ordering::Relaxed);
    TIMER_IRQ_TICKS.store(0, Ordering::Relaxed);
    TOTAL_OVERRUN_US.store(0, Ordering::Relaxed);
    MAX_OVERRUN_US.store(0, Ordering::Relaxed);
    OVERRUN_SAMPLES.store(0, Ordering::Relaxed);
    COMPLETED_TASKS.store(0, Ordering::Relaxed);
    WINDOW_START_US.store(get_time_us() as u64, Ordering::Relaxed);
}

/// 初始化窗口起点（内核启动时调用一次）。
pub fn init_window() {
    WINDOW_START_US.store(get_time_us() as u64, Ordering::Relaxed);
}
