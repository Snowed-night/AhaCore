# 进程管理：多级反馈队列（MLFQ）调度实验

**“调度器看不见进程的未来，但进程刚刚跑过的每一毫秒，都在替自己说话。”**

## 一、实验简介

本实验在 AhaCore 中实现多级反馈队列（MLFQ）调度，基于 [rCore Tutorial 第五章](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)。

- **目标**　实现单核三级 MLFQ 调度
- **前置**　进程管理、上下文切换、时钟中断、`VecDeque` 与 `UPSafeCell`
- **验收**　通过 `ch5b_usertest`，按关卡核对调度轨迹

## 二、多级反馈队列调度

在时间片轮转调度中，就绪进程按顺序轮流占用处理机。时间片太长，后面的进程要等更久。时间片太短，进程切换就更频繁。多级反馈队列为不同级别设置不同长度的时间片，让短任务尽早运行，也让长任务在低层队列中连续运行得更久。

### 核心规则

**教材规则**　设置多个就绪队列。队列优先级从高到低，时间片从短到长。新进程进入最高级队列，用完本级时间片仍未完成时降一级。最高非空队列优先，最低级队列采用时间片轮转。

**本实验的约定**

- Q0、Q1、Q2 的本级配额分别是 10、20、40 ms。一个进程只记一份余额，累计扣除各段实际运行时间。余额尚未用尽时主动让出，回本级队尾并保留余额；若让出时刚好耗尽，先按降级重置处理。Q2 用满后重置配额，回本级队尾。
- 在检查点发现更高级进程就绪时，当前进程被抢占，保留余额回本级队首。每隔约 200 ms 提升低层任务，防止它们长期得不到处理机。

### 例子

**例 1（多级反馈队列）**：单核系统，A（0 ms 到达，需 75 ms）与 B（20 ms 到达，需 35 ms）均从 Q0 开始。每 10 ms 检查一次，20 ms 时先让 B 入队再检查抢占。进程完成即退出，无阻塞、让出和提升。

**思考**：结合规则与图 1，20 ms 时 A 的剩余配额是多少、去哪排队？100 ms 时 CPU 交给谁？

![三级就绪队列的降级与轮转路径](../assets/06-mlfq-equal-slice-quota-clean.svg)

*图 1　新进程进 Q0 队尾；用满配额未完成时在 Q0、Q1 降级，在 Q2 回队尾。*

![单核 CPU 时间线](../assets/07-mlfq-ab-timeline-clean.svg)

*图 2　横轴为 CPU 运行顺序，纵轴为进程获选时所在队列。*

- **20 ms**：A 在 Q0 跑满 10 ms 降入 Q1，又跑 10 ms，剩余配额 10 ms；B 到 Q0 抢占，A 回 **Q1 队首**。
- **30～60 ms**：B 用满 Q0 降到 Q1 队尾（在 A 后）；A 跑完剩余 10 ms 降入 Q2，随后 B 跑满 20 ms 降入 Q2。
- **100～110 ms**：A 用满 Q2 的 40 ms 回队尾，B 跑完最后 5 ms 退出（105 ms），A 随后完成（110 ms）。

## 三、实验要求

