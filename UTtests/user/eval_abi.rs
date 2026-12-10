//! AhaCore Lab 1/2 评测 ABI（由 `UTtests/build_user.py` 注入到 `user/src/eval_abi.rs`）。
//!
//! 上游 `user/` 是不可修改的 git submodule，`user_lib` 中不存在 `410` / `411` /
//! `412` 的封装函数，因此所有自研测例统一通过 `#[path = "../eval_abi.rs"] mod eval_abi;`
//! 复用本模块的裸 `ecall` 封装与 `#[repr(C)]` 契约。
//!
//! 结构体布局必须与内核 `os/src/eval/` 中的定义逐字段一致。

#![allow(dead_code)]

use core::sync::atomic::{AtomicU8, Ordering};

/// 回收子进程并写回调度统计。
pub const SYSCALL_WAITPID_STAT: usize = 410;
/// 调度指标与评测控制。
pub const SYSCALL_SCHED_METRICS: usize = 411;
/// 内存与 COW 统计。
pub const SYSCALL_MEM_STAT: usize = 412;
/// 上游 `get_time`（微秒级 `TimeVal`）。
pub const SYSCALL_GET_TIME: usize = 169;

/// `411` 命令：读取全局调度指标。
pub const SCHED_READ: usize = 0;
/// `411` 命令：清零全局计数。
pub const SCHED_RESET: usize = 1;
/// `411` 命令：独立调度器选队微基准。
pub const SCHED_BENCH_FETCH: usize = 2;
/// `411` 命令：登记 FEED 投喂计划。
pub const SCHED_FEED: usize = 3;
/// `411` 命令：取消 FEED 计划。
pub const SCHED_FEED_STOP: usize = 4;
/// `411` 命令：静默挂起。
pub const SCHED_PARK: usize = 5;
/// `411` 命令：轨迹开关。
pub const SCHED_TRACE_CTL: usize = 6;
/// `411` 命令：读取轨迹。
pub const SCHED_TRACE_READ: usize = 7;
/// `411` 命令：读取自身实时调度状态。
pub const SCHED_SELF: usize = 8;

/// `412` 命令：读取内存统计。
pub const MEM_READ: usize = 0;
/// `412` 命令：清零内存统计。
pub const MEM_RESET: usize = 1;

/// 与内核 `os/src/syscall/process.rs::TimeVal` 一致。
#[repr(C)]
pub struct TimeVal {
    /// 秒。
    pub sec: usize,
    /// 微秒。
    pub usec: usize,
}

/// 与内核 `os/src/eval/sched_stat.rs::TaskSchedStat` 一致（112 字节）。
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
    /// 累计实际占用 CPU 的总微秒数。
    pub total_run_us: u64,
    /// 累计处于就绪队列等待调度的总微秒数。
    pub total_wait_us: u64,
    /// 单次连续在就绪队列等待的最长微秒数。
    pub max_wait_us: u64,
    /// 退出前所处的队列层级。
    pub final_level: u64,
    /// 主动 `yield` 次数。
    pub yield_cnt: u64,
    /// 降级次数。
    pub demote_cnt: u64,
    /// 被抢占次数。
    pub preempt_cnt: u64,
    /// 被提升次数。
    pub boost_cnt: u64,
    /// 被调度次数。
    pub dispatch_cnt: u64,
    /// 退出码。
    pub exit_code: i64,
}

/// 与内核 `os/src/eval/sched_stat.rs::GlobalSchedMetrics` 一致。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct GlobalSchedMetrics {
    /// 全局调度切换总次数。
    pub ctx_switch_cnt: u64,
    /// `fetch()` 调用总次数。
    pub fetch_cnt: u64,
    /// `fetch()` 累计指令数。
    pub fetch_total_instret: u64,
    /// `fetch()` 累计周期数。
    pub fetch_total_cycles: u64,
    /// 时钟中断触发总次数。
    pub timer_irq_cnt: u64,
    /// 时钟中断处理累计耗时（10MHz tick）。
    pub timer_irq_ticks: u64,
    /// 累计配额超支微秒数。
    pub total_overrun_us: u64,
    /// 单次最大配额超支微秒数。
    pub max_overrun_us: u64,
    /// 超支样本次数。
    pub overrun_samples: u64,
    /// 上次 `RESET` 的微秒时间戳。
    pub window_start_us: u64,
    /// 窗口内完成的任务数。
    pub completed_tasks: u64,
    /// 调度算法：0=rr，1=stride，2=mlfq。
    pub sched_algo: u64,
    /// 时钟频率（Hz）。
    pub timer_hz: u64,
    /// 全局提升周期（微秒，0 表示关闭）。
    pub boost_us: u64,
}

/// 与内核 `os/src/eval/sched_stat.rs::FetchBenchResult` 一致。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct FetchBenchResult {
    /// 调度算法：0=rr，1=stride，2=mlfq。
    pub algo: u64,
    /// 队列规模 N。
    pub n: u64,
    /// 迭代次数。
    pub iters: u64,
    /// 总指令数。
    pub total_instret: u64,
    /// 单次平均指令数。
    pub avg_instret: u64,
    /// 总周期数。
    pub total_cycles: u64,
    /// 单次平均周期数。
    pub avg_cycles: u64,
}

/// 与内核 `os/src/eval/feed.rs::FeedSpec` 一致。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct FeedSpec {
    /// 用户态 C 字符串指针。
    pub app_name_ptr: u64,
    /// 首次注入延迟。
    pub start_delay_us: u64,
    /// 连续注入间隔。
    pub period_us: u64,
    /// 计划注入总数。
    pub count: u64,
}

/// 与内核 `os/src/eval/trace.rs::SchedTraceEntry` 一致。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct SchedTraceEntry {
    /// 运行任务 PID。
    pub pid: u64,
    /// 本片段所属层级。
    pub level: u64,
    /// 切入时间戳。
    pub start_us: u64,
    /// 切出时间戳。
    pub end_us: u64,
    /// 切出原因：0=退出，1=回队尾，2=回队首。
    pub out_kind: u64,
    /// 截止本片段结束的累计运行微秒。
    pub cum_run_us: u64,
}

