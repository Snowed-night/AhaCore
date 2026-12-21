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

首次获取学生代码时，在 Linux 或 WSL 中执行以下命令。后续测试均在仓库根目录运行。[构建说明](https://github.com/Snowed-night/AhaCore#readme)

```bash
git clone --branch lab1 https://github.com/Snowed-night/AhaCore.git
cd AhaCore
git submodule update --init
```

---

## 四、实验内容

### 第 1 关　多级就绪队列

**功能**：建立 Q0、Q1、Q2 三个就绪队列。新进程进 Q0 队尾，调度器从最高非空队列取队首。本关先用固定 10 ms 观察同级轮转。

#### 1.1 实现三级就绪队列

**新增文件**　`os/src/task/mlfq.rs`　**修改文件**　`os/src/task/mod.rs`

```rust
pub(super) enum QueuePosition {
    Front,
    Back,
}

pub(super) struct MlfqScheduler {
    ready_queue: [VecDeque<Arc<TaskControlBlock>>; TIME_SLICE_US.len()],
}

impl MlfqScheduler {
    pub(super) fn new() -> Self {
        // 初始化 Q0、Q1、Q2 三个空队列。
    }

    pub(super) fn enqueue(&mut self, task: Arc<TaskControlBlock>, position: QueuePosition) {
        // 1. 从任务控制块读出 level，定位本级队列。
        // 2. 按 position 插入队首或队尾。
    }

    pub(super) fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
        // 1. 依次检查 Q0、Q1、Q2。
        // 2. 取出第一个非空队列的队首。全空时返回 None。
    }
}
```

#### 1.2 调整任务控制块

**修改文件**　`os/src/task/task.rs`、`os/src/syscall/process.rs`

保留 `priority`，移除 `stride_total`。新进程和子进程都从 Q0 开始，余额为 10 ms。`fork()` 改为返回 `Option`，失败时由 `sys_fork()` 返回 `-1`。

#### 1.3 在任务管理器中接入 MLFQ

**修改文件**　`os/src/task/manager.rs`、`os/src/config.rs`

让 `TaskManager` 和 `ActiveBenchScheduler` 共用队列接口。`add()` 将新任务加入队尾，`requeue_task()` 指定入队位置。保留原有的 `[AhaCore-EVAL]` 统计调用。

移除 `os/src/config.rs` 中对 `SCHED_ALGO=mlfq` 的 `compile_error!` 限制，默认采用 MLFQ。配额定义放在 `os/src/task/mlfq.rs`，RR 和 Stride 放在 `os/src/task/alt_sched.rs` 供对照。

### 第 2 关　累计用时与降级

**功能**：把同一进程在本级的各段 CPU 用时加起来，累计用满后降一级。时钟约每 10 ms 检查一次，Q1 和 Q2 的进程可以跨多次检查继续运行。

#### 2.1 记录与结算 CPU 用时

**修改文件**　`os/src/task/processor.rs`

沿用题目提供的计时与结算。只需在 `take_current()` 取走任务时清空 `run_started_us`，避免重复计时。下面的 `charge_current()` 步骤供阅读。

```rust
pub fn charge_current(now: usize) -> bool {
    // 1. 取出并清空计时起点。没有起点或当前任务时返回 false。
    // 2. 用 now 减起点得到本段用时。保留题目提供的超支统计。
    // 3. 从 remaining_us 扣除用时，最多扣到 0。返回配额是否耗尽。
}
```

#### 2.2 处理主动让出与配额耗尽

**修改文件**　`os/src/task/mod.rs`

原来的 `reschedule_current()` 用完配额就重置为 Q0。本关按级别降级。

```rust
pub(crate) fn reschedule_current(reason: RescheduleReason) {
    // 1. 结算实际运行时间，余额最低扣到 0。
    // 2. 用满时降一级。Q2 留在本级。重置所在层的配额。
    // 3. 用满或主动让出时，从运行器取出任务，置为 Ready 后排到队尾。仍有余额时保留层级和余额。
    // 4. 已有入队任务的上下文指针就切回调度循环。否则重记计时起点。
}
```

#### 2.3 检查时钟中断的调度入口

**阅读文件**　`os/src/trap/mod.rs`

时钟中断已调用 `reschedule_current(RescheduleReason::Timer)`。

**提示**　10 ms 是检查间隔，扣配额时用两次读钟的差值。

### 第 3 关　抢占与周期性提升

**功能**　支持跨级抢占和周期性提升，避免低层进程长时间不能运行。

#### 3.1 实现队列提升与优先级检查

**修改文件**　`os/src/task/mlfq.rs`

用 `has_higher_ready()` 检查比当前层级更高的队列。再给调度器增加 `last_boost_us: usize`，用于判断何时提升。

```rust
pub(super) fn boost(&mut self, now: usize) -> bool {
    // 1. 提升关闭或未到周期时返回 false。
    // 2. 依次取出 Q2、Q1 的队首，重置为 Q0 和 10 ms，接到 Q0 队尾。
    // 3. 保留原 Q0 的顺序和余额，更新提升时刻并返回 true。
}
```

#### 3.2 接入队列提升与抢占入队

**修改文件**　`os/src/task/manager.rs`

由 `boost_ready_tasks()` 和 `has_higher_ready()` 分别处理提升和优先级检查。沿用 `requeue_task()` 的队首、队尾参数，将被抢占的进程送回本级队首。

#### 3.3 在调度时接入提升和抢占

**修改文件**　`os/src/task/mod.rs`

```rust
pub(crate) fn reschedule_current(reason: RescheduleReason) {
    // 1. 结算用时。用满或主动让出时先按第 2 关入队，暂不切换。
    // 2. 到达周期时提升就绪队列。仍在运行的低层任务也升至 Q0 队尾，并重置配额。
    // 3. 当前任务尚未入队且有更高层任务就绪时，保留余额回本级队首。
    // 4. 已入队就用保存的上下文指针切换。否则重记起点。
}
```

**提示**　回看图 2：20 ms 时 A 被抢占，回 Q1 **队首**。100 ms 时 A 用满本级配额，回 Q2 **队尾**。若 A 用满配额仍回队首，它就会抢在 B 前面再跑一轮。

### 第 4 关　Linux 程序装载与进程退出（选做）

**功能**　装载 Linux RV64 程序，按进程使用的 ABI 分派系统调用。进程因信号终止时，按限额保存寄存器和用户栈等现场。

**自测**　按[复跑说明](https://github.com/Snowed-night/AhaCore/tree/oscomp-rv64-lab5/oscomp#镜像脚本和独立诊断)运行诊断探针，对照转储额度充足和不足时生成的文件与等待状态。程序装载另用静态链接、需要解释器和课程程序各试一次，检查能否正常退出。

## 五、实验测试

### 5.1 本地自测

以下命令在仓库根目录运行。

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

`ch5b_lab1_perf` 记录混合负载下短进程的响应时间、切换次数比、吞吐率、不同队列长度下的选队开销，以及防饥饿长进程的最长等待时间。只做分关检查时使用上表命令。

### 5.3 平台评分

```bash
python3 UTtests/grade_lab1.py --local-baselines
```

以下为平台分值；本地脚本仅作自测，输出分值以脚本为准。

| 测试项 | 分数 | 说明 |
| --- | ---: | --- |
| `ch5b_usertest` 与 `ch5b_utbase_perf` | 20 | 基线回归和原有接口检查各 10 分 |
| 第 1 关 多级就绪队列（S1A～S1C） | 16 | 同级轮转、入队次序及原有调度测例 |
| 第 2 关（2A、2B） | 32 | 逐级降级与主动让出后的累计用时 |
| 第 3 关（3A、3B） | 32 | 抢占回队首与周期性提升 |
| **总分** | **100** | |

### 5.4 提交方法

通过测评平台自动评测。使用学号注册并登录后，选择 **Lab 1 · 进程管理**，按照注意事项使用平台给出的 ZIP 提交或用 Git 开发并打包提交。实验报告无需手动上传，评测完成后可在平台提交详情页一键生成并排版下载 Word 版报告。

## 六、思考

1. 若进程每运行 2 ms 就主动让出 CPU，重新入队时又总能拿到完整的 10 ms 配额，它还能降入 Q1 吗？

2. 若 20 ms 时把 A 的 Q1 剩余配额重置为 20 ms，它将在哪个时刻进入 Q2？与图 2 对照，找出第一个发生变化的运行区间。
3. **从 Lab1 到 Lab2。** 子进程进入 Q0 前，`fork()` 先逐页复制父进程的用户内存。若子进程一运行就执行 `exec()` 换掉整个地址空间，刚才复制的哪些页可以省下来？

## 七、扩展阅读

- [rCore-Tutorial-Guide 第五章：进程及进程管理](https://learningos.cn/rCore-Tutorial-Guide/chapter5/index.html)
- [OSTEP 第 8 章：多级反馈队列](https://pages.cs.wisc.edu/~remzi/OSTEP/cpu-sched-mlfq.pdf)
- [OSTEP MLFQ 模拟器（mlfq.py）](https://github.com/remzi-arpacidusseau/ostep-homework/tree/master/cpu-sched-mlfq)

本指导书基于 [rCore-Tutorial-Guide 第五章练习](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)，并参考了 *周旭、刘真《计算机操作系统（第二版）》*。

选做参考代码见 [oscomp-rv64-lab5 分支的 os/src 目录](https://github.com/Snowed-night/AhaCore/tree/oscomp-rv64-lab5/os/src)。