在 [AhaCore 仓库（lab1 分支）](https://github.com/Snowed-night/AhaCore/tree/2d24e9b0a7434948ec843bf70dba2115a47bdcf1) 完成实验，本文所有源码与测试路径均从仓库根目录出发。先看这两处了解原有的 Stride 调度器怎样选出进程、进程怎样让出 CPU：

- `os/src/task/manager.rs`：[TaskManager::fetch()](https://github.com/Snowed-night/AhaCore/blob/2d24e9b0a7434948ec843bf70dba2115a47bdcf1/os/src/task/manager.rs#L61)
- `os/src/task/mod.rs`：[suspend_current_and_run_next()](https://github.com/Snowed-night/AhaCore/blob/2d24e9b0a7434948ec843bf70dba2115a47bdcf1/os/src/task/mod.rs#L40)

| 优先级 | 时间片 | 累计配额 |
| --- | ---: | ---: |
| Q0（最高） | 10 ms | 10 ms |
| Q1 | 20 ms | 20 ms |
| Q2（最低） | 40 ms | 40 ms |

同级的时间片和配额取值相同，每个进程只需维护一个剩余配额 `remaining_us`。运行时扣除实际 CPU 用时，中途让出或被抢占时保留剩余配额。

下载 [lab1-judge.zip](../../tools/local-judge/starters/lab1-judge.zip)，按[本地评测指南](../testing/local-judge-commands.md)准备依赖。在解压目录完成实验，测试与提交命令见第五节。

如使用 Git 开发，按[构建说明](../../README.md#实验环境)准备环境，在 Linux 或 WSL2 中获取 `lab1` 分支。

```bash
git clone --branch lab1 https://github.com/Snowed-night/AhaCore.git
cd AhaCore
git submodule update --init --recursive
```

---

## 四、实验内容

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

## 五、实验测试

### 5.1 本地自测

在 **`lab1-judge.zip` 解压目录**运行 `make judge` 完整评测。分关测试命令如下。

```bash
make judge JUDGE_ARGS="--only MLFQ_STAGE1"    # 第 1 关
make judge JUDGE_ARGS="--only MLFQ_STAGE2"    # 第 2 关
make judge JUDGE_ARGS="--only MLFQ_STAGE3"    # 第 3 关
make judge JUDGE_ARGS="--only USERTEST UTBASE_PERF"    # 原有功能回归
```

单独检查 `S1A` 时，执行 `make judge JUDGE_ARGS="--only S1A"`。查询提示使用 `make judge JUDGE_ARGS="--hint S1A --hint-level 2"`。

在 **Git 分支根目录**可直接运行原生脚本，检查各关的内核行为。

| 测试阶段 | 运行命令 | 检查内容 |
| --- | --- | --- |
| 开始前 | `python3 UTtests/test_baseline.py --skip-stride` | 原有用户程序、内存映射和时钟接口。跳过 Stride 份额检查 |
| 第 1 关 | `python3 UTtests/test_lab1.py --stage 1` | 新进程进 Q0 队尾，同级按入队顺序轮转 |
| 第 2 关 | `python3 UTtests/test_lab1.py --stage 2` | 按实际用时扣减配额，用满后逐级降级 |
| 第 3 关 | `python3 UTtests/test_lab1.py --stage 3` | 抢占后保留余额并回队首，低层进程能定期提升 |

第 2、3 关会回归前面各关，并以 `LOG=DEBUG` 构建。降级、抢占和提升的调试日志格式如下。

```text
[mlfq] demote pid={pid} from={原层级} to={新层级}
[mlfq] preempt pid={pid} level={层级} remaining_us={剩余配额}
[mlfq] boost pid={pid} from={原层级}
```

### 5.2 性能测试

在完整评测包中执行 `make judge JUDGE_ARGS="--only LAB1_PERF --json out/perf.json"`，在 `out/perf.json` 的 `items` 中查看性能记录。

`ch5b_lab1_perf` 记录混合负载下短进程的响应时间、切换次数比、吞吐率、不同队列长度下的选队开销，以及防饥饿长进程的最长等待时间。只做分关检查时使用上表命令。

### 5.3 平台评分

下表列出必做功能分。性能分单独计算，5 项指标各 20 分，以平台复评结果为准。

| 测试项 | 分数 | 说明 |
| --- | ---: | --- |
| `ch5b_usertest` 与 `ch5b_utbase_perf` | 20 | 基线回归和原有接口检查各 10 分 |
| 第 1 关 多级就绪队列（S1A～S1C） | 16 | 同级轮转、入队次序及原有调度测例 |
| 第 2 关（2A、2B） | 32 | 逐级降级与主动让出后的累计用时 |
| 第 3 关（3A、3B） | 32 | 抢占回队首与周期性提升 |
| **总分** | **100** | |

### 5.4 提交方法

使用 Git 开发时，先按完整评测包内 `UTtests/lab.json` 的文件清单将修改同步到完整评测包。在解压目录执行 `make pack`，系统会重新完整评测并生成 `submit_proc.zip`。检查 `local_grade.json` 后，将该 ZIP 上传至 [Lab 1 · 进程管理 评测页面](https://seclog.91666.icu:60000/?lab=proc)。实验报告可在提交详情页生成并下载。

## 六、思考

1. 若进程每运行 2 ms 就主动让出 CPU，重新入队时又总能拿到完整的 10 ms 配额，它还能降入 Q1 吗？

2. 若 20 ms 时把 A 的 Q1 剩余配额重置为 20 ms，它将在哪个时刻进入 Q2？与图 2 对照，找出第一个发生变化的运行区间。
3. **从 Lab1 到 Lab2。** 子进程进入 Q0 前，`fork()` 先逐页复制父进程的用户内存。若子进程一运行就执行 `exec()` 换掉整个地址空间，刚才复制的哪些页可以省下来？

## 七、扩展阅读

- [rCore-Tutorial-Guide 第五章：进程及进程管理](https://learningos.cn/rCore-Tutorial-Guide/chapter5/index.html)
- [OSTEP 第 8 章：多级反馈队列](https://pages.cs.wisc.edu/~remzi/OSTEP/cpu-sched-mlfq.pdf)
- [OSTEP MLFQ 模拟器（mlfq.py）](https://github.com/remzi-arpacidusseau/ostep-homework/tree/master/cpu-sched-mlfq)

本指导书基于 [rCore-Tutorial-Guide 第五章练习](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)，并参考了 *周旭、刘真《计算机操作系统（第二版）》*。