/// 与内核 `os/src/eval/sched_stat.rs::SelfSched` 一致。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct SelfSched {
    /// 实时累计运行微秒（含当前未切出片段）。
    pub total_run_us: u64,
    /// 当前层级。
    pub level: u64,
    /// 累计被调度次数。
    pub dispatch_cnt: u64,
}

/// 与内核 `os/src/eval/mem_stat.rs::MemCowStat` 一致。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct MemCowStat {
    /// 当前剩余物理页帧。
    pub available_frames: u64,
    /// 最低可用帧水位。
    pub min_available_frames: u64,
    /// 累计成功分配次数。
    pub total_alloc_frames: u64,
    /// 累计回收帧次数。
    pub total_dealloc_frames: u64,
    /// COW 判定路径总次数。
    pub cow_fault_cnt: u64,
    /// 共享复制次数。
    pub cow_copy_cnt: u64,
    /// 原地复用次数。
    pub cow_reuse_cnt: u64,
    /// 缺页处理失败次数。
    pub cow_fault_fail_cnt: u64,
    /// COW 缺页累计指令数。
    pub cow_fault_total_instret: u64,
    /// COW 缺页峰值指令数。
    pub cow_fault_max_instret: u64,
    /// COW 缺页累计周期数。
    pub cow_fault_total_cycles: u64,
    /// COW 缺页峰值周期数。
    pub cow_fault_max_cycles: u64,
    /// 内核写回触发共享页分离次数。
    pub kwrite_cow_cnt: u64,
    /// 编译模式：0=eager，1=cow。
    pub cow_mode: u64,
}

/// 三参数裸 `ecall`。
#[inline]
pub fn ecall3(id: usize, a0: usize, a1: usize, a2: usize) -> isize {
    let ret: isize;
    unsafe {
        core::arch::asm!(
            "ecall",
            inlateout("x10") a0 => ret,
            in("x11") a1,
            in("x12") a2,
            in("x17") id,
        );
    }
    ret
}

/// `SYSCALL_WAITPID_STAT(410)`。
pub fn waitpid_stat(pid: isize, exit_code: *mut i32, stat: *mut TaskSchedStat) -> isize {
    ecall3(
        SYSCALL_WAITPID_STAT,
        pid as usize,
        exit_code as usize,
        stat as usize,
    )
}

/// 阻塞式回收子进程：子进程尚未退出（返回 `-2`）时让出 CPU 后重试。
///
/// 上游 `sys_waitpid` / `410` 在子进程未退出时返回 `-2`，直接比较返回值会误判失败。
pub fn wait_blocking(pid: isize, exit_code: &mut i32) -> isize {
    loop {
        let ret = user_lib::waitpid(pid as usize, exit_code);
        if ret == -2 {
            user_lib::yield_();
            continue;
        }
        return ret;
    }
}

/// 阻塞式 `SYSCALL_WAITPID_STAT(410)`。
pub fn waitpid_stat_blocking(pid: isize, exit_code: *mut i32, stat: *mut TaskSchedStat) -> isize {
    loop {
        let ret = waitpid_stat(pid, exit_code, stat);
        if ret == -2 {
            user_lib::yield_();
            continue;
        }
        return ret;
    }
}

/// `SYSCALL_SCHED_METRICS(411)`。
pub fn sched_metrics(cmd: usize, a1: usize, a2: usize) -> isize {
    ecall3(SYSCALL_SCHED_METRICS, cmd, a1, a2)
}

/// 读取全局调度指标。
pub fn sched_read() -> GlobalSchedMetrics {
    let mut metrics = GlobalSchedMetrics::default();
    sched_metrics(SCHED_READ, &mut metrics as *mut _ as usize, 0);
    metrics
}

/// 清零全局调度指标。
pub fn sched_reset() {
    sched_metrics(SCHED_RESET, 0, 0);
}

/// 读取自身实时调度状态。
pub fn self_sched() -> SelfSched {
    let mut status = SelfSched::default();
    sched_metrics(SCHED_SELF, &mut status as *mut _ as usize, 0);
    status
}

/// 静默挂起指定微秒数（到期后按原级队尾重新入队）。
pub fn park(duration_us: usize) {
    user_lib::sleep_blocking(duration_us.div_ceil(1000));
}

/// 登记一条 FEED 短任务投喂计划。
pub fn feed(app: &str, start_delay_us: u64, period_us: u64, count: u64) -> isize {
    let spec = FeedSpec {
        app_name_ptr: app.as_ptr() as u64,
        start_delay_us,
        period_us,
        count,
    };
    sched_metrics(SCHED_FEED, &spec as *const _ as usize, 0)
}

/// 取消所有未完成的 FEED 计划。
pub fn feed_stop() {
    sched_metrics(SCHED_FEED_STOP, 0, 0);
}

/// 轨迹开关：`0` 关闭，`1` 开启，`2` 清空，`3` 设置最小片段时长（微秒）。
///
/// 过滤 `user_shell` 高频 `yield` 的微秒级片段，避免环形缓冲区溢出。
pub fn trace_ctl(cmd: usize, arg: usize) {
    sched_metrics(SCHED_TRACE_CTL, cmd, arg);
}

/// 读取并消费轨迹环形缓冲区，返回实际条数。
pub fn trace_read(buffer: &mut [SchedTraceEntry]) -> isize {
    sched_metrics(
        SCHED_TRACE_READ,
        buffer.as_mut_ptr() as usize,
        buffer.len(),
    )
}

/// 就绪队列选队微基准。
pub fn bench_fetch(n: usize, out: &mut FetchBenchResult) -> isize {
    sched_metrics(SCHED_BENCH_FETCH, n, out as *mut _ as usize)
}

/// `SYSCALL_MEM_STAT(412)` 读取。
pub fn mem_read() -> MemCowStat {
    let mut stat = MemCowStat::default();
    ecall3(SYSCALL_MEM_STAT, MEM_READ, &mut stat as *mut _ as usize, 0);
    stat
}

/// `SYSCALL_MEM_STAT(412)` 清零。
pub fn mem_reset() {
    ecall3(SYSCALL_MEM_STAT, MEM_RESET, 0, 0);
}

