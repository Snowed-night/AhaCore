//! 统一旁路评测框架（AhaCore Lab 1）。
//!
//! 本模块是 OJ 评测机的**只读基座**：在 `lab1`（学生起点）与 `lab1_answer`
//! （参考实现）两个分支上必须**逐字节完全一致**，因此这里只允许出现与具体
//! 调度算法、COW 实现无关的通用观测逻辑：
//!
//! * 任务级账本按 PID 自行维护，不依赖 `TaskControlBlock` 的任何字段；
//! * 所有层级/配额信息由调用方以基本类型传入，eval 不感知 MLFQ 细节；
//! * 物理帧统计通过 `frame_allocator` 的钩子旁路采集；
//! * 内核写回（`sys_get_time` / `sys_waitpid` / `sys_read` / `410`）的 COW
//!   分离次数在只读的 `syscall` 包装层观测，**不侵入学生代码**。
//!
//! 对外暴露三个评测系统调用：
//!
//! | 号 | 名称 | 语义 |
//! |----|------|------|
//! | 410 | `SYSCALL_WAITPID_STAT` | 回收子进程并写回 `TaskSchedStat` |
//! | 411 | `SYSCALL_SCHED_METRICS` | 全局调度指标 / FEED / PARK / TRACE / BENCH |
//! | 412 | `SYSCALL_MEM_STAT` | 物理帧与 COW 缺页统计 |

mod feed;
mod mem_stat;
mod sched_stat;
mod trace;

use core::arch::asm;

pub use feed::poll_due;
pub use mem_stat::{
    observe_cow_fault, observe_kwrite_cow, on_alloc, on_dealloc, MemCowStat,
};
pub use sched_stat::{
    forget, init_window, on_add, on_exit, on_fetch, on_fetch_miss, on_park, on_requeue,
    on_timer_irq, on_wake, on_yield, record_overrun, take_exit_stat, FetchBenchResult,
    GlobalSchedMetrics, SelfSched, TaskSchedStat,
};
pub use trace::SchedTraceEntry;

/// 回收子进程并写回调度统计（`(pid, exit_code_ptr, stat_ptr) -> isize`）。
pub const SYSCALL_WAITPID_STAT: usize = 410;
/// 调度指标与评测控制（`(cmd, arg1, arg2) -> isize`）。
pub const SYSCALL_SCHED_METRICS: usize = 411;
/// 内存与 COW 统计（`(cmd, stat_ptr) -> isize`）。
pub const SYSCALL_MEM_STAT: usize = 412;

/// `411` 命令：读取 [`GlobalSchedMetrics`]。
pub const SCHED_CMD_READ: usize = 0;
/// `411` 命令：清零全局计数并重置窗口起点。
pub const SCHED_CMD_RESET: usize = 1;
/// `411` 命令：独立调度器实例上的 `enqueue + fetch` 微基准。
pub const SCHED_CMD_BENCH_FETCH: usize = 2;
/// `411` 命令：登记 FEED 短任务投喂计划。
pub const SCHED_CMD_FEED: usize = 3;
/// `411` 命令：取消未完成的 FEED 计划。
pub const SCHED_CMD_FEED_STOP: usize = 4;
/// `411` 命令：调用者静默挂起指定微秒数。
pub const SCHED_CMD_PARK: usize = 5;
/// `411` 命令：轨迹环形缓冲区开关（`arg1`：0 关 / 1 开 / 2 清空 / 3 设最小片段时长）。
pub const SCHED_CMD_TRACE_CTL: usize = 6;
/// `411` 命令：拷出并消费轨迹环形缓冲区。
pub const SCHED_CMD_TRACE_READ: usize = 7;
/// `411` 命令：读取调用者自身的实时调度状态。
pub const SCHED_CMD_SELF: usize = 8;

/// `412` 命令：读取 [`MemCowStat`]。
pub const MEM_CMD_READ: usize = 0;
/// `412` 命令：清零统计并重置最低可用帧水位。
pub const MEM_CMD_RESET: usize = 1;

