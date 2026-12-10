//! 任务级调度账本与全局调度指标。
//!
//! 账本按 PID 自行维护，**不依赖 `TaskControlBlock` 的任何字段**，因此本文件
//! 在 `lab1` 与 `lab1_answer` 两个分支上可以逐字节一致。层级变化（降级 / 提升）
//! 通过比对"上次登记层级"与"本次传入层级"自动识别，无需在学生代码的
//! `mlfq.rs` 内部插桩。

use super::trace::{self, SchedTraceEntry};
use crate::sync::UPSafeCell;
use crate::timer::get_time_us;
use alloc::collections::BTreeMap;
use alloc::vec::Vec;
use core::sync::atomic::{AtomicU64, Ordering};
use lazy_static::*;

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

/// 单个任务的内部账本。
struct Ledger {
    /// 任务 PID。
    pid: u64,
    /// 入队时间戳。
    created_us: u64,
    /// 首次运行时间戳。
    first_run_us: u64,
    /// 退出时间戳。
    finished_us: u64,
    /// 累计运行微秒。
    total_run_us: u64,
    /// 累计就绪等待微秒。
    total_wait_us: u64,
    /// 最长单次等待微秒。
    max_wait_us: u64,
    /// 最近一次登记的层级。
    level: u64,
    /// 当前运行片段所属层级。
    seg_level: u64,
    /// 当前运行片段起点（0 表示未在运行）。
    seg_start_us: u64,
    /// 就绪起点（`None` 表示不在就绪队列中）。
    ready_since_us: Option<u64>,
    /// 主动让出次数。
    yield_cnt: u64,
    /// 降级次数。
    demote_cnt: u64,
    /// 被抢占次数。
    preempt_cnt: u64,
    /// 被提升次数。
    boost_cnt: u64,
    /// 被调度次数。
    dispatch_cnt: u64,
}

impl Ledger {
    fn new(pid: u64, level: u64, now: u64) -> Self {
        Self {
            pid,
            created_us: now,
            first_run_us: 0,
            finished_us: 0,
            total_run_us: 0,
            total_wait_us: 0,
            max_wait_us: 0,
            level,
            seg_level: level,
            seg_start_us: 0,
            ready_since_us: Some(now),
            yield_cnt: 0,
            demote_cnt: 0,
            preempt_cnt: 0,
            boost_cnt: 0,
            dispatch_cnt: 0,
        }
    }

    /// 通过层级比对自动识别降级 / 提升。
    fn note_level(&mut self, level: u64) {
        if level > self.level {
            self.demote_cnt += 1;
        } else if level < self.level {
            self.boost_cnt += 1;
        }
        self.level = level;
    }

    /// 结束当前运行片段并写入轨迹环形缓冲区。
    fn close_segment(&mut self, now: u64, out_kind: u64) {
        if self.seg_start_us == 0 {
            return;
        }
        let start = self.seg_start_us;
        self.seg_start_us = 0;
        let end = now.max(start);
        self.total_run_us += end - start;
        trace::push(SchedTraceEntry {
            pid: self.pid,
            level: self.seg_level,
            start_us: start,
            end_us: end,
            out_kind,
            cum_run_us: self.total_run_us,
        });
    }
}