/// 微秒级当前时间（裸 `ecall 169`）。
pub fn get_time_us() -> u64 {
    let mut tv = TimeVal { sec: 0, usec: 0 };
    let ret = ecall3(SYSCALL_GET_TIME, &mut tv as *mut _ as usize, 0, 0);
    if ret != 0 {
        return 0;
    }
    (tv.sec as u64) * 1_000_000 + tv.usec as u64
}

// ---- 计数器 ---------------------------------------------------------------

static COUNTER_MODE: AtomicU8 = AtomicU8::new(0);

#[inline(never)]
fn rd_instret_raw() -> u64 {
    let value: u64;
    unsafe {
        core::arch::asm!("rdinstret {0}", out(reg) value, options(nomem, nostack));
    }
    value
}

#[inline(never)]
fn rd_cycle_raw() -> u64 {
    let value: u64;
    unsafe {
        core::arch::asm!("rdcycle {0}", out(reg) value, options(nomem, nostack));
    }
    value
}

#[inline(never)]
fn rd_time_raw() -> u64 {
    let value: u64;
    unsafe {
        core::arch::asm!("rdtime {0}", out(reg) value, options(nomem, nostack));
    }
    value
}

/// 探测 U 态计数器是否可用。
///
/// 用一次 `fork()` 让子进程试探 `rdinstret`：若 RustSBI 的 `mcounteren` 拦截，
/// 子进程会以 `-3`（`IllegalInstruction`）被内核杀死，父进程据此判定 U 态不可用，
/// A2 等微基准改用内核侧 `412` 统计的 `cow_fault_*_instret`。
pub fn init_counters() {
    if COUNTER_MODE.load(Ordering::Relaxed) != 0 {
        return;
    }
    let pid = user_lib::fork();
    if pid == 0 {
        let value = rd_instret_raw();
        user_lib::exit(if value == 0 { 2 } else { 0 });
    }
    let mut code: i32 = 0;
    let ret = user_lib::waitpid(pid as usize, &mut code);
    let mode = if ret == pid && code == 0 { 1 } else { 2 };
    COUNTER_MODE.store(mode, Ordering::Relaxed);
}

/// U 态计数器是否可用。
pub fn counters_ok() -> bool {
    init_counters();
    COUNTER_MODE.load(Ordering::Relaxed) == 1
}

/// 读取已执行指令数（U 态不可用时返回 0）。
pub fn rd_instret() -> u64 {
    if counters_ok() {
        rd_instret_raw()
    } else {
        0
    }
}

/// 读取周期数（U 态不可用时返回 0）。
pub fn rd_cycle() -> u64 {
    if counters_ok() {
        rd_cycle_raw()
    } else {
        0
    }
}

/// 读取 10MHz 硬件时钟。
pub fn rd_time() -> u64 {
    rd_time_raw()
}

// ---- 负载与输出辅助 -------------------------------------------------------

/// 等待一次全局周期性提升（boost）刚刚发生，使随后的测量窗口落在两个 boost 之间。
///
/// `2A` / `2B` / `3A` 的窗口长度（150～220ms）小于 200ms 提升周期，只要把起点
/// 对齐到 boost 之后，就可以在窗口内避免非预期提升；这比"盲跑 + 冷重启重试 3 次"
/// 稳定得多。实现方式是派一个哨兵任务先下沉到 Q2，再等待自己被提升回 Q0。
pub fn wait_for_boost() {
    let sentinel = user_lib::fork();
    if sentinel == 0 {
        let base = self_sched().total_run_us;
        while self_sched().level < 2 && self_sched().total_run_us.saturating_sub(base) < 200_000 {
            for _ in 0..200 {
                core::hint::spin_loop();
            }
        }
        let wall = get_time_us();
        while self_sched().level != 0 && get_time_us().saturating_sub(wall) < 400_000 {
            for _ in 0..200 {
                core::hint::spin_loop();
            }
        }
        user_lib::exit(0);
    }
    // 父进程必须 PARK 而不是 yield 轮询，否则会与哨兵争抢 CPU。
    loop {
        park(5_000);
        let mut code: i32 = 0;
        if user_lib::waitpid(sentinel as usize, &mut code) == sentinel {
            break;
        }
    }
}

/// 读取自身实时累计 CPU 时间（`411 cmd=8` 寄存器返回快速路径，无内存写回）。
pub fn self_run_us() -> u64 {
    sched_metrics(SCHED_SELF, 0, 0) as u64
}

/// 精确消耗 `target_us` **CPU 时间**后返回。
///
/// 严禁使用墙钟判断工作量（否则被抢占期间的等待时间也会计入），
/// 必须以 `411 SELF` 读出的累计运行微秒为准。轮询走寄存器返回快速路径，
/// 把单次轮询开销压到 ~100us，避免每轮负载超调导致 `2B` 累计窗口越界。
pub fn burn_cpu_us(target_us: u64) {
    // 先实测一次轮询自身的 CPU 开销（TCG 下约 300us），用于收尾补偿：
    // 若不做补偿，每轮负载会稳定超调一个轮询开销，使 `2B` 的
    // "12 轮 × 3ms" 累计窗口落到 [10,13.5]ms / [30,34.5]ms 之外。
    let probe_start = self_run_us();
    let probe_end = self_run_us();
    let poll_cost = probe_end.saturating_sub(probe_start).max(1);

    let base = self_run_us();
    loop {
        for _ in 0..100 {
            core::hint::spin_loop();
        }
        let elapsed = self_run_us().saturating_sub(base);
        if elapsed + poll_cost / 2 >= target_us {
            return;
        }
    }
}

/// 打印子项通过。
pub fn pass(id: &str) {
    println!("[PASS] {}", id);
}

/// 打印子项通过（带键值对）。
pub fn pass_kv(id: &str, kv: &str) {
    println!("[PASS] {} {}", id, kv);
}

/// 打印子项失败。
pub fn fail(id: &str, reason: &str) {
    println!("[FAIL] {} reason={}", id, reason);
}

/// 打印子项失败并立即以 `1` 退出。
/// 软失败：打印 `[FAIL]` 但不终止进程，让同一套件里的后续条目仍能各自报告。
///
/// 只用于"必须逐项独立报告"的条目（如 `C1A` / `C1B`），套件末尾由
/// [`suite_finish`] 汇总为非零退出码。
pub fn fail_soft(id: &str, reason: &str) {
    fail(id, reason);
    SOFT_FAILS.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
}

