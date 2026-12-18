# Lab 1　进程管理

[实验总览](../../README.md) · [题目代码](https://github.com/Snowed-night/AhaCore/tree/lab1) · [参考实现](https://github.com/Snowed-night/AhaCore/tree/lab1_answer) · [测试记录](testing.md)

**同一个任务连续两次各运行 5 ms，期间主动让出一次 CPU，是否应该降级？** 在最高优先级队列 Q0 中，任务累计用完 10 ms 就降级。若每次让出后都重新分配配额，持续计算的任务就能凭借频繁让出长期停留在 Q0。

![三级队列的时间配额](assets/06-mlfq-equal-slice-quota-clean.svg)

基线的 Stride 调度按权重分配机会。本实验由多级反馈队列（MLFQ）按实际运行时间调整层级。分别记录主动让出、被抢占和配额耗尽后的队列位置与余额，再根据调度日志判断实现是否正确。

## 一、实验准备

| 题目分支 | 参考分支 | 实验内容 |
| --- | --- | --- |
| `lab1` | `lab1_answer` | 多级反馈队列（MLFQ，单核三级） |

以下内核路径相对于 `os/src/`。测试在仓库根目录运行。

```bash
git switch lab1
git submodule update --init
```

### 已完成的适配

- 任务控制块已有队列层级 `level` 和本级剩余配额 `remaining_us`。新任务从 Q0 开始，配额为 10 ms。
- `charge_current()` 结算本轮用时，`reset_mlfq_level()` 设置层级并重置配额。时钟中断和主动让出已接入 `reschedule_current()`。

## 二、实验内容

### 第 1 关　多级就绪队列

**新增文件** `task/mlfq.rs`

```rust
// 新增：Q0、Q1、Q2 的运行配额，按优先级从高到低排列，单位为微秒。
const TIME_SLICE_US = [10_000, 20_000, 40_000];

// 新增：入队位置。
enum QueuePosition {
    Front, // 队首。
    Back,  // 队尾。
}

struct MlfqScheduler {
    ready_queue, // 新增：Q0 至 Q2 的就绪队列。
}
impl MlfqScheduler {
    fn new();                   // 新增：创建三个空队列。
    fn enqueue(task, position); // 新增：按任务层级 level 和入队位置 position 入队。
    fn fetch();                 // 新增：取最高非空队列的队首。
}
```

**修改文件** `task/mod.rs`

```rust
mod mlfq;      // 新增：接入调度器模块。
mod alt_sched; // 新增：接入轮转调度 RR 和步长调度 Stride 对照组。
```

**修改文件** `config.rs`

```rust
// 移除：运行配额 TIME_SLICE_US，改由 task/mlfq.rs 定义。
// 移除：实现 MLFQ 后，移除禁止 SCHED_ALGO=mlfq 的编译检查。
// 修改：调度算法标识 SCHED_ALGO_ID，RR 为 0，Stride 为 1，MLFQ 为 2，默认使用 MLFQ。
```

**修改文件** `task/task.rs`

```rust
// 移除：Stride 累计步长 stride_total 及 new()、fork() 中的初值。
// 修改：从 mlfq 模块引入 TIME_SLICE_US。
use super::mlfq::TIME_SLICE_US;

impl TaskControlBlock {
    fn fork(); // 修改：成功时返回 Some 包装的子进程句柄。
}
```

**修改文件** `syscall/process.rs`

```rust
// 修改：创建失败时返回 -1。
fn sys_fork();
```

**新增文件** `task/alt_sched.rs`

```rust
struct RrScheduler {
    ready_queue, // 新增：按入队顺序轮转。
}

struct StrideScheduler {
    ready_queue,  // 新增：保存任务和入队时的累计步长。
    strides,      // 新增：按进程号保存各任务的累计步长。
    virtual_time, // 新增：保存选中任务累加前的步长。
}
```

**修改文件** `task/manager.rs`

```rust
// 新增：统一就绪队列接口。
trait ReadyQueue {
    fn create();
    fn push(task, front); // front 为 true 时放入队首，否则放入队尾。
    fn pop();
    fn higher_ready(level); // 新增：检查更高层就绪队列。
    fn boost_all(now);      // 新增：检查周期性提升。
}

// 移除：TaskManager 中的步长选择逻辑。
// 新增：按 SCHED_ALGO 选择调度器，默认使用 MlfqScheduler。
type ActiveQueue = MlfqScheduler;

struct TaskManager {
    // 移除：虚拟时间 virtual_time 和原单队列。
    queue, // 新增：当前调度器 ActiveQueue。
}

impl TaskManager {
    fn new();                // 修改：调用 ActiveQueue::create()。
    fn add(task);            // 修改：新任务放到 Q0 队尾。
    fn fetch();              // 修改：调用 queue.pop()，保留选队开销统计。
    fn requeue(task, front); // 修改：调用 queue.push()。
}

struct ActiveBenchScheduler; // 修改：选队测试使用同一个 ActiveQueue。
```

运行 `python3 UTtests/test_lab1.py --stage 1`。检查 Q0 同级任务的运行顺序。

### 第 2 关　累计用时与降级

**修改文件** `task/processor.rs`

```rust
impl Processor {
    fn take_current(); // 修改：取出当前任务时清除本轮运行起点 run_started_us。
}
```

**修改文件** `task/mod.rs`

```rust
// 修改：统一处理时钟检查（Timer）和主动让出（Yield）。
fn reschedule_current(reason) {
    1. 结算当前任务本轮用时。
    2. 配额耗尽时降级（Q2 留本级），重置配额并放入队尾。层级改变时记录降级日志。
    3. 主动让出且仍有余额时，保留层级和余额，放回本级队尾。
    4. 已入队时调用 schedule() 切回调度循环。
    5. 否则更新计费起点，继续运行。
}

// 降级日志：[mlfq] demote pid={} from={} to={}

```

运行 `python3 UTtests/test_lab1.py --stage 2`。检查持续运行的任务按 Q0 → Q1 → Q2 降级。

### 第 3 关　抢占与周期性提升

**修改文件** `task/mlfq.rs`

```rust
struct MlfqScheduler {
    last_boost_us, // 新增：上次全局提升时间，由 new() 初始化。
}

impl MlfqScheduler {
    fn has_higher_ready(level); // 新增：检查更高层就绪队列。

    // 新增：处理周期性提升。
    fn boost(now) {
        1. 提升间隔为 0 或距上次提升不足设定间隔（默认 200 ms）时返回 false。
        2. 按 Q2、Q1 的顺序将就绪任务移至 Q0 队尾，重置配额并记录提升日志。
        3. 更新 last_boost_us，返回 true。
    }
}
```

**修改文件** `task/manager.rs`

```rust
fn boost_ready_tasks(now);  // 新增：委托调度器执行提升。
fn has_higher_ready(level); // 新增：委托调度器检查更高层队列。
```

**修改文件** `task/mod.rs`

```rust
// 修改：在降级和主动让出处理后增加提升与抢占。
fn reschedule_current(reason) {
    1. 执行就绪队列提升。原 Q0 任务保留顺序和余额。
    2. 若本轮发生提升且当前低层任务尚未入队，将它升至 Q0 队尾并记录日志。
    3. 若当前任务仍未入队且有更高层任务就绪，保留余额放回本级队首，记录抢占日志。
    4. 已入队时切回调度循环，否则更新计费起点并继续运行。
}

// 提升日志：[mlfq] boost pid={} from={}
// 抢占日志：[mlfq] preempt pid={} level={} remaining_us={}

```

运行 `python3 UTtests/test_lab1.py --stage 3`。检查跨级抢占时保留的余额和约 200 ms 的提升轨迹。