/// 允许 U 态直接执行 `rdcycle` / `rdtime` / `rdinstret`。
///
/// 内核在启动阶段把 `scounteren` 的 `CY`/`TM`/`IR` 三位置 1；若 RustSBI 的
/// M 态 `mcounteren` 仍然拦截，U 态会收到 `IllegalInstruction`，此时微基准
/// 应改用 S 态 `eval` 读取（本模块的 [`read_instret`] / [`read_cycle`]）。
pub fn init_counters() {
    unsafe {
        asm!("csrw scounteren, {0}", in(reg) 0b111usize, options(nomem, nostack));
    }
}

/// S 态读取已执行指令数（`rdinstret`）。
#[inline]
pub fn read_instret() -> u64 {
    let value: u64;
    unsafe {
        asm!("rdinstret {0}", out(reg) value, options(nomem, nostack));
    }
    value
}

/// S 态读取周期数（`rdcycle`）。
#[inline]
pub fn read_cycle() -> u64 {
    let value: u64;
    unsafe {
        asm!("rdcycle {0}", out(reg) value, options(nomem, nostack));
    }
    value
}

/// S 态读取 10MHz 硬件时钟（`rdtime`）。
#[inline]
pub fn read_time() -> u64 {
    crate::timer::get_time() as u64
}

/// 把任意 `#[repr(C)]` 值按字节写回用户空间。
///
/// 写回统一经过 [`crate::mm::MemorySet::copy_to_user`]，因此跨页与 COW
/// 共享页语义与业务系统调用完全一致。
fn copy_out<T: Copy>(ptr: usize, value: &T) -> bool {
    if ptr == 0 {
        return false;
    }
    let bytes = unsafe {
        core::slice::from_raw_parts((value as *const T) as *const u8, core::mem::size_of::<T>())
    };
    let Some(task) = crate::task::current_task() else {
        return false;
    };
    let mut inner = task.inner_exclusive_access();
    inner.memory_set.copy_to_user(ptr, bytes)
}

/// `SYSCALL_WAITPID_STAT(410)`：语义与 `sys_waitpid` 一致。
///
/// * `-1`：无此子进程；
/// * `-2`：子进程尚未退出；
/// * `>0`：实际回收到的子进程 PID。
///
/// 成功时先写回 `exit_code` 与 [`TaskSchedStat`]，写回成功后才释放子进程 PCB。
pub fn sys_waitpid_stat(pid: isize, exit_code_ptr: *mut i32, stat_ptr: *mut TaskSchedStat) -> isize {
    let Some(task) = crate::task::current_task() else {
        return -1;
    };
    let mut inner = task.inner_exclusive_access();
    if !inner
        .children
        .iter()
        .any(|child| pid == -1 || pid as usize == child.getpid())
    {
        return -1;
    }
    let found = inner.children.iter().enumerate().find(|(_, child)| {
        child.inner_exclusive_access().is_zombie() && (pid == -1 || pid as usize == child.getpid())
    });
    let Some((index, _)) = found else {
        return -2;
    };
    let child_pid = inner.children[index].getpid();
    let exit_code = inner.children[index].inner_exclusive_access().exit_code;
    if !inner
        .memory_set
        .copy_to_user(exit_code_ptr as usize, &exit_code.to_ne_bytes())
    {
        return -1;
    }
    let stat = sched_stat::take_exit_stat(child_pid).unwrap_or_default();
    // 注意：此处已持有父进程 `inner` 守卫，不能再走 `copy_out()`（会二次借用
    // 当前 TCB 触发 BorrowMutError），必须直接经 `inner.memory_set` 写回。
    let stat_bytes = unsafe {
        core::slice::from_raw_parts(
            (&stat as *const TaskSchedStat) as *const u8,
            core::mem::size_of::<TaskSchedStat>(),
        )
    };
    if stat_ptr as usize == 0 || !inner.memory_set.copy_to_user(stat_ptr as usize, stat_bytes) {
        return -1;
    }
    let child = inner.children.remove(index);
    drop(child);
    child_pid as isize
}