/// 软失败计数。
static SOFT_FAILS: core::sync::atomic::AtomicU64 = core::sync::atomic::AtomicU64::new(0);

/// 套件收尾：有软失败则以非零码退出（进程退出码反映"有失败"）。
pub fn suite_finish(id: &str) {
    if SOFT_FAILS.load(core::sync::atomic::Ordering::Relaxed) > 0 {
        user_lib::exit(1);
    }
    println!("[PASS] {}", id);
}

pub fn fail_exit(id: &str, reason: &str) -> ! {
    fail(id, reason);
    user_lib::exit(1)
}

/// 打印套件整体通过。
pub fn suite_pass(id: &str) {
    println!("[PASS] {}", id);
}

/// 打印 `[METRIC]` 行首。
pub fn metric_begin(case: &str) {
    print!("[METRIC] case={}", case);
}

/// 追加一个 `[METRIC]` 键值对。
pub fn metric_kv(key: &str, value: u64) {
    print!(" {}={}", key, value);
}

/// 追加一个 `[METRIC]` 小数键值对（保留 3 位小数）。
///
/// 参数是**毫单位整数**（`value * 1000`）：AhaCore 内核未置 `sstatus.FS`，
/// 用户态任何浮点指令都会触发 `IllegalInstruction` 被杀（退出码 `-3`），
/// 因此测例内严禁使用 `f32` / `f64`。
pub fn metric_f64(key: &str, milli: u64) {
    print!(" {}={}.{:03}", key, milli / 1000, milli % 1000);
}

/// 结束 `[METRIC]` 行。
pub fn metric_end() {
    println!("");
}

/// 打印 `[INPUT]` 交互请求（由 `qemu.py` 自动应答单字节）。
pub fn request_input(tag: &str, key: char) {
    println!("[INPUT] {} key={}", tag, key);
    user_lib::flush();
}

/// 打印 `[RETRY]` 相位重试标记并以 `3` 退出。
pub fn retry(id: &str, reason: &str) -> ! {
    println!("[RETRY] {} reason={}", id, reason);
    user_lib::exit(3)
}

/// 打印 `[TRACE]` 轨迹事件。
pub fn trace_line(text: &str) {
    println!("[TRACE] {}", text);
}

/// 打印 `[SKIP]` 跳过标记。
pub fn skip(id: &str, reason: &str) {
    println!("[SKIP] {} reason={}", id, reason);
}