lazy_static! {
    /// 运行中任务的账本表。
    static ref LEDGERS: UPSafeCell<BTreeMap<usize, Ledger>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
    /// 已退出、等待 `410` 读取的统计表。
    static ref EXIT_STATS: UPSafeCell<BTreeMap<usize, TaskSchedStat>> =
        unsafe { UPSafeCell::new(BTreeMap::new()) };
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

/// 任务入队（`add_task`）时登记创建时刻。
pub fn on_add(pid: usize, level: usize) {
    let now = get_time_us() as u64;
    let mut ledgers = LEDGERS.exclusive_access();
    ledgers.insert(pid, Ledger::new(pid as u64, level as u64, now));
    // 防御性上限：异常堆积时丢弃最旧的运行中账本。
    if ledgers.len() > 4096 {
        if let Some(&oldest) = ledgers.keys().next() {
            ledgers.remove(&oldest);
        }
    }
}

/// 调度器 `fetch()` 命中任务并即将切入运行。
pub fn on_fetch(pid: usize, level: usize, instret_delta: u64, cycle_delta: u64) {
    FETCH_CNT.fetch_add(1, Ordering::Relaxed);
    FETCH_TOTAL_INSTRET.fetch_add(instret_delta, Ordering::Relaxed);
    FETCH_TOTAL_CYCLES.fetch_add(cycle_delta, Ordering::Relaxed);
    CTX_SWITCH_CNT.fetch_add(1, Ordering::Relaxed);

    let now = get_time_us() as u64;
    let mut ledgers = LEDGERS.exclusive_access();
    let ledger = ledgers
        .entry(pid)
        .or_insert_with(|| Ledger::new(pid as u64, level as u64, now));
    ledger.note_level(level as u64);
    if ledger.first_run_us == 0 {
        ledger.first_run_us = now;
    }
    ledger.dispatch_cnt += 1;
    if let Some(since) = ledger.ready_since_us.take() {
        let waited = now.saturating_sub(since);
        ledger.total_wait_us += waited;
        if waited > ledger.max_wait_us {
            ledger.max_wait_us = waited;
        }
    }
    ledger.seg_level = level as u64;
    ledger.seg_start_us = now;
}

/// 调度器 `fetch()` 未命中（无就绪任务）。
pub fn on_fetch_miss(instret_delta: u64, cycle_delta: u64) {
    FETCH_CNT.fetch_add(1, Ordering::Relaxed);
    FETCH_TOTAL_INSTRET.fetch_add(instret_delta, Ordering::Relaxed);
    FETCH_TOTAL_CYCLES.fetch_add(cycle_delta, Ordering::Relaxed);
}

/// 任务被重新放回就绪队列（`front=true` 表示被抢占回本级队首）。
pub fn on_requeue(pid: usize, level: usize, front: bool) {
    let now = get_time_us() as u64;
    let mut ledgers = LEDGERS.exclusive_access();
    let Some(ledger) = ledgers.get_mut(&pid) else {
        return;
    };
    ledger.close_segment(now, if front { 2 } else { 1 });
    if front {
        ledger.preempt_cnt += 1;
    }
    ledger.note_level(level as u64);
    ledger.ready_since_us = Some(now);
}

/// 任务主动让出 CPU（`sys_yield`）。
pub fn on_yield(pid: usize) {
    let mut ledgers = LEDGERS.exclusive_access();
    if let Some(ledger) = ledgers.get_mut(&pid) {
        ledger.yield_cnt += 1;
    }
}

/// 任务进入 `PARK` 静默挂起：结算片段但不计入就绪等待。
pub fn on_park(pid: usize) {
    let now = get_time_us() as u64;
    let mut ledgers = LEDGERS.exclusive_access();
    if let Some(ledger) = ledgers.get_mut(&pid) {
        ledger.close_segment(now, 1);
        ledger.ready_since_us = None;
    }
}

/// 任务从 `PARK` 唤醒重新入队。
pub fn on_wake(pid: usize, level: usize) {
    let now = get_time_us() as u64;
    let mut ledgers = LEDGERS.exclusive_access();
    let ledger = ledgers
        .entry(pid)
        .or_insert_with(|| Ledger::new(pid as u64, level as u64, now));
    ledger.note_level(level as u64);
    ledger.ready_since_us = Some(now);
}

/// 任务退出：结算最后一段并把统计归档到退出表，等待 `410` 读取。
pub fn on_exit(pid: usize, exit_code: i32) {
    let now = get_time_us() as u64;
    COMPLETED_TASKS.fetch_add(1, Ordering::Relaxed);
    let mut ledgers = LEDGERS.exclusive_access();
    let Some(mut ledger) = ledgers.remove(&pid) else {
        return;
    };
    ledger.close_segment(now, 0);
    ledger.finished_us = now;
    let stat = TaskSchedStat {
        pid: ledger.pid,
        created_us: ledger.created_us,
        first_run_us: ledger.first_run_us,
        finished_us: ledger.finished_us,
        total_run_us: ledger.total_run_us,
        total_wait_us: ledger.total_wait_us,
        max_wait_us: ledger.max_wait_us,
        final_level: ledger.level,
        yield_cnt: ledger.yield_cnt,
        demote_cnt: ledger.demote_cnt,
        preempt_cnt: ledger.preempt_cnt,
        boost_cnt: ledger.boost_cnt,
        dispatch_cnt: ledger.dispatch_cnt,
        exit_code: exit_code as i64,
    };
    let mut exits = EXIT_STATS.exclusive_access();
    exits.insert(pid, stat);
    if exits.len() > 4096 {
        if let Some(&oldest) = exits.keys().next() {
            exits.remove(&oldest);
        }
    }
}

/// 取走并消费某个已退出任务的统计（供 `410` 使用）。
pub fn take_exit_stat(pid: usize) -> Option<TaskSchedStat> {
    EXIT_STATS.exclusive_access().remove(&pid)
}

/// 子进程被普通 `sys_waitpid` 回收后丢弃其统计，避免退出表无限增长。
pub fn forget(pid: usize) {
    EXIT_STATS.exclusive_access().remove(&pid);
    LEDGERS.exclusive_access().remove(&pid);
}

/// 读取调用者自身的实时调度状态（`411 cmd=8`）。
pub fn self_sched(pid: usize) -> SelfSched {
    let now = get_time_us() as u64;
    let ledgers = LEDGERS.exclusive_access();
    let Some(ledger) = ledgers.get(&pid) else {
        return SelfSched::default();
    };
    let running = if ledger.seg_start_us == 0 {
        0
    } else {
        now.saturating_sub(ledger.seg_start_us)
    };
    SelfSched {
        total_run_us: ledger.total_run_us + running,
        level: ledger.level,
        dispatch_cnt: ledger.dispatch_cnt,
    }
}

/// 读取调用者自身的实时累计运行微秒（含当前未切出片段）。
///
/// 供 `411 cmd=8` 的"寄存器返回"快速路径使用：不经 `copy_out` 写回用户态，
/// 使 `burn_cpu_us()` 的轮询开销降到最低，避免每轮负载超调数百微秒。
pub fn self_total_run_us(pid: usize) -> u64 {
    let now = get_time_us() as u64;
    let ledgers = LEDGERS.exclusive_access();
    let Some(ledger) = ledgers.get(&pid) else {
        return 0;
    };
    let running = if ledger.seg_start_us == 0 {
        0
    } else {
        now.saturating_sub(ledger.seg_start_us)
    };
    ledger.total_run_us + running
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
        sched_algo: crate::config::SCHED_ALGO_ID as u64,
        timer_hz: crate::config::TIMER_HZ as u64,
        boost_us: crate::config::MLFQ_BOOST_US as u64,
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

/// 导出全部运行中账本的快照（仅用于调试诊断）。
#[allow(dead_code)]
pub fn debug_snapshot() -> Vec<(u64, u64)> {
    LEDGERS
        .exclusive_access()
        .values()
        .map(|ledger| (ledger.pid, ledger.total_run_us))
        .collect()
}