/// `SYSCALL_SCHED_METRICS(411)` 分发。
pub fn sys_sched_metrics(cmd: usize, arg1: usize, arg2: usize) -> isize {
    match cmd {
        SCHED_CMD_READ => {
            let metrics = sched_stat::read_global();
            if copy_out(arg1, &metrics) {
                0
            } else {
                -1
            }
        }
        SCHED_CMD_RESET => {
            sched_stat::reset_global();
            0
        }
        SCHED_CMD_BENCH_FETCH => {
            let result = bench_fetch(arg1, 10_000);
            if copy_out(arg2, &result) {
                0
            } else {
                -1
            }
        }
        SCHED_CMD_FEED => feed::feed_from_user(arg1),
        SCHED_CMD_FEED_STOP => {
            feed::feed_stop();
            0
        }
        SCHED_CMD_PARK => feed::park_current(arg1),
        SCHED_CMD_TRACE_CTL => {
            trace::control(arg1, arg2);
            0
        }
        SCHED_CMD_TRACE_READ => trace::read_out(arg1, arg2),
        SCHED_CMD_SELF => {
            let Some(pid) = crate::task::current_task().map(|task| task.getpid()) else {
                return -1;
            };
            // 快速路径：arg1 == 0 时直接以返回值给出实时累计运行微秒，
            // 免除 copy_out 写回，让 burn_cpu_us() 的轮询足够便宜。
            if arg1 == 0 {
                return sched_stat::self_total_run_us(pid) as isize;
            }
            let status = sched_stat::self_sched(pid);
            if copy_out(arg1, &status) {
                0
            } else {
                -1
            }
        }
        _ => -1,
    }
}

/// `SYSCALL_MEM_STAT(412)` 分发。
pub fn sys_mem_stat(cmd: usize, stat_ptr: *mut MemCowStat) -> isize {
    match cmd {
        MEM_CMD_READ => {
            let stat = mem_stat::read();
            if copy_out(stat_ptr as usize, &stat) {
                0
            } else {
                -1
            }
        }
        MEM_CMD_RESET => {
            mem_stat::reset();
            0
        }
        _ => -1,
    }
}

/// 可插拔的就绪队列选队微基准接口。
///
/// 由各分支的 `task::manager` 为当前编译生效的调度器实现，从而保证本文件在
/// `lab1` 与 `lab1_answer` 上逐字节一致。
pub trait BenchScheduler {
    /// 新建一个独立的调度器实例。
    fn new() -> Self;
    /// 把任务放入就绪队列队尾。
    fn enqueue(&mut self, task: alloc::sync::Arc<crate::task::TaskControlBlock>);
    /// 选出下一个应当运行的任务。
    fn fetch(&mut self) -> Option<alloc::sync::Arc<crate::task::TaskControlBlock>>;
}

/// 在独立调度器实例上执行 `iters` 次 `enqueue + fetch` 并统计指令数与周期数。
///
/// 队列长度恒为 `n`：`Stride` 每次遍历整个队列求最小值（`O(n)`），`MLFQ` 只
/// 检查至多 3 个队列队首（`O(1)`）。
pub fn measure_bench<S: BenchScheduler>(n: usize, iters: usize) -> (u64, u64) {
    let dummy = crate::task::INITPROC.clone();
    let mut scheduler = S::new();
    for _ in 0..n {
        scheduler.enqueue(dummy.clone());
    }
    let instret_start = read_instret();
    let cycle_start = read_cycle();
    for _ in 0..iters {
        scheduler.enqueue(dummy.clone());
        let _ = scheduler.fetch();
    }
    let instret = read_instret().saturating_sub(instret_start);
    let cycles = read_cycle().saturating_sub(cycle_start);
    (instret, cycles)
}

/// 就绪队列选队复杂度微基准（`Stride O(n)` vs `MLFQ O(1)`）。
///
/// 以 `rdinstret` 为主判据、`rdcycle` 为辅报统计总开销。
pub fn bench_fetch(n: usize, iters: usize) -> FetchBenchResult {
    let n = n.clamp(1, 4096);
    let iters = iters.clamp(1, 1_000_000);
    let (total_instret, total_cycles) =
        measure_bench::<crate::task::ActiveBenchScheduler>(n, iters);
    FetchBenchResult {
        algo: crate::config::SCHED_ALGO_ID as u64,
        n: n as u64,
        iters: iters as u64,
        total_instret,
        avg_instret: total_instret / iters as u64,
        total_cycles,
        avg_cycles: total_cycles / iters as u64,
    }
}