/// IPC 机制统计。
pub const SYSCALL_IPC_METRICS: usize = 413;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct GlobalIpcMetrics {
    pub block_cnt: u64,
    pub wakeup_cnt: u64,
    pub wakeup_delay_total_us: u64,
    pub wakeup_delay_max_us: u64,
    pub wakeup_delay_samples: u64,
    pub pipe_read_calls: u64,
    pub pipe_write_calls: u64,
    pub pipe_read_bytes: u64,
    pub pipe_write_bytes: u64,
    pub shm_map_ok_cnt: u64,
    pub pipe_mode: u64,
    pub pipe_copy_mode: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct ThreadWaitStat {
    pub pid: u64,
    pub tid: u64,
    pub dispatch_cnt: u64,
    pub yield_cnt: u64,
    pub block_cnt: u64,
    pub wakeup_cnt: u64,
    pub total_run_us: u64,
    pub max_wakeup_delay_us: u64,
    pub final_level: u64,
    pub exited: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct WakeSample {
    pub seq: u64,
    pub pid: u64,
    pub tid: u64,
    pub ready_us: u64,
    pub run_us: u64,
}

const _: [(); 96] = [(); core::mem::size_of::<GlobalIpcMetrics>()];
const _: [(); 80] = [(); core::mem::size_of::<ThreadWaitStat>()];
const _: [(); 40] = [(); core::mem::size_of::<WakeSample>()];

pub fn raw_syscall(id: usize, args: [usize; 3]) -> isize {
    ecall3(id, args[0], args[1], args[2])
}

pub fn pid() -> usize {
    ecall3(172, 0, 0, 0) as usize
}

pub fn tid() -> usize {
    ecall3(178, 0, 0, 0) as usize
}

pub fn mem_stat() -> MemCowStat {
    mem_read()
}

pub fn ipc_read() -> Option<GlobalIpcMetrics> {
    let mut data = GlobalIpcMetrics::default();
    (ecall3(SYSCALL_IPC_METRICS, 0, &mut data as *mut _ as usize, 0) == 0)
        .then_some(data)
}

pub fn ipc_reset() -> bool {
    ecall3(SYSCALL_IPC_METRICS, 1, 0, 0) == 0
}

pub fn thread_stat(pid: usize, tid: usize) -> Option<ThreadWaitStat> {
    let mut data = ThreadWaitStat {
        pid: pid as u64,
        tid: tid as u64,
        ..ThreadWaitStat::default()
    };
    (ecall3(SYSCALL_IPC_METRICS, 2, &mut data as *mut _ as usize, 0) == 0)
        .then_some(data)
}

pub fn ipc_wake_samples(buffer: &mut [WakeSample]) -> Option<usize> {
    let count = ecall3(SYSCALL_IPC_METRICS, 3, buffer.as_mut_ptr() as usize, buffer.len());
    (count >= 0 && count as usize <= buffer.len()).then_some(count as usize)
}

pub fn case_selector() -> u8 {
    user_lib::println!("[INPUT] LAB2_CASE key=0");
    let mut selected = [b'0'];
    if user_lib::read(0, &mut selected) == 1 {
        selected[0]
    } else {
        b'0'
    }
}

/// Request the fixed-width hexadecimal seed for a Lab 3 workload.
pub fn lab3_seed() -> Result<u32, &'static str> {
    user_lib::println!("[INPUT] LAB3_SEED key=0");
    let mut bytes = [0; 8];
    for byte in &mut bytes {
        if user_lib::read(0, core::slice::from_mut(byte)) != 1 {
            return Err("seed_read_failed");
        }
    }
    let mut seed = 0;
    for byte in bytes {
        let digit = (byte as char).to_digit(16).ok_or("invalid_seed")?;
        seed = (seed << 4) | digit;
    }
    Ok(seed)
}

/// Two 412 output records fit in a dedicated, page-aligned user buffer.
#[repr(C, align(4096))]
pub struct StoreSamples([MemCowStat; 2]);

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct StoreDelta {
    pub cow: u64,
    pub copy: u64,
    pub reuse: u64,
    pub alloc: u64,
    pub elapsed_us: u64,
}

impl StoreDelta {
    pub fn is_cow_copy(self) -> bool {
        self.cow == 1 && self.copy == 1 && self.reuse == 0 && self.alloc == 1
    }

    pub fn is_shared_write(self) -> bool {
        self.cow == 0 && self.alloc == 0
    }
}

impl StoreSamples {
    pub const fn new() -> Self {
        const ZERO: MemCowStat = MemCowStat {
            available_frames: 0,
            min_available_frames: 0,
            total_alloc_frames: 0,
            total_dealloc_frames: 0,
            cow_fault_cnt: 0,
            cow_copy_cnt: 0,
            cow_reuse_cnt: 0,
            cow_fault_fail_cnt: 0,
            cow_fault_total_instret: 0,
            cow_fault_max_instret: 0,
            cow_fault_total_cycles: 0,
            cow_fault_max_cycles: 0,
            kwrite_cow_cnt: 0,
            cow_mode: 0,
        };
        Self([ZERO; 2])
    }

    pub fn prepare(&mut self) {
        for stat in &mut self.0 {
            unsafe { (stat as *mut MemCowStat).write_volatile(MemCowStat::default()) };
        }
    }

    /// # Safety
    /// The target byte must be mapped and writable by this process.
    pub unsafe fn store(&mut self, target: usize, value: u8) -> Option<StoreDelta> {
        // Materialize the buffers' private page before either snapshot.
        self.prepare();
        let before = &mut self.0[0] as *mut MemCowStat;
        let after = &mut self.0[1] as *mut MemCowStat;
        let started = rd_time();
        let before_ret: isize;
        let after_ret: isize;
        core::arch::asm!(
            "ecall",
            "mv a5, a0",
            "sb a4, 0(a3)",
            "li a0, 0",
            "mv a1, a2",
            "ecall",
            inlateout("a0") MEM_READ => after_ret,
            inlateout("a1") before => _,
            in("a2") after,
            in("a3") target,
            in("a4") value as usize,
            lateout("a5") before_ret,
            in("a7") SYSCALL_MEM_STAT,
            options(nostack),
        );
        let elapsed_us = rd_time().saturating_sub(started) / 10;
        if before_ret != 0 || after_ret != 0 {
            return None;
        }
        let before = before.read_volatile();
        let after = after.read_volatile();
        Some(StoreDelta {
            cow: after.cow_fault_cnt.checked_sub(before.cow_fault_cnt)?,
            copy: after.cow_copy_cnt.checked_sub(before.cow_copy_cnt)?,
            reuse: after.cow_reuse_cnt.checked_sub(before.cow_reuse_cnt)?,
            alloc: after.total_alloc_frames.checked_sub(before.total_alloc_frames)?,
            elapsed_us,
        })
    }
}

/// 文件系统设备计数，布局与内核评测 ABI 一致。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct FsDiskMetrics {
    pub dev_read_blocks: u64,
    pub dev_write_blocks: u64,
    pub dev_write_batches: u64,
    pub dev_flushes: u64,
    pub journal_header_writes: u64,
    pub journal_data_writes: u64,
    pub data_area_writes: u64,
    pub fs_open_cnt: u64,
    pub fs_mkdir_cnt: u64,
    pub fs_chdir_cnt: u64,
    pub fs_link_cnt: u64,
    pub fs_symlink_cnt: u64,
    pub fs_unlink_cnt: u64,
    pub cache_mode: u64,
    pub wal_mode: u64,
}
const _: () = assert!(core::mem::size_of::<FsDiskMetrics>() == 120);

/// 读取文件系统设备计数。
pub fn fs_metrics() -> Option<FsDiskMetrics> {
    let mut data = FsDiskMetrics::default();
    (ecall5(414, [0, &mut data as *mut _ as usize, 0, 0, 0]) == 0).then_some(data)
}

/// 清空文件系统设备计数。
pub fn fs_reset() -> bool {
    ecall5(414, [1, 0, 0, 0, 0]) == 0
}

/// 五参数裸系统调用。
pub fn ecall5(id: usize, args: [usize; 5]) -> isize {
    let ret;
    unsafe {
        core::arch::asm!(
            "ecall",
            inlateout("a0") args[0] => ret,
            in("a1") args[1], in("a2") args[2],
            in("a3") args[3], in("a4") args[4], in("a7") id,
        );
    }
    ret
}

pub const SYSCALL_IO_METRICS: usize = 415;
pub const IO_HOLD_READ: usize = 1;
pub const IO_FAIL_READ: usize = 2;
pub const IO_FAIL_BATCH_WRITE: usize = 3;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct IoDriverMetrics {
    pub logical_read_blocks: u64,
    pub logical_write_blocks: u64,
    pub logical_write_batches: u64,
    pub logical_flushes: u64,
    pub virtio_read_publishes: u64,
    pub virtio_write_publishes: u64,
    pub virtio_flush_publishes: u64,
    pub virtio_notify_cnt: u64,
    pub virtio_completed_cnt: u64,
    pub virtio_error_cnt: u64,
    pub virtio_max_in_flight: u64,
    pub virtio_max_batch_per_notify: u64,
    pub virtio_desc_backpressure_cnt: u64,
    pub virtio_free_desc_now: u64,
    pub ext_irq_cnt: u64,
    pub ext_irq_ticks: u64,
    pub io_block_cnt: u64,
    pub io_wakeup_cnt: u64,
    pub io_mode: u64,
}

const _: () = assert!(core::mem::size_of::<IoDriverMetrics>() == 152);

pub mod lab4 {
    use super::{
        ecall3, ecall5, rd_time, IoDriverMetrics, IO_FAIL_READ, IO_HOLD_READ, SYSCALL_IO_METRICS,
        SYSCALL_SCHED_METRICS,
    };
    use core::convert::TryFrom;
    use core::fmt;
    use core::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering::SeqCst};
    use user_lib::{
        close, exit, open, read, semaphore_create, semaphore_down, sys_semaphore_up, thread_create,
        waittid, write, OpenFlags,
    };

    pub const HOT: &str = "/hot\0";
    pub const BLOB: &str = "/blob\0";
    pub const AUX: &str = "/aux\0";
    pub const BLOCK: usize = 512;
    pub const CHUNK: usize = 4096;
    pub const BLOB_LEN: usize = 32768;

    pub type Outcome<T = ()> = Result<T, &'static str>;

    pub struct Window {
        pub metrics: IoDriverMetrics,
        ticks: u64,
    }

    pub fn capture<T>(
        case: usize,
        hooks: &[(usize, usize)],
        work: impl FnOnce() -> T,
    ) -> Outcome<(T, Window)> {
        let mut metrics = IoDriverMetrics::default();
        if ecall5(SYSCALL_IO_METRICS, [1, 0, 0, 0, 0]) != 0
            || ecall3(SYSCALL_SCHED_METRICS, 6, 8, case) != 0
        {
            return Err("io_window_start");
        }
        for &(kind, arg) in hooks {
            if ecall5(SYSCALL_IO_METRICS, [2, kind, arg, 0, 0]) != 0 {
                let _ = ecall3(SYSCALL_SCHED_METRICS, 6, 9, 0);
                return Err("io_hook_setup");
            }
        }
        let start = rd_time();
        let result = work();
        let ticks = rd_time().saturating_sub(start);
        let read = ecall5(
            SYSCALL_IO_METRICS,
            [0, &mut metrics as *mut _ as usize, 0, 0, 0],
        );
        let stop = ecall3(SYSCALL_SCHED_METRICS, 6, 9, 0);
        if read != 0 || stop != 0 {
            return Err("io_window_end");
        }
        Ok((result, Window { metrics, ticks }))
    }

    impl Window {
        pub fn emit(
            &self,
            case: &str,
            phase: &str,
            bytes: usize,
            data_ok: bool,
            details: fmt::Arguments<'_>,
        ) {
            let m = self.metrics;
            let mode = match m.io_mode {
                0 => "A",
                1 => "B",
                2 => "C",
                _ => "unknown",
            };
            let published =
                m.virtio_read_publishes + m.virtio_write_publishes + m.virtio_flush_publishes;
            let avg_batch = (100 * published).checked_div(m.virtio_notify_cnt);
            let irq_pct = (10_000 * m.ext_irq_ticks).checked_div(self.ticks);
            let mib_per_sec = (1_000_000_000 * bytes as u64)
                .checked_div(self.ticks)
                .map(|x| x / (1 << 20));
            user_lib::console::print(format_args!(
                concat!(
                    "[METRIC] case={} phase={} mode={} bytes={} data_ok={}",
                    " window_ticks={} elapsed_us={} avg_batch_x100={} irq_pct_x100={} mib_per_sec_x100={}",
                    " logical_read_blocks={} logical_write_blocks={} logical_write_batches={} logical_flushes={}",
                    " virtio_read_publishes={} virtio_write_publishes={} virtio_flush_publishes={}",
                    " virtio_notify_cnt={} virtio_completed_cnt={} virtio_error_cnt={}",
                    " virtio_max_in_flight={} virtio_max_batch_per_notify={} virtio_desc_backpressure_cnt={}",
                    " virtio_free_desc_now={} ext_irq_cnt={} ext_irq_ticks={} io_block_cnt={} io_wakeup_cnt={} io_mode={} {}\n"
                ),
                case, phase, mode, bytes, u8::from(data_ok),
                self.ticks, self.ticks / 10, Value(avg_batch), Value(irq_pct), Value(mib_per_sec),
                m.logical_read_blocks, m.logical_write_blocks, m.logical_write_batches, m.logical_flushes,
                m.virtio_read_publishes, m.virtio_write_publishes, m.virtio_flush_publishes,
                m.virtio_notify_cnt, m.virtio_completed_cnt, m.virtio_error_cnt,
                m.virtio_max_in_flight, m.virtio_max_batch_per_notify, m.virtio_desc_backpressure_cnt,
                m.virtio_free_desc_now, m.ext_irq_cnt, m.ext_irq_ticks, m.io_block_cnt, m.io_wakeup_cnt, m.io_mode,
                details,
            ));
        }
    }

    struct Value(Option<u64>);

    impl fmt::Display for Value {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self.0 {
                Some(value) => write!(formatter, "{}", value),
                None => formatter.write_str("na"),
            }
        }
    }

    pub fn report(case: &str, result: Outcome) -> i32 {
        match result {
            Ok(()) => {
                user_lib::println!("[PASS] {}", case);
                0
            }
            Err(reason) => {
                user_lib::println!("[FAIL] {} reason={}", case, reason);
                1
            }
        }
    }

    pub fn fd(path: &str, flags: OpenFlags) -> Outcome<usize> {
        usize::try_from(open(path, flags)).map_err(|_| "file_open")
    }

    pub fn close_fd(fd: usize) -> Outcome {
        (close(fd) == 0).then_some(()).ok_or("file_close")
    }

    pub fn hot_data(offset: usize) -> u8 {
        (0x31 + 17 * offset) as u8
    }

    pub fn seeded_data(seed: u32, file: u32, offset: usize) -> u8 {
        let mut value = seed ^ file.wrapping_mul(0x9e37_79b9) ^ offset as u32;
        value = (value ^ (value >> 16)).wrapping_mul(0x7feb_352d);
        value = (value ^ (value >> 15)).wrapping_mul(0x846c_a68b);
        (value ^ (value >> 16)) as u8
    }

    pub fn check_hot(fd: usize) -> Outcome {
        check_data(fd, BLOCK, hot_data)
    }

    pub fn check_data(fd: usize, bytes: usize, data: impl Fn(usize) -> u8) -> Outcome {
        let mut buffer = [0; BLOCK];
        for offset in (0..bytes).step_by(BLOCK) {
            let len = (bytes - offset).min(BLOCK);
            if active(|| read(fd, &mut buffer[..len])) != len as isize {
                return Err("read_length");
            }
            if buffer[..len]
                .iter()
                .enumerate()
                .any(|(i, &byte)| byte != data(offset + i))
            {
                return Err("read_data");
            }
        }
        if active(|| read(fd, &mut buffer[..1])) != 0 {
            return Err("expected_eof");
        }
        Ok(())
    }

    pub fn verify_file(path: &str, bytes: usize, data: impl Fn(usize) -> u8) -> Outcome {
        let file = fd(path, OpenFlags::RDONLY)?;
        let result = check_data(file, bytes, data);
        result.and(close_fd(file))
    }

    #[inline(never)]
    pub fn overwrite(file: usize, size: usize, seed: u32, id: u32, expect_error: bool) -> Outcome {
        let mut buffer = [0; CHUNK];
        for offset in (0..size).step_by(CHUNK) {
            let len = (size - offset).min(CHUNK);
            for (i, byte) in buffer[..len].iter_mut().enumerate() {
                *byte = seeded_data(seed, id, offset + i);
            }
            let expected = if expect_error { -1 } else { len as isize };
            if active(|| write(file, &buffer[..len])) != expected {
                return Err(if expect_error {
                    "batch_cleanup"
                } else {
                    "write_length"
                });
            }
        }
        Ok(())
    }

    fn active<T>(work: impl FnOnce() -> T) -> T {
        ACTIVE_IO.fetch_add(1, SeqCst);
        let result = work();
        ACTIVE_IO.fetch_sub(1, SeqCst);
        result
    }

    pub fn restart(case: &str, bytes: usize, checks: impl FnOnce() -> Outcome) -> Outcome {
        let result = checks();
        user_lib::println!(
            "[METRIC] case={} phase=restart_read bytes={} data_ok={} eof_ok={}",
            case,
            bytes,
            u8::from(result.is_ok()),
            u8::from(result.is_ok()),
        );
        result
    }

    pub fn blob_workload(case: &str, trace_case: usize, seed: u32) -> Outcome {
        let file = fd(BLOB, OpenFlags::WRONLY)?;
        let (result, window) = capture(trace_case, &[], || {
            overwrite(file, BLOB_LEN, seed, 1, false)
        })?;
        let result = result
            .and(close_fd(file))
            .and_then(|_| verify_blob(seed));
        window.emit(
            case,
            "write",
            BLOB_LEN,
            result.is_ok(),
            format_args!("seed={}", seed),
        );
        result
    }

    pub fn verify_blob(seed: u32) -> Outcome {
        verify_file(BLOB, BLOB_LEN, |offset| seeded_data(seed, 1, offset))
    }

    pub fn blob_restart(case: &str, seed: u32) -> Outcome {
        restart(case, BLOB_LEN, || verify_blob(seed))
    }

    static READY: AtomicUsize = AtomicUsize::new(0);
    static START: AtomicUsize = AtomicUsize::new(0);
    static DONE: AtomicUsize = AtomicUsize::new(0);
    static SEED: AtomicU32 = AtomicU32::new(0);
    static ACTIVE_IO: AtomicUsize = AtomicUsize::new(0);
    static COMPUTE_STOP: AtomicBool = AtomicBool::new(false);
    static CANCEL: AtomicBool = AtomicBool::new(false);
    static PROGRESS: AtomicUsize = AtomicUsize::new(0);

    #[derive(Clone, Copy)]
    pub struct Job {
        entry: fn(usize) -> !,
        arg: usize,
    }

    impl Job {
        pub fn hot(fd: usize, fault: bool) -> Self {
            Self {
                entry: if fault { hot_fault_worker } else { hot_worker },
                arg: fd,
            }
        }

        pub fn blob(fd: usize) -> Self {
            Self {
                entry: blob_worker,
                arg: fd,
            }
        }

        pub fn aux(fd: usize) -> Self {
            Self {
                entry: aux_worker,
                arg: fd,
            }
        }
    }

    fn new_semaphore() -> Outcome<usize> {
        usize::try_from(semaphore_create(0)).map_err(|_| "semaphore_create")
    }

    fn up(semaphore: &AtomicUsize) -> Outcome {
        (sys_semaphore_up(semaphore.load(SeqCst)) == 0)
            .then_some(())
            .ok_or("semaphore_up")
    }

    fn down(semaphore: &AtomicUsize) -> Outcome {
        (semaphore_down(semaphore.load(SeqCst)) == 0)
            .then_some(())
            .ok_or("semaphore_down")
    }

    fn begin_worker() -> Outcome {
        up(&READY)?;
        down(&START)?;
        if CANCEL.load(SeqCst) {
            return Err("worker_cancelled");
        }
        Ok(())
    }

    fn run_worker(work: impl FnOnce() -> Outcome) -> ! {
        let result = begin_worker().and_then(|_| work());
        let notified = up(&DONE);
        exit(i32::from(result.and(notified).is_err()));
    }

    fn hot_worker(file: usize) -> ! {
        run_worker(|| check_hot(file))
    }

    fn hot_fault_worker(file: usize) -> ! {
        run_worker(|| {
            let mut buffer = [0; BLOCK];
            (active(|| read(file, &mut buffer)) == -1)
                .then_some(())
                .ok_or("unexpected_read_result")
        })
    }

    fn blob_worker(file: usize) -> ! {
        run_worker(|| overwrite(file, BLOB_LEN, SEED.load(SeqCst), 1, false))
    }

    fn aux_worker(file: usize) -> ! {
        run_worker(|| {
            let seed = SEED.load(SeqCst);
            overwrite(file, CHUNK, seed, 2, false)?;
            verify_file(AUX, CHUNK, |offset| seeded_data(seed, 2, offset))
        })
    }

    fn compute_worker(_: usize) -> ! {
        if begin_worker().is_err() {
            exit(1);
        }
        let mut state = 1u32;
        while !COMPUTE_STOP.load(SeqCst) {
            let overlapped = ACTIVE_IO.load(SeqCst) > 0;
            for _ in 0..256 {
                state = core::hint::black_box(
                    state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223),
                );
            }
            if overlapped && ACTIVE_IO.load(SeqCst) > 0 {
                PROGRESS.fetch_add(1, SeqCst);
            }
        }
        exit(0);
    }

    pub struct Workers {
        tids: [usize; 4],
        count: usize,
        compute: Option<usize>,
    }

    impl Workers {
        pub fn prepare(jobs: &[Job], seed: u32, compute: bool) -> Outcome<Self> {
            if jobs.is_empty() || jobs.len() > 4 {
                return Err("worker_count");
            }
            READY.store(new_semaphore()?, SeqCst);
            START.store(new_semaphore()?, SeqCst);
            DONE.store(new_semaphore()?, SeqCst);
            SEED.store(seed, SeqCst);
            COMPUTE_STOP.store(false, SeqCst);
            CANCEL.store(false, SeqCst);
            PROGRESS.store(0, SeqCst);
            let mut workers = Self {
                tids: [0; 4],
                count: 0,
                compute: None,
            };
            for job in jobs {
                let Ok(tid) = usize::try_from(thread_create(job.entry as usize, job.arg)) else {
                    workers.cancel();
                    return Err("thread_create");
                };
                workers.tids[workers.count] = tid;
                workers.count += 1;
            }
            if compute {
                let Ok(tid) = usize::try_from(thread_create(compute_worker as usize, 0)) else {
                    workers.cancel();
                    return Err("thread_create");
                };
                workers.compute = Some(tid);
            }
            for _ in 0..workers.total() {
                if let Err(reason) = down(&READY) {
                    workers.cancel();
                    return Err(reason);
                }
            }
            Ok(workers)
        }

        fn total(&self) -> usize {
            self.count + usize::from(self.compute.is_some())
        }

        fn cancel(&self) {
            CANCEL.store(true, SeqCst);
            COMPUTE_STOP.store(true, SeqCst);
            for _ in 0..self.total() {
                let _ = up(&START);
            }
            let _ = self.join();
        }

        fn run(&self) -> Outcome {
            for _ in 0..self.total() {
                up(&START)?;
            }
            for _ in 0..self.count {
                down(&DONE)?;
            }
            COMPUTE_STOP.store(true, SeqCst);
            Ok(())
        }

        fn join(&self) -> (usize, bool) {
            let ok = self.tids[..self.count]
                .iter()
                .filter(|&&tid| waittid(tid) == 0)
                .count();
            let compute_ok = self.compute.map_or(true, |tid| waittid(tid) == 0);
            (ok, compute_ok)
        }

        pub fn measure(
            self,
            case: usize,
            hooks: &[(usize, usize)],
        ) -> Outcome<(WorkerStatus, Window)> {
            let window = match capture(case, hooks, || self.run()) {
                Ok((Ok(()), window)) => window,
                Ok((Err(error), _)) | Err(error) => {
                    self.cancel();
                    return Err(error);
                }
            };
            let (workers_ok, compute_ok) = self.join();
            Ok((
                WorkerStatus {
                    workers_ok,
                    all_ok: workers_ok == self.count && compute_ok,
                    progress: PROGRESS.load(SeqCst),
                },
                window,
            ))
        }
    }

    pub struct WorkerStatus {
        pub workers_ok: usize,
        pub all_ok: bool,
        pub progress: usize,
    }

    pub fn cold_readers(
        case: &str,
        trace_case: usize,
        readers: usize,
        sector: usize,
        fault: bool,
    ) -> Outcome {
        if !(1..=4).contains(&readers) {
            return Err("worker_count");
        }
        let mut files = [0; 4];
        let mut jobs = [Job::hot(0, false); 4];
        for (slot, job) in files[..readers].iter_mut().zip(&mut jobs) {
            *slot = fd(HOT, OpenFlags::RDONLY)?;
            *job = Job::hot(*slot, fault);
        }
        let hooks = [(IO_HOLD_READ, sector), (IO_FAIL_READ, sector)];
        let hooks = if fault {
            &hooks[..]
        } else if readers > 1 {
            &hooks[..1]
        } else {
            &hooks[..0]
        };
        let (workers, window) =
            Workers::prepare(&jobs[..readers], 0, false)?.measure(trace_case, hooks)?;
        let mut result = workers.all_ok.then_some(()).ok_or(if fault {
            "read_error_fanout"
        } else {
            "read_data"
        });
        for &file in &files[..readers] {
            result = result.and(close_fd(file));
        }
        window.emit(
            case,
            if fault { "fault" } else { "read" },
            if fault { 0 } else { readers * BLOCK },
            result.is_ok(),
            format_args!(
                "readers={} workers_ok={} failed_readers={} errors={} sector={}",
                readers,
                workers.workers_ok,
                if fault { workers.workers_ok } else { 0 },
                window.metrics.virtio_error_cnt,
                sector,
            ),
        );
        result
    }

    pub fn mixed(case: &str, trace_case: usize, sector: usize, compute: bool) -> Outcome {
        let first = fd(HOT, OpenFlags::RDONLY)?;
        let second = fd(HOT, OpenFlags::RDONLY)?;
        let file = fd(BLOB, OpenFlags::WRONLY)?;
        let jobs = [
            Job::hot(first, false),
            Job::hot(second, false),
            Job::blob(file),
        ];
        let (status, window) = Workers::prepare(&jobs, sector as u32, compute)?
            .measure(trace_case, &[(IO_HOLD_READ, sector)])?;
        let mut result = status.all_ok.then_some(()).ok_or("mixed_data");
        for file in [first, second, file] {
            result = result.and(close_fd(file));
        }
        // Both cold reads and the overwrite have completed. Validate the full
        // blob outside the measured work and its device trace.
        result = result.and_then(|_| verify_blob(sector as u32));
        if compute && status.progress == 0 {
            result = result.and(Err("compute_no_progress"));
        }
        window.emit(
            case,
            if compute { "mixed" } else { "write" },
            BLOB_LEN + 2 * BLOCK,
            result.is_ok(),
            format_args!(
                "readers=2 workers_ok={} progress={} compute_progress={} sector={}",
                status.workers_ok, status.progress, status.progress, sector,
            ),
        );
        result
    }
}
