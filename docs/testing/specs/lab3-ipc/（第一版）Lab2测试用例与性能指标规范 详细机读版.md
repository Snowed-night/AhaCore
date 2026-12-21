> **V3 双轨 100 分体系同步说明（2026-12-21）**：本实验现顺延为 **Lab 3 · 进程通信（`lab3`/`lab3_answer`，新版入口 `UTtests/grade_lab3.py`，转发兼容 `grade_lab2.py`）**。必做机评 `100` 分（`R1~R3 15` + `W1A 7/W1B 7/W1C 8/W1D 7` + `P2A 10/P2B 9/P2C 9` + `S3A 8/S3B 8/S3C 6/S3D 6`），性能独立 `100` 分线性榜（5×20），报告由平台一键生成下载。
> 下文历史版本正文与实跑记录保持原样归档，最新权威权重以平台 `labs/*.json` 及各指导书第五节为准。


# AhaCore Lab 2 测试用例与性能指标规范（第一版）

_事件等待、阻塞管道与匿名共享内存｜RISC-V 64｜必做机评 95 分 + 报告 5 分 + 性能附加题 10 分（封顶 100）_

本文供测试程序、只读评测基座和 OJ 脚本的维护者使用。历史源码基线为 `lab2@bd13dda6` 与 `lab2_answer@af59d6d8`。验收要求是基于这两个版本制定的第一版评测契约。[Lab 2 指导书](../../指导书/Lab-2/Lab2.md) · [源码与测试快照](./参考资料/Lab2源码参考（lab2_vs_lab2_answer）.md) · [通俗易读版](./（第一版）Lab2测试用例说明（通俗易读版）.md)

## 一、测试矩阵与事实基线

每个子项采用全得或零分。硬判据使用线程状态转换与计数、返回值、有效数据、复制段和物理帧等可复现的事件。时间、吞吐量及 CSR 读数采用同机相对口径，进入 `performance_board`。

| 套件 | 得分项 | 分值 | 入口 |
| --- | --- | ---: | --- |
| `LAB2_REG` | R1 5、R2 5、R3 5 | 15 | `ch5b_lab2_reg.rs`、`test_ipc.py` 旧测例 |
| `IPC_STAGE1` | W1A 7、W1B 7、W1C 7、W1D 6 | 27 | `ch5b_ipc_stage1.rs`、`test_ipc.py --stage 1` |
| `IPC_STAGE2` | P2A 10、P2B 8、P2C 8 | 26 | `ch5b_ipc_stage2.rs`、`test_ipc.py --stage 2` |
| `IPC_STAGE3` | S3A 7、S3B 8、S3C 6、S3D 6 | 27 | `ch5b_ipc_stage3.rs`、`test_ipc.py --stage 3` |
| 实验报告 | 见报告评分表 | 5 | `reports/lab2.md` 或 `reports/lab2.pdf` |
| **必做合计** | `15 + 27 + 26 + 27 + 5` | **100** | 必做机评满分 95，人工满分 5 |
| `LAB2_PERF`（附加题） | Q0 2、Q1 2、Q2 2、Q3 2、Q4 2 | **+10** | `ch5b_lab2_perf.rs`、`grade_lab2.py --oj`（不占总分，加分封顶 100） |

`lab2` 已接入 PCB/TCB、线程级 MLFQ、阻塞和唤醒入口、跨周期补提升及 `WaitQueue::{register,wake_one,wake_matching,wake_all}`。起点的 512 B 管道在空读、满写时主动让出后重检，活目标的 `waitpid` / `waittid` 返回 `-2`。参考差异涉及 `syscall/process.rs`、`syscall/thread.rs`、`fs/pipe.rs`、`task/wait.rs`、`mm/memory_set.rs`、`syscall/mod.rs` 六个 `os/src/` 下的文件。发布 OJ 起点时由官方预接 480 分发，前五个文件留给学生实现。[源码快照 §2–6](./参考资料/Lab2源码参考（lab2_vs_lab2_answer）.md) · [指导书代码](../../指导书代码块/Lab2-进程通信实验指导书.md) · [内核改动 §三](../通用参考/内核改动.md)

| 号 | 业务接口 | 测试约定 |
| --- | --- | --- |
| 24、57、59 | `dup`、`close`、`pipe` | `pipe` 写回一对 FD，端点在最后对象引用释放时关闭，包括继承、复制和正在执行的 I/O 引用 |
| 63、64 | `read(fd,addr,len)`、`write(fd,addr,len)` | 返回已传字节数，空管道无写端时读返回 0，读端全关且非空写未提交时返回 -1，短写原子上限 64 B |
| 93、101、124 | `exit(code)`、`sleep(ms)`、`yield()` | 退出码为 `i32`，101 使用原生阻塞睡眠，单位 ms |
| 140、169、172、178 | `set_priority`、`get_time`、`getpid`、`gettid` | `TimeVal { sec: usize, usec: usize }` 的总微秒为 `sec*1_000_000+usec`，主线程 TID 为 0 |
| 214、215、220、221、222、260、400 | `sbrk`、`munmap`、`fork`、`exec`、`mmap`、`waitpid`、`spawn` | 260 接收有符号 PID，-1 等任意子进程。先写回退出码，成功后回收并返回 PID |
| 460、462 | `thread_create(entry,arg)`、`waittid(tid)` | 462 返回线程退出码，主线程、自身、无效或已回收目标返回 -1 |
| 463 / 464 / 466 | 互斥锁 create / lock / unlock | 继承同步原语 |
| 467 / 468 / 470 | 信号量 create / up / down | 同进程线程控制屏障 |
| 471 / 472 / 473 | 条件变量 create / signal / wait | 保留旧回归 |
| 480 | `shm_map(start,len)` | 固定读写权限 `prot=3`，成功 0、失败 -1。经 fork 保留可写共享属性，由 215 解除 |

## 二、公共用例规程与串口协议

### 2.1 窗口与隔离

测量期间保持启动器和交互 shell 静默。同进程采用信号量和原子状态，线程共享描述符表。跨进程可用独立控制管道或进程退出，fork 后关闭无用端点，包含 dup 和继承引用。前两关不得依赖 480。控制方确认目标进入被测调用并实际 block，尚未 wake 时才释放条件。

严格的等待区间是首次实际阻塞到触发事件前。用 413 按 `(pid,tid)` 取计数，硬断言为 `Δblock_cnt≥1`、无进展区间 `Δdispatch_cnt=0`、`Δyield_cnt=0`，授予条件后发生正常唤醒。若报告较宽的调用窗口切入次数，应同时单列初次与恢复切入。禁止通过用户态重试隐藏活目标返回 `-2` 或内核轮询。80 ms 和 150 ms 用于安排条件重叠。

测前预触达缓冲区、栈页并隔离无关任务。原生 sleep 沿用时钟与 idle 的到期处理。关闭调试刷屏。只有 R2 的可信轨迹证明 boost 打断受测片段时才 `[RETRY]`，最多冷启动重试 3 次。`qemu.py` 超时按单项覆盖、`AHA_QEMU_TIMEOUT`、缺省 20 s 的优先级读取。OJ 可设普通项 90 s、R2 和大块传输 120 s、性能批 300 s。超时用于宿主回收，构建或平台故障单独记录。

### 2.2 逐行解析

沿用 Lab 1 Python `re` 正则。剥离 CR/LF，单行一次输出，保留原串口日志。

```text
^\[PASS\] (?P<suite>[A-Z0-9_]+)(?:\.(?P<sub>[A-Z0-9_]+))?(?: (?P<kv>.*))?$
^\[FAIL\] (?P<suite>[A-Z0-9_]+)(?:\.(?P<sub>[A-Z0-9_]+))? reason=(?P<reason>\S+)(?: (?P<kv>.*))?$
^\[METRIC\] case=(?P<case>[a-z0-9_.]+)(?P<kv>(?: [a-z0-9_]+=[^\s]+)+)$
^\[TRACE\] (?P<kv>.*)$
^\[RETRY\] (?P<suite>[A-Z0-9_]+)\.(?P<sub>[A-Z0-9_]+) reason=(?P<reason>\S+)(?: (?P<kv>.*))?$
^\[SKIP\] (?P<suite>[A-Z0-9_]+)(?:\.(?P<sub>[A-Z0-9_]+))? reason=(?P<reason>\S+)(?: (?P<kv>.*))?$
^\[INPUT\] (?P<tag>[A-Z0-9_]+) key=(?P<key>\S)$
```

- 子项每次只输出一个终结结果。可恢复失败记录原因、清理并继续。FULL 模式由 `suite_finish()` 汇总，全过输出 `[PASS] <SUITE>` 并退出 0，有失败输出 `[FAIL] <SUITE> reason=subtest_failed` 并退出 1。
- 死锁或 panic 隔离至本次冷启动，保留已完成且有完整证据的独立结果。当前项记 `timeout` 或 `guest_panic`，其余未执行项独立启动补跑。匹配预期程序、ID、组合及样本重复号。拒绝冲突或重复终结行。以大小写不敏感的 `panicked at` 标记内核 panic。
- 指标键不重复，计数为十进制非负整数，返回码可带符号。时间、速率为有限非负数。不可用的展示指标带状态，串口用 `na`、JSON 用 `null`。新轨迹采用 `case=<key> event=<name>` 加场景和顺序字段。
- 收到 `[INPUT]` 只回写请求的单字节，不附回车换行。团队非对称场景可显式 `[SKIP]`。学生必测项需给出实际结果。

[Lab 1 机读规范 §3.0、§5](../Lab1-进程管理/（第二版）Lab1测试用例与性能指标规范%20详细机读版.md) · [Lab 1 OJ 实测 §1、§5、§8、§9.1](../Lab1-进程管理/Lab1-OJ评测工程改动设计方案.md)

## 三、跨实验只读观测 ABI

### 3.1 调用和兼容性

`UTtests/user/eval_abi.rs` 统一声明 RV64 小端 `#[repr(C)]` 类型与裸 `ecall`。以 `a7` 传调用号、`a0..a2` 传三个参数，`a0` 返回 `isize`。结构体按 8 B 对齐，字段顺序即布局。用户指针经范围、页权限及长度检查，通过现有支持跨页和 COW 的读写入口。写回失败返回 -1，消费型操作保留原记录。测例预触达可写缓冲区。

| 号 | 入口 | Lab 2 兼容要求 |
| --- | --- | --- |
| 410 | `SYSCALL_WAITPID_STAT(pid,exit_code_ptr,stat_ptr)` | 延续评测回收的 -1、-2、成功 PID 三种语义。两处写回都成功才移除 PCB。输出 Lab 1 `TaskSchedStat`（112 B），调度计入 `(pid,0)`，`exit_code` 为进程最终退出码。业务测例直接调用 260 |
| 411 | `SYSCALL_SCHED_METRICS(cmd,a1,a2)` | 保留 `READ=0`、`RESET=1`、`BENCH_FETCH=2`、`FEED=3`、`FEED_STOP=4`、`TRACE_CTL=6`、`TRACE_READ=7`、`SELF=8`。起点已提供原生 sleep(101)，旧 `PARK=5` 保留槽位并返回 -1。`SELF` 读取当前 `(pid,tid)` |
| 412 | `SYSCALL_MEM_STAT(cmd,stat_ptr)` | `READ=0`、`RESET=1`，沿用 `MemCowStat` 和物理帧、COW 事件统计 |
| 413 | `SYSCALL_IPC_METRICS(cmd,a1,a2)` | IPC 全局计数、线程统计和唤醒样本 |
| 414–429 | 预留 | Lab 3/4 |

410/411 的 Lab 1 类型、命令参数和布局直接继承 Lab 1 机读版 §6.1 A1。411 的 `SchedTraceEntry`、`GlobalSchedMetrics`、`SelfSched` 保持 48 B、112 B、24 B。R2 的 TID 级事件使用同一 `TRACE_CTL` 另行缓冲，窗口结束后由可信基座批量输出。FEED 沿用可信计划在 timer 检查前和空闲循环检查到期，创建准备就绪的任务。

412 的 `MemCowStat` 为 14 个 `u64`，共 112 B。字段按顺序为 `available_frames`、`min_available_frames`、`total_alloc_frames`、`total_dealloc_frames`、`cow_fault_cnt`、`cow_copy_cnt`、`cow_reuse_cnt`、`cow_fault_fail_cnt`、`cow_fault_total_instret`、`cow_fault_max_instret`、`cow_fault_total_cycles`、`cow_fault_max_cycles`、`kwrite_cow_cnt`、`cow_mode`。READ 成功返回 0，RESET 清零窗口计数并按当下可用帧数重置最低水位，保留模式字段。成功分配数、用户 store 缺页、内核写回 COW 分别计数。Lab 2 默认 `cow_mode=1`。[Lab 1 ABI §6.1 A1](../Lab1-进程管理/（第二版）Lab1测试用例与性能指标规范%20详细机读版.md)

### 3.2 413 命令与布局

| `cmd` | 命令 | `a1` | `a2` | 成功返回 |
| ---: | --- | --- | --- | --- |
| 0 | `READ_GLOBAL` | `*mut GlobalIpcMetrics` | 0 | 0 |
| 1 | `RESET` | 0 | 0 | 0 |
| 2 | `READ_THREAD_STAT(pid,tid)` | `*mut ThreadWaitStat`，输入前两字段 `pid,tid` | 0 | 0，写回整结构 |
| 3 | `READ_WAKE_SAMPLES` | `*mut WakeSample` | 容量，1～4096 条 | 实际写回并消费条数，空缓冲返回 0 |

未知命令、非零保留参数、未知或过期线程、无效用户范围均返回 -1。命令 3 在记录溢出后返回 -1，保留溢出标志至 RESET。按序消费，复制失败不推进位置。RESET 建立新窗口，清全局累计量和样本，保留线程存续期统计、模式值和调度状态。横跨 RESET 的旧 wake 不进新窗口，仍进入线程生命周期延迟统计。

```rust
#[repr(C)]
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
} // 96 B

#[repr(C)]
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
} // 80 B

#[repr(C)]
pub struct WakeSample {
    pub seq: u64,
    pub pid: u64,
    pub tid: u64,
    pub ready_us: u64,
    pub run_us: u64,
} // 40 B
```

- 线程统计从首次就绪开始，在退出时冻结，回收后保留至当前用例结束或相同 ID 复用。复用前清除同键旧条目和 pending wake，测试在可能复用前读取。`final_level` 为当前或退出时层级 0～2，`exited` 为 0/1。`total_run_us` 包含在线任务的当前运行片段，只读查询不重复结算。
- `block_cnt` 计实际 `Running→Blocked`，`wakeup_cnt` 计成功 `Blocked→Ready`，`dispatch_cnt` 计真正切入，`yield_cnt` 计 `RescheduleReason::Yield`，覆盖管道内部的轮询让出。`wakeup_delay_*` 只计成功唤醒后首次切入，单位 µs，允许零。初次入队、重复唤醒和未切回即退出均无完成样本。每个样本 `seq` 在本窗口单调递增。
- `pipe_*_calls` 计识别为管道的读写调用次数，包含返回错误或零长度。字节计数只加正返回值。内核解阻塞与内部循环不另计 syscall。端点以固定基座的类型判别或 59 成功后登记的 `Arc<dyn File>` 弱身份识别。dup、fork 保持身份，过期条目清理。观测不持有强引用，以免延迟 EOF。
- `shm_map_ok_cnt` 只计 480 返回 0。模式值由可信构建配置标注，`pipe_mode` 为 0 轮询、1 阻塞，`pipe_copy_mode` 为 0 逐字节、1 切片。学生默认目标模式为 block/slice，正确性按真实轨迹、复制段和校验结果判定。

### 3.3 官方旁路采集

| 位置 | 采集要求 |
| --- | --- |
| `os/src/task/mod.rs` | 可信状态埋点记录 block、有效 wake、yield、退出，退出前在取 current 前补 `charge_current(now)`。保留 `blocked_at <= last_boost_us` 补提升，以及先释放 PCB 借用再释放描述符和通知父进程的顺序 |
| `os/src/task/{processor,manager,mlfq}.rs` | 真正切入前计 dispatch 并配对 wake 样本。记账遇到空 current 时走已有空分支，去掉 `.unwrap()`。记录层级、余额和入队位置 |
| `os/src/syscall/mod.rs` | 分发 410–413、480，跟踪 63/64 管道与 480 结果。按线程保存当前系统调用号和序号，跨阻塞保留至返回。Lab 1 写回 COW 的旁路归因限制在执行线程的写回，等待期其他线程的分配不计入 |
| `os/src/mm/frame_allocator.rs`、`os/src/trap/mod.rs` | 复用 Lab 1 分配、释放、store COW 路径。S3A 在可信隔离测试轮由分配器提供有界的单次失败，并记录是否命中目标 480 |
| `os/src/fs/mod.rs` | 官方提供 `copy_pipe_span(dst: &mut [u8], src: &[u8])`。对等长非空切片执行 `copy_from_slice`，在已识别的 63/64 调用中记实际段长。学生计算环尾位置与段边界，Q3 用基座记录核验固定夹具。该原语只复制传入的连续段 |
| `os/src/eval/` | 计数、快照、样本与轨迹采用有界记录，明确标记溢出。窗口末批量输出。学生实现通过业务接口进入这些路径，无需手插评测钩子 |

历史快照用于确定业务调用和既有数据结构。410–413 的评测部署、逐次 wake 采样及连续段复制观测是本文定义的工程要求。

## 四、前向与基础并发回归（15 分）

### `LAB2_REG.R1`

| 字段 | 约定 |
| --- | --- |
| 文件 | `UTtests/user/ch5b_cow_probe.rs`（原样保留）、`UTtests/user/ch5b_lab2_reg.rs`（R1 专项）；由 `UTtests/test_ipc.py` 汇总。 |
| 指导书 | Lab1 第 1 关写时复制，Lab2 第 3 关 §3.1 前向回归及 §5.1 综合验收。 |
| 分值 | 5 分。原用例和专项均通过时计分。 |
| 前置 | 独立 QEMU 运行，412 提供 Lab1 原版 `MemCowStat`。页大小 `P=4096`，私有匿名区基址 `0x4000_0000`，`N=1024` 页，试验环境可用帧不少于 2048。控制管道和用户态采样缓冲均在基线采样前准备好。 |

1. 独立运行原用例 `ch5b_cow_probe`，按完整行匹配 `COW_TEST PASS`。记录最终退出状态。原用例异常时，继续启动 R1 专项。
2. R1 专项用 `mmap(base, N*P, 3)` 建立私有区。按页号及本轮种子写入首尾 8 字节哨兵。为准确取回收水位，第一次建图和解除映射用于预热同一页表路径。采样 `A0` 后在同一区间重新映射并填充，采样 `before_fork`。
3. 父进程 `fork()`。子进程先以只读方式核对全部哨兵，再通过管道报告就绪并等待命令。父进程收到就绪后采样 `after_fork`，此时父子均存活，目标页尚未发起写操作。要求 `after_fork.total_alloc_frames - before_fork.total_alloc_frames <= 64`。这 64 帧覆盖页表、栈和控制路径等开销，并与 1024 页的全量复制拉开差距。
4. 父进程通知子进程修改第 `seed % N` 页的首字节。子进程先预触达自己的采样缓冲和控制路径，用本节共享内存用例的「单次写采样」方法记录该次写入。要求 `Δcow_fault_cnt=1`、`Δcow_copy_cnt=1`、`Δcow_reuse_cnt=0`、`Δtotal_alloc_frames=1`，子进程回读新值。子进程报告后退出，父进程取得该子 PID 和退出码 `17`，重验全部父端哨兵，包括被写的字节，必须逐字节保持预设原值。
5. 父进程清理控制描述符并对整个私有区执行 `munmap`，返回 0。以与 `A0` 相同的稳定进程集合采样 `A1`，要求 `abs(A1-A0) <= 3`。水位的差值按有符号整数计算。记录 `fork_alloc_delta`、单次写 COW/分配差值、`a0`、`a1` 和 `elapsed_us`。耗时仅作观测。

**击穿点**　存活重叠时统计页帧可识别提前复制。子端单次真实写的缺页与新帧增量结合父端全区校验，可识别漏打 COW、先复制后伪装和私有页被当作共享页。完整回收水位可识别大块帧泄漏。

```text
[METRIC] case=lab2_reg.r1 legacy_ok=1 fork_alloc_delta=12 private_cow_fault_delta=1 private_alloc_delta=1 a0=20000 a1=20001 elapsed_us=82000
[PASS] LAB2_REG.R1
[FAIL] LAB2_REG.R1 reason=private_write_cow cow_fault_delta=0 alloc_delta=0
```

### `LAB2_REG.R2`

| 字段 | 约定 |
| --- | --- |
| 文件 | `UTtests/user/ch5b_lab2_reg.rs`（R2 专项）、Lab1 兼容 `UTtests/user/ch5b_w_burn6.rs`（Q0 哨兵）；可信评测底座从调度路径输出轨迹。 |
| 指导书 | Lab1 第 2～4 关 MLFQ 回归，Lab2 §3 与第 1 关 §1.1 的线程级调度、阻塞和唤醒前置机制。 |
| 分值 | 5 分。逐级降级、抢占与跨提升补偿全部通过时计分。 |
| 前置 | 单 hart 独立启动 R2，直属测试进程外无轮询 shell；以原生 `sleep`（调用号 101）、已提供的信号量同步。411 `SELF` 仅用于驱动 CPU 负载，411 `TRACE_CTL` 控制可信记录。Q0/Q1/Q2 配额为 10/20/40 ms，正常提升周期约 200 ms，实际配置由可信底座随轨迹输出。 |

可信底座在 `charge_current`、队列入队与取出、停止运行、提升、阻塞、唤醒状态提交点，将事件写入预分配缓冲。窗口结束后按 `seq` 输出，记录至少含操作对象的 `pid`、`tid`、实际层级和余额。结算附扣减前余额、实际扣减量、扣减后余额、是否用尽。入队附队首/队尾，提升附 `last_boost_us`，阻塞/唤醒附 `blocked_at` 与唤醒前后层级和余额。沿用 411 `TRACE_CTL` 的命令号和 `SchedTraceEntry` 布局，线程专项通过下述 `[TRACE]` 增补证据，不改变旧缓冲的元素布局。无论时间片多久，验收读取的都是实际就绪队列和 TCB 上的状态。

1. **逐级降级。** 控制线程创建同一 PID 的工作线程 A、B，记录各自不同的非零 TID，阻塞等待完成。A、B 做持续计算，部分 CPU 负载切成短段后主动 `yield_()`。用 411 `SELF.total_run_us` 驱动负载，避免把等待时长计入耗用。选择无提升干扰的目标前缀，要求同一线程的轨迹具备 Q0→Q1→Q2，且每次降级前的结算都把本级余额扣到 0。配额未耗尽的主动让出必须保留余额并回原级队尾，Q2 满额仍在 Q2，层级始终在 `[0,2]`。各线程的结算、入队和调度键按各自 TID 校验。
2. **高优先级抢占。** 单独开始一个窗口，控制线程依次创建长线程 A、B 后阻塞。A 和 B 均用尽 Q0 配额，A 进入 Q1 运行，B 在 Q1 待调度。A 首次在 Q1 读到自身状态后，以 411 `FEED` 请求下一时钟检查点投放一个已知短任务 C 到 Q0，设置 `start_delay_us=0, period_us=0, count=1`。FEED 是移植到 Lab2 可信底座的 Lab1 测试设施，原 Lab2 快照没有这项 syscall。底座在正常时钟调度检查前使 C 入队，具体投放、队列状态和剩余配额均以可信轨迹为准。
3. **抢占判定。** 在没有同期全局提升、C 已在 Q0 就绪、B 已在 Q1 排队且 A 经该次结算后仍有正余额的检查点，要求 A 立即以 `preempt` 原因回 Q1 队首，下一目标线程为 Q0 的 C。C 退出后 A 先于 B 恢复，A 入队与恢复时的余额均等于该次抢占扣账后的正余额。后续结算沿该余额继续扣减，耗尽后 A 降级，不能在恢复时重装 20 ms。若一次配置中出现「在目标检查点前因提升而错过有效带余量的检查点」的竞争，仅按可信轨迹的对应原因重试该窗口，最多重试 3 次。已出现有效检查点却未抢占、回错队列或重置余额，直接失败。
4. **跨阻塞补提升。** 独立窗口将工作线程 X 下沉到 Q2。X 调用 `sleep(101)`，请求时长取配置提升周期的两倍向上取整到毫秒，同期工作线程 K 持续计算以经过至少一次正常提升。要求可信轨迹有顺序 `X:block → boost → X:wake → X:dispatch`，X 阻塞至唤醒间调度次数为 0。唤醒前 X 应仍在 Q2，且 `blocked_at <= last_boost_us`。唤醒转为就绪时 X 回 Q0，余额恰等于 Q0 的完整配额，首次恢复在 Q0。另用独立窗口，以同样方法使线程 X 下沉至 Q2 后调用 `sleep(1)`，获取短阻塞对照，选择轨迹证实 `blocked_at > last_boost_us` 且期间无提升的窗口，校验唤醒时保留原级和阻塞时余额，排除「每次唤醒一律升 Q0」。两组均核验 413 的线程阻塞、唤醒计数与轨迹一致。控制线程按 TID 回收已退出的工作线程，并按 PID 回收 C，检查各任务退出码为 0。
5. **时间记录。** 保存 `run_us`、`remaining_us`、`blocked_at`、`last_boost_us` 和恢复时刻以复算事件。配额值和事件顺序为机制阈值，墙钟耗时只作观测和宿主挂死检测。仅目标前缀内的真实相位冲突允许重试。缺少降级、空轨迹、丢轨迹或没有观察到必要事件不能产生 PASS。

**击穿点**　按 PID 合并 TCB 计费会在两个 TID 的独立余额上暴露。按 tick 或让出次数降级无法满足扣账关系。抢占放回队尾会让 B 越过 A，重置配额会改变恢复余额。不补提升和无条件提升会分别在跨提升窗口与未跨提升窗口失败。

```text
[TRACE] case=lab2_reg.r2 seq=41 phase=preempt event=enqueue pid=7 tid=1 level=1 position=front remaining_us=9231
[TRACE] case=lab2_reg.r2 seq=82 phase=boost event=wake pid=7 tid=3 level_before=2 level_after=0 remaining_us_before=34211 remaining_us_after=10000 blocked_at=110000 last_boost_us=200000
[METRIC] case=lab2_reg.r2 demote_ok=1 preempt_ok=1 crossed_boost_ok=1 same_epoch_ok=1
[PASS] LAB2_REG.R2
[FAIL] LAB2_REG.R2 reason=preempt_not_front
[RETRY] LAB2_REG.R2 reason=unexpected_boost
```

### `LAB2_REG.R3`

| 字段 | 约定 |
| --- | --- |
| 文件 | `UTtests/test_ipc.py`、上游原样的 `ch7b_pipe_large_test`、`ch8b_threads_arg`、`ch8b_test_condvar`。 |
| 指导书 | Lab2 §5.1 中第 1～2 关的管道大块传输、线程回收和条件变量回归。 |
| 分值 | 5 分。三个程序全部通过时计分。 |
| 前置 | 使用 `BASE=1 CHAPTER=8 UT_TESTS=1`，保留 `user/` 子模块。构建与串口启动遵循公共评测规程。 |

1. 逐一运行 `ch7b_pipe_large_test`、`ch8b_threads_arg`、`ch8b_test_condvar`，每个命令建立独立的程序运行边界。记录实际程序名、执行完成与标记，防止前一程序的残留串口行满足下一程序。
2. 在各自运行窗口按完整行精确识别旧标记 `pipe_large_test passed!`、`threads with arg test passed!`、`test_condvar passed!`。三项均需成功退出，且无 panic、异常中止或超时。如果某项挂死或异常退出，重启 QEMU 验收剩余项。
3. 由宿主评分器统一输出 R3 结果和分项状态。机制断言为三个独立标记、正常退出及完成边界全部有效。耗时仅作观测，超时按公共协议处理。

**击穿点**　用例执行上游实测路径并独立绑定程序标记和完成状态。跳过任一程序、静态复用旧标记、打印标记后异常退出均不能得分。

```text
[METRIC] case=lab2_reg.r3 pipe_large_ok=1 threads_arg_ok=1 condvar_ok=1
[PASS] LAB2_REG.R3
[FAIL] LAB2_REG.R3 reason=legacy_case_failed app=ch8b_test_condvar
```

## 五、第 1 关　事件驱动等待（27 分）

本节程序为 `UTtests/user/ch5b_ipc_stage1.rs`。用原始 ecall 检查内核返回值。条件控制线程与被测等待线程使用独立账本项。下列串口片段为成功、失败两种运行的格式示例。

### `IPC_STAGE1.W1A` · 阻塞式 waitpid（7 分）

**对应指导书与前置条件**　`UTtests/user/ch5b_ipc_stage1.rs`。§4 第 1 关 1.1。用业务号 260，预先触达退出码缓冲。每轮新建子进程，先完成 fork，再创建辅助线程。父 PID 主线程与负责放行的辅助线程单独记录。

1. 先退后等。令子进程以 17 退出，辅助端观察其退出及父子关系。当目标可回收时，父进程用有效地址调用 260，要求返回目标 PID、写回 17，且没有新的 block。再调用一次返回 -1。
2. 先等后退。控制通道保持子进程存活。父线程单次调用 260，记录当前系统调用及 block。确认该线程已阻塞后，辅助线程在退出事件前读取计数，再发放行信号，子进程以 31 退出。父线程返回对应 PID 和 31。若过早收到 -2 或错误退出，则先记录失败，再放行清理。
3. 等任意子进程。两个子进程用不同退出码 41、42，均先停在各自控制通道。父进程调用 `waitpid(-1)`，确认父线程进入阻塞后只放行第二名。父必须醒来，返回第二名 PID 及对应状态。再放行第一名并回收。全回收后任意等待返回 -1。
4. 让另一个子进程以 53 退出。使用固定未映射用户地址请求写回，得到 -1，再用已预触达的有效地址取得同一个 PID 和 53。重复回收仍为 -1。

**断言与击穿点**　检查全部返回值和状态。先等分支 `block_delta>=1`，释放前无效 `dispatch_delta=yield_delta=0`，退出后有正确 wake 与恢复。计数来自被测父线程。采集阻塞及恢复时间供诊断，无绝对时间门槛。直接返回 -2、内部反复让出、忽略退出码指针失败或提前移除子进程分别命中上述分支。

```text
[METRIC] case=ipc_stage1.w1a block_delta=1 idle_dispatch=0 idle_yield=0 invalid_ptr_retry=1
[PASS] IPC_STAGE1.W1A
[FAIL] IPC_STAGE1.W1A reason=wait_not_blocked
```

### `IPC_STAGE1.W1B` · 阻塞式 waittid（7 分）

**对应指导书与前置条件**　`UTtests/user/ch5b_ipc_stage1.rs`。§4 第 1 关 1.1。使用原始 462 和独立线程闸门。所有有效目标以非负退出码退出，区分失败码 -1。

1. 让线程 T1 以 21 退出，读取其 `exited=1` 后调用 462。检查立即返回 21 且无新增阻塞，重复等待返回 -1。
2. 让 T2 先在闸门前保持存活。等待线程单次调用 462，控制线程确认其计数和当前调用号后才放行 T2，令其退出 37。检查仅在退出事件后恢复，返回 37。
3. 在 TID 复用之前检查等待主线程 `tid=0`、当前工作线程自身、远超已创建 TID 的无效值和再次等待 T2，各返回 -1，以上请求均无新增 block。

**断言与击穿点**　T2 等待的 `block_delta>=1`，事件前无效调度和让出均为 0，事件后有正常唤醒。显示唤醒时间差，无绝对微秒门槛。同进程多个 TID 分开采样，以击穿按 PID 混算、活目标返回 -2、等待自身死锁及重复回收。

```text
[METRIC] case=ipc_stage1.w1b block_delta=1 idle_dispatch=0 idle_yield=0 bad_tid_cases=4
[PASS] IPC_STAGE1.W1B
[FAIL] IPC_STAGE1.W1B reason=wait_not_blocked
```

### `IPC_STAGE1.W1C` · 空读与满写（7 分）

**对应指导书与前置条件**　`UTtests/user/ch5b_ipc_stage1.rs`。§4 第 1 关 1.2。两轮新建管道，分别独立测空读和满写。背景线程按固定批次做可校验的整数计算，通过原子计数公布批次进度。使用同进程闸门，切勿用被测管道作控制信号。

1. 空读轮。读线程调用单字节 read。控制方确认目标块住后，对端执行 `sleep(80)`。计算线程至少完成一批，放行前读取被测线程计数，随后写入一个已知字节。读返回 1 且数据吻合。
2. 满写轮。先写满 512 B 已知填充。另启写线程请求 768 B，确认其第一次阻塞后，读者 `sleep(80)`。计算线程持续工作。采集放行前计数后开始按定长读取，校验 512 B 前缀及 768 B 负载，无丢失或重复。写返回 768。
3. 在对端睡眠完成后才允许解除 I/O 条件。若计算线程还未完成一批，继续保持条件至其进度可观测。若目标在空读或满写调用内实际让出而无 block，监视者锁定 `wait_yielded`，仍按该轮顺序放行并完成清理。未进入有效 block、也未出现可归因的 yield 时记录 `wait_not_blocked`，失活由宿主隔离。

**断言与击穿点**　两轮各 `block_delta>=1`，首次阻塞后到对端动作前的无效 dispatch、yield 都为 0，后台在该窗口内至少完成一批且结果正确。窗口耗时、后台累计运行与完成耗时仅作观察。退回轮询会出现无 block 或让出增加，伪造返回值会被内容检查击中。

```text
[METRIC] case=ipc_stage1.w1c path=empty_read block_delta=1 idle_dispatch=0 idle_yield=0 worker_batches=3
[METRIC] case=ipc_stage1.w1c path=full_write block_delta=1 idle_dispatch=0 idle_yield=0 worker_batches=3
[PASS] IPC_STAGE1.W1C
[FAIL] IPC_STAGE1.W1C reason=wait_not_blocked
```

### `IPC_STAGE1.W1D` · 最后端点关闭与进程退出（6 分）

**对应指导书与前置条件**　`UTtests/user/ch5b_ipc_stage1.rs`。§4 第 1 关 1.2，兼容 `ch5b_ipc_probe` 的退出清理语义。对每个等待线程确认其已进入该管道系统调用并阻塞。

1. 空管道启动三个读线程，均读取 1 B。复制写端，先关一个写 FD，确认三个读者 wake 均不增加。关闭最后一个写端，三个读者全部醒来，各返回 0。
2. 满管道启动三个写线程，均要求写 16 B。无读操作前关闭最后读端，三者均恢复。因为未提交字节，必须全部返回 -1。另启独立轮，新管道用 513 B 长写先填满 512 B，写线程因剩余 1 B 阻塞。关闭最后读端后应返回已经提交的 512 B。一般规则为无进度 -1，有进度返回已写量。
3. 父子先建立观察管道，父只持读端，子只持写端。子进程再建内部管道并让兄弟线程空读。确认兄弟已阻塞后，子主线程用 `exit(17)` 退出。父读观察管道收到 EOF，随后回收同一子 PID，退出码为 17。断言兄弟任务唤醒、退出及观察端点释放，无额外继承引用。

**断言与击穿点**　读端 3/3、写端 3/3 唤醒并完成，首次关闭副本时无提前 wake，部分写返回精确进度，子退出与 FD 释放都完成。记录各子次序，不设紧墙钟上限。击穿只唤醒一名、把任意 close 当作末端关闭、关闭丢弃已写量、退出等待兄弟且不唤醒等错误。

```text
[METRIC] case=ipc_stage1.w1d reader_eof=3 writer_closed=3 partial_ret=512 proc_exit_code=17
[PASS] IPC_STAGE1.W1D
[FAIL] IPC_STAGE1.W1D reason=close_wake_incomplete
```

## 六、第 2 关　原子短写与批量复制（26 分）

本节程序为 `UTtests/user/ch5b_ipc_stage2.rs`。确认入队时观察目标 `(pid,tid)` 在相应读写调用内的 block 增量，依靠明确的控制信号操作下一步。固定小夹具与吞吐用例分别计分。

### `IPC_STAGE2.P2A` · 63 B/64 B 原子记录与 65 B 边界（10 分）

**对应指导书与前置条件**　`UTtests/user/ch5b_ipc_stage2.rs`。§4 第 2 关 2.2。建立 512 B 环形管道。使用不同字节标识 A、B 和填充 F，流校验按完整字节序列及逐记录内容执行。

1. 定向夹具分别取 `L=63,64`。写满 512 B 的 F，先放行 A 单次提交 L 字节，观察其阻塞，再放行 B 单次提交 L 字节并确认阻塞。控制器只读 16 B，然后取 A/B 的 wake 计数。正确路径两者均保持阻塞。若 A 被唤醒并分批写入，等待其再次阻塞，确保其现位于 B 后方。
2. 接着读 L 字节。正确路径放行 A，变体路径先放行 B。等待其完成后读足剩余填充，再腾出满足另一名写者条件的空间并读完。拼接各读请求的结果。正确流为 `F·A·B`。没有原子占位的定向变体产生 `F·A[..16]·B·A[16..]`。两条路径均继续收集完整数据，先报告内容交错，再报告提前唤醒。
3. 竞争夹具分四轮覆盖进程/线程与记录长 63/64 的组合。每轮两名写者各写 32 条，一个系统调用提交一条。每条首字节编码写者，第二字节编码序号，其余字节由二者和偏移生成。读者将读取结果拼接后按 L 切记录，要求 64 条均完整，每个写者序号 0～31 各出现一次。每轮先写并读出 19 B 填充，使环头偏置为 19，再写满 512 B 已知前缀，启动两名写者。两者确已阻塞后才读，先消耗前缀，再开始按记录检查。最后关闭无用写端并核对 EOF。参考夹具来自快照 §9 的 63 B 用例。
4. 65 B 夹具在管道预置 496 B 后放行长写者。它必须先利用 16 B 空位并因余量阻塞。此时放行一名 16 B 探针写者，要求它也阻塞，因为管道已满。随后从满管道读 512 B，校验 496 B 填充和长记录的前 16 B，再读完长记录及探针内容并核对各返回值。后半段的合法并发顺序按实际完成的记录验证。

**断言与击穿点**　短写零交错、零少报、零重复，63/64 边界均遵守一次提交。65 B 长写观察到部分进展且最终完成。输出计数与阶段顺序，时延仅作诊断。即使负载恰好不竞争，先填满再分两次放行的夹具也会发现按字节数 1 登记的错误。

```text
[METRIC] case=ipc_stage2.p2a records_per_run=64 mixed_records=0 short64_ok=1 long65_partial=16
[PASS] IPC_STAGE2.P2A
[FAIL] IPC_STAGE2.P2A reason=short_write_interleaved
```

### `IPC_STAGE2.P2B` · 按剩余空间唤醒（8 分）

**对应指导书与前置条件**　`UTtests/user/ch5b_ipc_stage2.rs`。§4 第 2 关 2.1 和 §六思考题 2。读端控制器、写者 A、写者 B 各有独立计数，使用非被测管道的控制信号。A 与 B 的 TID 在本次夹具内固定。

1. 先填 512 B，从空闲为零的状态开始。放行 A 请求 64 B 并确认实际阻塞，随后放行 B 请求 16 B 并确认实际阻塞。记录两者的 wake 起点。
2. 只读 16 B。此后不再操作被测管道，直到观察 B 完成、发现 A 被错误唤醒，或达到进度看门狗上限。B 必须先恢复并提交 16 B，返回 16。比较 A 的 wake、dispatch 增量，均为 0，完成标记仍为空。
3. 控制器再读 64 B。A 被唤醒并完成 64 B 写入。关闭写端后收完尾部，使用已知字节验证 B 的 16 B 位于 A 的 64 B 之前，同时核对填充与 EOF。

**断言与击穿点**　第一阶段 `Δwake_A=0` 且 `Δwake_B=1`，第二阶段 `Δwake_A=1`，各写调用返回足量。错误实现只唤醒队首时，A 的计数会首先暴露错误，B 不应在之后增加空间得到补救后被追记为通过。测量恢复延迟，绝对时间只作进度看门狗。

```text
[TRACE] case=ipc_stage2.p2b event=read seq=1 free=16
[METRIC] case=ipc_stage2.p2b a_wake_at_16=0 b_wake_at_16=1 b_ret=16 a_ret=64
[PASS] IPC_STAGE2.P2B
[FAIL] IPC_STAGE2.P2B reason=nonfitting_writer_woke
```

### `IPC_STAGE2.P2C` · 环回绕与出错后的推进（8 分）

**对应指导书与前置条件**　`UTtests/user/ch5b_ipc_stage2.rs`。§4 第 2 关 2.2。验证环缓冲和用户复制。在独立测试管道中调用，使用固定的未映射用户缓冲区作为参数错误样本，先确认合法缓冲和该地址独立。

1. 单线程顺序写 400 B、读 300 B，再写 412 B、读 512 B。校验第一个 300 B 的前缀及后续 512 B = 剩余 100 B + 新写 412 B。写从下标 400 跨过环尾，读从下标 300 跨过环尾。
2. 在同一数据通路继续发送 64 KiB。按 xorshift32 的 `x^=x<<13; x^=x>>17; x^=x<<5`（u32，种子 `0x2a71c9d3`）生成字节并取低 8 位。发送端按 4096 B 请求，接收端按 300 B 取数，最后一段取余。完整逐字节校验并对发送与接收流计算同一 CRC32/ISO-HDLC；校验返回总数和 EOF。
3. 读侧接力在空管道安排错误请求 E 和合法请求 G，各读 1 B。若 E 进入等待，排在 G 前。确认 G 已阻塞后只写一个字节，E 返回 -1，G 必须取到该字节。写侧接力填满管道，E 和 G 各写 16 B，确认队列准备后只读 16 B，E 返回 -1，G 提交 16 B。对端只触发一次，两个线程都完成之前不关闭端点或重复发条件。核对 E 的请求对被测数据与已写进度无影响。
4. 若实现入口提前拒绝错误缓冲区，记录 E 在入口返回 -1 且未入队，同时保留 G 等待、单次条件触发和完整数据检查。若 E 已入队，则需要其返回后 G 能推进，读取可信 wake 计数验证。给报告记录 `early_reject` 或 `handoff`，区分两个可观测路径。

**断言与击穿点**　固定夹具及 65536 B 流逐字节一致，大小、CRC、EOF 正确，两个错误请求各返回 -1，合法对端在唯一条件事件后真实完成。输出数据和等待进度。绝对耗时仅展示。错误的回绕索引、部分提交错误数据或失败后遗留睡眠等待者均导致失败。批量复制的实际段形状由 Q3 单独判定。

```text
[METRIC] case=ipc_stage2.p2c bytes=65536 checksum_ok=1 read_bad_ret=-1 write_bad_ret=-1 legal_completed=2
[TRACE] case=ipc_stage2.p2c event=progress op=read path=handoff
[PASS] IPC_STAGE2.P2C
[FAIL] IPC_STAGE2.P2C reason=peer_not_resumed
```

## 七、第 3 关　匿名共享内存（27 分）

本关使用页大小 `P=4096`，调用 `shm_map(start,len)`（480，成功返回 0，失败返回 -1）、私有 `mmap(start,len,3)`（222）、`munmap(start,len)`（215）。映射参数和长度用 RV64 的无符号字长传递，返回值按 `isize` 解释。`SHARED` 页在 `fork` 后保留写权限并继续引用同一帧，普通可写匿名页按 COW 继承。各子项单独采分。串口样例展示相应格式与示例值。

**单次写采样**　412 `READ` 延用 Lab1 全局 `MemCowStat`。在每个写窗口开始前，各角色分别写入自己的采样缓冲、栈和控制缓冲，预先完成这些非目标私有页的 COW。两个 412 输出缓冲各自对齐，能够在已写的页内完整放下结构体，位于目标映射之外。用可信 `eval_abi.rs` 的无栈写序列执行 `ecall 412 READ(before) → sb(target,value) → ecall 412 READ(after)`，寄存器携带地址与值，窗口内无额外用户写、日志、管道和统计重置。对端在预热握手后保持静默，同一次启动只运行试验任务，采样后再编组、比较和打印。必要时同时记录可信调度轨迹，确认窗口内无其他会分配物理帧或触发 COW 的任务。返回码或采样完整性不满足时记失败。

### `IPC_STAGE3.S3A`

| 字段 | 约定 |
| --- | --- |
| 文件 | `UTtests/user/ch5b_ipc_stage3.rs`；可信 `os/src/syscall/mod.rs` 与 `os/src/mm/frame_allocator.rs` 仅在受选试验轮提供分配失败注入。 |
| 指导书 | Lab2 第 3 关 §3.1 地址范围、冲突与逐页失败回滚，§3.2 系统调用。 |
| 分值 | 7 分。拒绝、旧映射保全、OOM 预检及真实分配失败回滚均须通过。 |
| 前置 | RV64/Sv39，测试区在用户地址空间且与现有映射无冲突。使用可信配置给出的用户地址上界 `UEND`（开区间上界，且 `UEND <= 1<<38`）。412 采样页、同叶页表的哨兵映射均提前映射并写入。预检与注入各有独立 QEMU 运行。 |

1. 在空闲基址 `B=0x4300_0000` 周围准备各 1 页私有/共享哨兵，建议置于 `B+P`、`B+3*P`，写入不同首尾图样。额外测试区须保持未映射。确保 `B+6*P` 到 `B+12*P` 均为空，依次调用 `shm_map(B+11*P,0)`、`shm_map(B+8*P+1,P)`、`shm_map(B+6*P,P+1)`，要求各返回 -1。空页覆盖未对齐请求可能向下、向上舍入得到的范围，使冲突检查无法掩盖缺失的对齐检查。本版 OJ 契约要求起址和非零长度均按 4096 对齐。
2. 先在 `UEND-P` 合法映射 1 页并解除，确认跨界输入的用户区前缀可用。分别提交上界起始 `(UEND,P)`、跨界 `(UEND-P,2*P)`、内核高地址 `(0xffff_ffff_ffff_e000,P)`、加法溢出 `(B,usize::MAX & !(P-1))`，要求各返回 -1。高地址只作为 syscall 参数，用户测例不解引用它。
3. 分别提交 `(B,2*P)` 与 `(B+2*P,2*P)`，让请求首个页为空、后续页与私有或共享哨兵重叠。各请求返回 -1 后，原哨兵首尾保持一致，两处空页都可重新执行 1 页合法映射并解除映射。每个非法请求独立做 412 前后采样，要求 `Δavailable_frames=0`、`Δtotal_alloc_frames=0`。合法探针的分配发生在对应采样窗之外。
4. **容量预检。** 读 412 的 `A=available_frames`。在隔离测试进程内，选从 `0x5000_0000` 起经可信构建布局核实为空的连续低地址区间，使用 checked 算术计算 `len=(A+1)*P`，确认结束地址仍小于或等于 `UEND`。请求返回 -1，`Δavailable_frames=0`、`Δtotal_alloc_frames=0`。记录 `request_pages=A+1` 并随后对同基址做一次 1 页合法映射和解除映射，验证流程可继续。若可信测试配置无法容纳这段虚拟地址，修复试验布局后重跑该轮。
5. **部分分配失败。** 另启一次 QEMU，由宿主任务选择器启用单次故障计划，学生内核二进制与其他轮一致。可信 480 包装层只匹配该轮可信测试进程的 `(pid,tid,start,len)`，开启该次调用的分配器门控。请求长度 3 页，位于已有哨兵锚定的同一叶页表，确保测试页已空、可用帧充足且无额外页表分配。分配器允许第一帧实际分配，随后一次分配返回 `None`，记录命中次数并自动解除，包装层在返回路径再次清除门控。故障计划由底座内部设置，任何用户态系统调用参数皆无法启用它。
6. 要求注入实际命中一次、480 返回 -1、`Δavailable_frames=0`、`Δtotal_alloc_frames=Δtotal_dealloc_frames>=1`。原哨兵值完整。以同起址同长度重新映射成功，写读三页首尾并解除映射成功。连续成功的重新映射排除残留映射项，动态帧差排除只删页表而泄漏数据帧。每个失败调用的 `elapsed_us` 记录到指标，耗时仅作观测。宿主汇总预检和注入两次记录，输出唯一的 S3A 结论。

**机制断言与击穿点**　越界和溢出使用真实的不同输入，重叠放在后续页，分配失败发生在至少一次成功分配之后。这组用例可区分预检短路、部分分配失败的释放和原有映射保全。旧快照的通用映射代码使用 `len.div_ceil(PAGE_SIZE)`，且差异片段未给出完整高地址上界检查。拒绝非页对齐长度和本节完整边界/注入验收属于本版发布验收要求。

```text
[METRIC] case=ipc_stage3.s3a invalid_ok=9 oom_precheck_ret=-1 request_pages=20001 available_before=20000 oom_avail_delta=0 inject_hits=1 rollback_alloc=1 rollback_dealloc=1 rollback_avail_delta=0 remap_ok=1 elapsed_us=840
[TRACE] case=ipc_stage3.s3a event=alloc_fail alloc_before_fault=1 inject_hits=1
[PASS] IPC_STAGE3.S3A
[FAIL] IPC_STAGE3.S3A reason=rollback_frame_leak alloc_delta=1 dealloc_delta=0
```

### `IPC_STAGE3.S3B`

| 字段 | 约定 |
| --- | --- |
| 文件 | `UTtests/user/ch5b_ipc_stage3.rs`、`UTtests/user/eval_abi.rs`；总体验收继续运行原版 `ch5b_ipc_probe.rs`，其原始标记为 `IPC_TEST PASS`。 |
| 指导书 | Lab2 §2 例 2、第 3 关 §3.1～3.2 及 §5.1。 |
| 分值 | 8 分。双向共享值、两次共享写零 COW/零分配、私有页真实 COW 缺一均失败。 |
| 前置 | 父进程用 480 建立 `S=0x4300_0000` 共享页，用 222 建立 `V=S+P` 私有页；父写 `S=7`、`V=11`，创建 `message` 与 `reply` 管道再 `fork`。 |

1. 父保留 `message.write`、`reply.read`，子保留 `message.read`、`reply.write`，双方关闭其余端点。子进程先预触达控制与样本页，确认初始 `S=7,V=11`，发送 1 字节 `READY` 后等待。父接收 `READY`，预触达自身样本缓冲。父子在全部写窗结束前都保留两页映射。
2. 父端单次写采样对 `S` 执行 `7→25`。要求该写窗口 `Δcow_fault_cnt=0`、`Δtotal_alloc_frames=0`。随后父端发 1 字节 `GO`，等待子端结果。子收到 `GO` 后要求 `S=25,V=11`。
3. 子端单独采样对 `S` 执行 `25→33`，要求 `Δcow_fault_cnt=0`、`Δtotal_alloc_frames=0`。结束该窗口后在另一个完整采样窗口对 `V` 执行 `11→99`。私有写必须 `Δcow_fault_cnt=1`、`Δcow_copy_cnt=1`、`Δcow_reuse_cnt=0`、`Δtotal_alloc_frames=1`，子端回读 `S=33,V=99`。两个窗口须使用独立快照与差值。
4. 子进程在 `reply` 传回该轮结果，父进程检查 `S=33,V=11`。父继续持有共享页并关闭 `message.write`；子确认 EOF，关闭 `reply.write` 并以预设状态退出。父回收子进程、确认 `reply` EOF、清理两页，所有预定读写返回值和回收退出码均须匹配。发现差值异常后锁定首个失败原因，在可继续时完成管道握手和清理。
5. 对父共享写、子共享写和子私有写分别输出 412 差值与观测耗时。每窗独立断言，耗时仅作观测。

**击穿点**　缺少 `PTEFlags::SHARED` 时，父在子仍持有页的窗口内首次写共享页，必然触发 COW 或失去双向可见性。若共享写的 `Δcow_fault_cnt` 或 `Δtotal_alloc_frames` 非零，优先报 `reason=shared_write_cow`，供 N4 校验。共享写正常但普通页被误标为共享时，独立私有窗口和父端旧值的断言都会失败。

```text
[METRIC] case=ipc_stage3.s3b parent_shm_cow_delta=0 parent_shm_alloc_delta=0 child_shm_cow_delta=0 child_shm_alloc_delta=0 child_private_cow_delta=1 child_private_copy_delta=1 child_private_alloc_delta=1 parent_shared_final=33 parent_private_final=11
[TRACE] case=ipc_stage3.s3b event=store actor=child window=private cow_delta=1 alloc_delta=1
[PASS] IPC_STAGE3.S3B
[FAIL] IPC_STAGE3.S3B reason=shared_write_cow actor=parent cow_delta=1 alloc_delta=1
```

### `IPC_STAGE3.S3C`

| 字段 | 约定 |
| --- | --- |
| 文件 | `UTtests/user/ch5b_ipc_stage3.rs`。 |
| 指导书 | Lab2 第 3 关 §3.1～3.2，共享页跨代继承及 `munmap` 生命周期，扩展 §5.1。 |
| 分值 | 6 分。 |
| 前置 | 在安静的单任务窗口预热 412 输出页、退出码缓冲和共享区所在页表路径。共享区大小 `N=8` 页，基址 `0x4300_0000`。预热结束、映射尚未建立时读取 `A0`。 |

1. 父映射 `N*P`，逐页记录首尾，使用由页号和种子决定的父代图样。父 `fork` 子进程。子先校验每页父代图样，再将所有页首尾改为子代图样，从子进程 `fork` 孙进程。父、子分别等待其直接子进程。
2. 孙进程校验全部子代图样，将所有页首尾改为孙代图样，显式 `munmap` 整个共享区后以预设状态退出。子进程回收孙进程，核对孙进程 PID 和退出码 `32`，继续校验全部孙代图样。子进程保留自身映射直到退出，父进程随后回收退出码为 `31` 的子进程并再次校验悬存的全部孙代图样。
3. 父在最后一个本地映射仍存活时采样 `A_owned`。随后父 `munmap` 整区，完成试验清理，以与 `A0` 一致的任务集合采样 `A1`。要求三代数据全对、所有回收和解除映射返回均正确、`A1-A_owned >= N`、`abs(A1-A0) <= 3`。第二个条件允许稳定区间内有少量页表保留，最后一次解除映射必须归还共享数据帧。
4. 记录 `a0`、`a_owned`、`a1`、有符号水位差与 `elapsed_us`。时间只作观测。三个进程的相对顺序由父子关系、退出码与实际等待结果证明。

**击穿点**　孙进程显式解除映射与子进程退出清理经过两条实际路径，任一提前释放、断开继承、只同步第一代或保留整组共享数据帧均有独立断言。

```text
[METRIC] case=ipc_stage3.s3c pages=8 a0=20000 a_owned=19991 a1=20000 final_delta=0 last_release_delta=9 elapsed_us=28100
[PASS] IPC_STAGE3.S3C
[FAIL] IPC_STAGE3.S3C reason=frame_watermark a0=20000 a1=19992
```

### `IPC_STAGE3.S3D`

| 字段 | 约定 |
| --- | --- |
| 文件 | `UTtests/user/ch5b_ipc_stage3.rs`。 |
| 指导书 | Lab2 第 3 关 §3.2、§2 例 2 双管道同步，扩展 §5.2 的 64 KiB 数据传输场景。 |
| 分值 | 6 分。 |
| 前置 | 父进程用 480 建立连续 `16*4096=65536` 字节共享区。共享区、`ready` 管道、`ack` 管道均在 `fork` 前建立。父进程作为生产者，子进程为消费者。在独立测例窗口采样 413，此期间只有两条控制管道发生管道读写。 |

1. 父保留 `ready.write`、`ack.read`，子保留 `ready.read`、`ack.write`，关闭各自无关端点。父在 `fork` 前采样 413 的全局管道计数作为起点，此后控制描述符上仅发生本项预定的读写。
2. 连续执行两轮，轮号为 1、2。父以 volatile 写入填满 16 页。页号 `i=0..15`，页内偏移 `j=0..4095`。用 `u32` 环绕运算计算 `x = seed ^ ((i+1)*0x9e3779b9) ^ ((j+1)*0x85ebca6b)`，再依次执行 `x ^= x >> 16`、`x *= 0x7feb352d`、`x ^= x >> 15`，写入该结果低字节加 `round*0x53` 的模 256 值。父再将轮号作为 1 字节令牌写入 `ready`，等待从 `ack` 读取等值轮号。收到确认前不能覆盖任何共享数据。
3. 子从 `ready` 读到当轮令牌后，以 volatile 读取逐字节检查整区，按同一规则独立计算期望图样，另记录逐轮 CRC32 供诊断。子校验完成后向 `ack` 写入同轮号。两轮图样不同，要求所有 131072 字节与逐字节期望一致，覆盖各页的首尾和边界。图样错误时可发送预留失败令牌以释放父端，并用子进程退出状态传递失败。
4. 父收到第二次确认后，读 413 全局计数，以便核对直到该刻的控制用量。每轮两个单字节读和两个单字节写，组合阈值为 `Δpipe_read_calls=4`、`Δpipe_write_calls=4`、`Δpipe_read_bytes=4`、`Δpipe_write_bytes=4`。之后关闭端点、回收子进程并解除映射。异常清理额外触发的 EOF 读取不计入该窗口。全部令牌读写应各返回 1，子进程按预期的成功状态退出。
5. 输出数据字节数、控制调用/字节数及耗时。S3D 仅以内容、顺序、返回值和控制量判分，耗时只作观测，吞吐量对比见性能场景 D。

**击穿点**　全页逐字节验证可识别映射段不完整和跨页错误，两轮覆盖能识别读取旧数据。双向令牌和字节计数可查出偷用管道传送数据本体、遗漏同步或用预设校验和替代真实读写。

```text
[METRIC] case=ipc_stage3.s3d pages=16 rounds=2 data_bytes=131072 pipe_read_calls=4 pipe_write_calls=4 pipe_read_bytes=4 pipe_write_bytes=4 mismatch_bytes=0 elapsed_us=22100
[TRACE] case=ipc_stage3.s3d round=2 event=ack control_byte=2 verified_bytes=65536
[PASS] IPC_STAGE3.S3D
[FAIL] IPC_STAGE3.S3D reason=payload_mismatch round=2 offset=65535
```

## 八、性能评测（附加题 +10 分）、定向验收与报告

### 8.0 测量约定

性能套件 `UTtests/user/ch5b_lab2_perf.rs` 使用套件 ID `LAB2_PERF`，包含 `Q0` 至 `Q4`，每项 **2 分**（合计 **+10 分**，作为附加题不占必做 100 分总分，达成后加分且最终总分不超过 100 分）。机制断言以只读测例的实际返回值、`413`/`412` 账本和只读基座轨迹为准。客机墙钟、吞吐量、唤醒延迟和客机 CSR 读数用于同机同负载的量级对比及 `performance_board`。看门狗只负责终止无进展场景，成绩由对应子项的完成状态与机制断言决定。

- 参考平台为 Intel i3-8350K x86_64 宿主、Docker 独占单核、`tmpfs`、QEMU 8.2 TCG 单线程、`-smp 1`。固定客机内存、RustSBI、编译器、优化级别及测例种子。同组学生与官方基线使用相同镜像配置和物理核，`LOG` 关闭，默认禁用 `-icount`，RV64 客机在该 x86_64 宿主上使用 TCG。
- 每场景先就绪、触页、预热，再读起始快照。计时窗内不输出串口，不包含构建、启动、映射、创建、清理和回收。以客机 `get_time`（169）在明确边界取微秒差；宿主 `perf_counter_ns()` 记录整次 QEMU 外围时长，供超时和环境诊断。团队消融和官方基线每配置默认采 5 次冷启动，首轮独立预热不入样本。学生 OJ 对每场景采 1 次有效测量，记录 `n=1`，无 IQR 和 CV。发布前锁定种子序列，成对配置每轮用相同种子，轮换运行顺序。
- 发布镜像前分别探测 `rdtime`、`rdcycle`、`rdinstret` 在 U 态是否可读。探测由独立子进程执行，父进程记录正常退出或非法指令退出 `-3`，必要时单独验证 S 态是否可读。同组只采用双方均支持且窗口、来源和语义一致的读数。默认无 `-icount` 的 QEMU 8.2 TCG 依 Lab 1 实测将 `rdinstret`、`rdcycle` 记作 `tcg_host_ticks`，展示比值时保留来源。只读基座未提供同窗口的 S 态采样时，U 态不可读就输出 `csr_status=unsupported rdinstret=na rdcycle=na` 中对应不可用项，JSON 记 `null`，相应榜单列无排名。在同一客机硬件线程上于传输两端读 CSR，差值覆盖该窗内用户、内核和调度。计数器可选诊断运行不得与正式成绩样本混用。[Lab 1 OJ 工程记录第 1、5、9.1 节](../Lab1-进程管理/Lab1-OJ评测工程改动设计方案.md)
- 传输有效带宽为 `payload_bytes × 1_000_000 / (elapsed_us × 1_048_576)` MiB/s，载荷按接收方完成校验的逻辑字节计一次。加速比保留方向，`time_speedup=baseline_elapsed_us/student_elapsed_us`、`throughput_ratio=student_mib_s/baseline_mib_s`、`instret_ratio=student_delta/baseline_delta`。场景 D 的分母分别使用同轮、同大小的管道路径。分母空缺或为零时比值记 `null`。展示实测值、样本量、中位数、用线性插值计算的四分位距和样本 CV。CV 为样本标准差除以均值，样本少于 2 或均值为 0 时记 `null`。`CV > 0.20` 标为 `unstable`，保留原始读数，机制分数按各自断言结算。
- 除 D 的专用控制管道，量测期间的测例同步使用用户原子量或非管道同步；`413` 的管道统计只计已确认的 Pipe 调用。用起止快照差分，不把 stdout、EOF 补查、FD 关闭或事后回收的开销混入传输行。串口标记由官方测试程序和只读基座生成，学生内核编译模式字段用于标注对照组。

### 8.1 Q0～Q4 测例

#### `LAB2_PERF.Q0` · 全场景输出完整性（+2 分）

| 规格字段 | 要求 |
| --- | --- |
| 测例文件、章节 | `UTtests/user/ch5b_lab2_perf.rs`，指导书 §5.2 与第 1～3 关。 |
| 前置条件 | A、B、C、D 的测量入口均已启动，评分进程持有本轮测例配置和种子，计数器能力由镜像探针锁定。 |
| 执行步骤 | 按 A、B 两个路径、C 两个块长、D 两个路径各两个规模收集九个唯一主键对应的 `[METRIC]`。每轮保留程序退出状态与串口日志；样本轮次 `rep` 由宿主评测器写入原始结果。 |
| 机制与时间断言 | 所有应有记录唯一、字段齐全、类型和单位匹配。整数计数非负，`bytes`、`chunk`、`rounds` 使用下文规定值，数据校验标志合法。C、D 的 `elapsed_us` 和 B 的延迟允许零。若计时分辨率导致 `elapsed_us=0`，使用 `time_status=coarse_clock mib_s=na`，其余时间样本使用 `time_status=ok`。探针确认不支持的 CSR 字段可用 `na`。此项核验报告完整性，客机耗时的数值仅作观测。Q1～Q4 的机制分另行结算。不得用空记录、`NaN`、`Inf`、占位零或补轮代替缺失数据。 |
| 防假实现 | 解析器按当前构建、场景、路径、块长、数据规模收集，拒绝重复、额外路径和跨轮拼接。Q0 与 Q1～Q4 分别结算。 |
| 串口 | `[PASS] LAB2_PERF.Q0` 或 `[FAIL] LAB2_PERF.Q0 reason=metric_missing`，重复或格式错误分别用 `metric_duplicate`、`metric_invalid`。 |

#### `LAB2_PERF.Q1` · 场景 A：空管道读等待与计算线程（+2 分）

| 规格字段 | 要求 |
| --- | --- |
| 测例文件、章节 | `UTtests/user/ch5b_lab2_perf.rs`，指导书 §4 第 1 关 1.2、§5.2。 |
| 前置条件 | 容量 512 B 的空管道。线程 R 经过起始门后只执行一次 1 B 原始 `read`，线程 W 做固定 `8_388_608` 步整数归约并每 `4096` 步发布进度。循环用不可折叠的输入和输出校验，W 在起始门打开之前不计工作。主线程负责延迟写入。基线来自 `baseline_lab2_poll.bin`。 |
| 执行步骤 | ① R 进入非管道起始门后，主线程记录 R 空读前的稳定快照，再开门。等待 R 进入此次空读，学生从 R 的 `block_cnt` 增量确认，轮询基线从 R 的 `yield_cnt` 增量确认。R 在打开起始门后、完成读之前无其他阻塞或主动让出。② 查询 R 的起始线程快照，记录 W 的初始进度，开启 W 起始门，主线程原生 `sleep(150 ms)`。③ 主线程唤醒后，如果 W 尚未执行完首个进度批次，继续等候该批次的非管道完成门。随后先读 R 的结束快照和 W 的进度，再向空管道写入由种子决定的 1 B。④ 校验 R 的原始读返回长度、字节，等待 W 完成并校验归约值。 |
| 机制与时间断言 | R 至少阻塞 1 次，释放前窗内 `idle_dispatch=Δdispatch_cnt` 等于 0 且 `idle_yield=Δyield_cnt` 等于 0。另从 R 本次空读前的稳定线程快照至释放前核验 `dispatch_cnt` 增量不超过 5。相比有效官方轮询基线对同一种子的 `idle_dispatch` 和 `idle_yield` 中位数，学生各减少至少 90%，按整数式 `10 * student <= baseline` 判定。官方基线两项均须为正，缺证据计平台错误。W 在等待窗内进度必须增加，最终迭代数与归约值正确。展示窗长、W 完成耗时、从线程账本读取的 `worker_run_us` 和相对基线比值。计算耗时只作观察。 |
| 防假实现 | 禁止用 R 的首次进入和拿到字节后的调度充当空转。R 在控制写入以前仍在等此次读，测试用运行时种子核对收到的字节及 W 的归约结果。 |
| 串口 | `[METRIC] case=perf.a path=<poll\|block> wait_ms=150 block_cnt=<u64> dispatch_cnt=<u64> idle_dispatch=<u64> idle_yield=<u64> worker_progress=<u64> worker_elapsed_us=<u64> worker_run_us=<u64> window_us=<u64> data_ok=<0\|1>`。`[PASS] LAB2_PERF.Q1`，或 `[FAIL] LAB2_PERF.Q1 reason=<empty_read_spins\|worker_no_progress\|payload_mismatch>`。 |

#### `LAB2_PERF.Q2` · 场景 B：事件唤醒延迟（+2 分）

| 规格字段 | 要求 |
| --- | --- |
| 测例文件、章节 | `UTtests/user/ch5b_lab2_perf.rs`，指导书 §4 第 1 关 1.1、1.2 与 §5.2。 |
| 前置条件 | 两个测试线程、两条方向相反的管道。控制线程使用用户原子门分段放行，核对参与任务的 `(pid,tid)`。每个子场景开独立的 `413 RESET` epoch。 |
| 执行步骤 | ① 双管道跑 200 轮。各轮先确认应答线程已阻塞在空的请求管道，再令请求线程写入带轮次号的消息并阻塞读取应答。应答线程读到请求以后，等控制线程确认请求线程的 `block_cnt` 后才发送正确回复。控制线程和线程之间的测试门使用原子量，参与数据读的线程无其他阻塞接口。② 单独开窗测 50 轮线程退出，固定同一等待线程，每轮另建目标线程并把它留在原子退出门前。控制线程确认等待线程的原始 `waittid` 已阻塞后才放行目标退出，每轮校验返回的独特退出码。③ 各窗读取 `413 READ_GLOBAL`，再用 `413 READ_WAKE_SAMPLES` 分批取完样本。按 `(pid,tid)` 与阶段屏障和序号顺序筛选对应唤醒，不计测试门、其它任务或启动清理期间的唤醒。 |
| 机制与时间断言 | 管道成功 200 轮，每方向目标恰有 200 次阻塞、成功唤醒与首次恢复，合计 400 个目标样本。`waittid` 恰有 50 次目标阻塞、成功唤醒与首次恢复。逐条校验 `run_us >= ready_us`、序号唯一递增、正确任务身份与阶段顺序。对完整 epoch 的同一批样本复算 `samples`、`total_us`、`max_us` 并与聚合快照核对，再对筛后的两个路径分别计算分位。延迟为 `run_us-ready_us`，排序后用 1 起始下标 `ceil(p*n)` 取 P50 和 P95，`max` 为末项。硬判据要求样本有效及全部轮次完成，延迟数值只作展示。 |
| 防假实现 | 先见到目标真实阻塞再释放，防止把已就绪的轮询任务或先退出再回收充作唤醒。禁止从总和、最大值或用户态 RTT 推算内核分位数。样本不可静默覆盖，异常计数、重复与丢失均失败。 |
| 串口 | `[METRIC] case=perf.b path=<pipe_pingpong\|waittid> rounds=<200\|50> samples=<400\|50> total_us=<u64> p50_us=<u64> p95_us=<u64> max_us=<u64> data_ok=<0\|1>`。可在窗口后输出 `[TRACE] case=perf.b event=wake seq=<u64> pid=<u64> tid=<u64> ready_us=<u64> run_us=<u64>`，由官方测例透传只读样本。`[PASS] LAB2_PERF.Q2`，或 `[FAIL] LAB2_PERF.Q2 reason=<wake_sample_mismatch\|round_incomplete\|payload_mismatch>`。 |

#### `LAB2_PERF.Q3` · 场景 C：跨环尾复制与大块管道吞吐（+2 分）

| 规格字段 | 要求 |
| --- | --- |
| 测例文件、章节 | `UTtests/user/ch5b_lab2_perf.rs`，指导书 §4 第 2 关 2.2、§5.2。 |
| 前置条件 | 容量 512 B 的新管道，`413` 读写计数、已保护的单片复制原语 `copy_pipe_span(dst,src)` 和官方夹具轨迹启用。`PIPE_COPY=byte` 是团队消融路径，学生 OJ 以默认实现参评。 |
| 执行步骤 | ① 以单线程写入 400 B 前缀，读走前 300 B。严格校验旧数据后，环区还有 100 B，`head=300`、`tail=400`、剩余 412 B。紧接着开独立证据窗，用同线程一次写满 412 B，再一次读出 512 B。逐字节核对结果等于旧前缀的余下 100 B 与新写入 412 B。② 分别以 `chunk=512` 和 `chunk=4096` 各传 `65_536 B`。每组用新管道和同样的 400 B 写入、300 B 读取偏置，把余留 100 B 当流前缀。生产、消费两方均执行 `65_536/chunk` 次原始调用，不用用户态 `read_exact`/`write_all` 掩盖短返回。消费者校验测量窗内的「100 B 前缀 + 65_436 B 载荷」，窗后再读并校验最后 100 B 载荷，确认全量。报告校验和供复核。 |
| 机制与时间断言 | 夹具内 `413` 必须观测到一次写成功 412 B、一次读成功 512 B，同一管道的写轨迹依序为 `112,300`，读轨迹依序为 `212,300`，每次调用恰两段，长度之和等于返回字节数。两批大块传输均须全量校验正确，窗口中 `write_calls=read_calls=128` 或 `16`，`read_bytes=write_bytes=65_536`。切片收益硬门槛是夹具用两次连续拷贝完成各个跨环逻辑操作，逐字节旧路径的环内步骤分别为 412 和 512。测量窗入站、出站各通过 65_536 B，但各有 100 B 一进一出落在窗边，按稳定流量作为吞吐分子。墙钟、MiB/s 与 CSR 比值仅用于展示 `slice` 相比 `byte` 的相对收益。 |
| 防假实现 | 固定偏置保证夹具的两段均非空。只读 syscall 包装在确认 Pipe 身份后按 `(pid,tid)` 关联调用、方向和管道身份。只读 `copy_pipe_span` 只有在完成实际非空切片复制后才记一段，由基座在窗后打印夹具轨迹。学生通过业务原语提交连续片段，无需插入评测钩子。核对夹具全量内容、段长、顺序、方向及调用 ID。模式值与用户打印的段数均不能作为切片执行证据。 |
| 串口 | `[TRACE] case=perf.c event=span_call pipe_id=<u64> call_id=<u64> pid=<u64> tid=<u64> dir=<write\|read> req=<u64> ret=<u64> spans=<u64> first=<u64> second=<u64>`。`[METRIC] case=perf.c path=pipe chunk=<512\|4096> bytes=65536 read_calls=<u64> write_calls=<u64> read_bytes=<u64> write_bytes=<u64> elapsed_us=<u64> mib_s=<f64\|na> time_status=<ok\|coarse_clock> rdinstret=<u64\|na> rdcycle=<u64\|na> data_ok=<0\|1>`。`[PASS] LAB2_PERF.Q3`，或 `[FAIL] LAB2_PERF.Q3 reason=<wrap_span_mismatch\|bulk_io_count\|payload_mismatch>`。 |

#### `LAB2_PERF.Q4` · 场景 D：管道数据面与匿名共享内存数据面（+2 分）

| 规格字段 | 要求 |
| --- | --- |
| 测例文件、章节 | `UTtests/user/ch5b_lab2_perf.rs`，指导书 §4 第 3 关 3.1、3.2 与 §5.2。 |
| 前置条件 | `shm_map(480)`，`fork`，两条控制管道，以及普通管道路径的一条额外数据管道。测试 `65_536 B`、`262_144 B` 两种规模，均分块为 4096 B。每种路径每规模单独创建父子。 |
| 执行步骤 | ① 普通管道路径为父子准备各自的触页私有缓冲区。共享路径在 `fork` 前创建本规模的匿名共享映射，用 `413` 前后快照专查 `shm_map_ok_cnt` 增量 1，确保缓冲区允许父子访问；映射、建进程和预热在窗外。② 父子用两条控制管道逐块交换按轮次变化的 1 B 通知和 1 B 应答。管道路径的父进程先发通知，再用一次原始 `write(4096)` 发载荷，子进程收到通知后一次原始 `read(4096)` 并校验完整数据。共享路径的父进程直接生成并写入对应共享页后发通知，子进程直接读取共享页并检验完整数据。同一对照轮次使用相同的数据生成算法及校验工作。③ 子进程每完成一块的真实校验才发应答，父进程验证应答后推进。父进程收到最后的合法应答即结束计时，采快照后再回收子进程及映射。 |
| 机制与时间断言 | 令 `N=bytes/4096`。普通管道 `read_calls=write_calls=3N`，共享路径 `read_calls=write_calls=2N`。普通管道每方向的 `pipe_*_bytes` 等于 `(4096+2)N`，共享路径等于 `2N`。机制收益为每块少 2 次管道系统调用及其 2 对 U/S 往返，省去 `4096 B` 用户至内核和 `4096 B` 内核至用户的载荷传递，仍有 4 次控制系统调用。上述拷贝口径是跨用户与内核的载荷字节，根据实测管道字节及共享数据实际校验推得。两种规模均须通过、两条路径的父子退出均正常。精确计数意味着管道额外调用减少三分之一，载荷跨用户/内核字节降为 0。两条路径的吞吐、墙钟和 CSR 比值入榜单，只有双方数据可比时才报告实测性能方向。 |
| 防假实现 | 父子须走不同地址空间，消息顺序、每块整块数据及应答逐项验证。若将载荷偷偷走控制管道、只校验首字节、用用户态重试隐藏短返回，公用账本或全量校验会揭示差异。 |
| 串口 | `[METRIC] case=perf.d path=<pipe\|shm> bytes=<65536\|262144> chunk=4096 read_calls=<u64> write_calls=<u64> read_bytes=<u64> write_bytes=<u64> shm_map_ok_cnt=<0\|1> elapsed_us=<u64> mib_s=<f64\|na> time_status=<ok\|coarse_clock> rdinstret=<u64\|na> rdcycle=<u64\|na> data_ok=<0\|1>`。`[PASS] LAB2_PERF.Q4`，或 `[FAIL] LAB2_PERF.Q4 reason=<pipe_cost_mismatch\|shm_map_count\|payload_mismatch>`。 |

表中 `\|` 写作候选值分隔符。串口只发送实际值。C、D 的每个 CSR 字段均有来源和状态，另带 `csr_source=<u\|s\|none> csr_semantics=<tcg_host_ticks\|unavailable>`。宿主侧计算 Q0 的完整性与 Q1 的基线差分断言，可将宿主最终判定直接归入成绩记录。客机如果输出完成标记，宿主须留存原始标记和独立复核结果。每个子项仅结算一次。功能失败时继续后续场景。若客机卡死，主机归因当前场景并从下一场景冷启动，保留已完成项。

### 8.2 双轨运行、基线与绘图

| 轨道 | 命令与产物 | 执行约束 |
| --- | --- | --- |
| 学生 OJ | `python3 UTtests/grade_lab2.py --oj --baseline-json /opt/oj/baselines/baseline_lab2_poll.json` | 官方由 `lab2@bd13dda6` 加同版只读 `eval` 与测例预编译 `baseline_lab2_poll.bin`，将基线二进制、统计 JSON 和版本清单以只读文件预置于镜像。学生只编默认内核。基线跑 A、C，D 的横向比较直接在学生内核跑两条路径。旧基线无匿名共享映射和阻塞回收，基线结果不纳入学生 Q0，B、D 的缺省旧基线单元记 `not_applicable`。 |
| 团队消融 | `python3 UTtests/bench_lab2.py --all --plot` | 在 `lab2_answer` 用 `PIPE_MODE=poll\|block` 与 `PIPE_COPY=byte\|slice` 跑四种组合。A 固定复制策略作 poll/block 成对比较，C 固定等待策略作 byte/slice 成对比较，D 在同一个 block/slice 镜像上对照普通管道与共享内存。B 的管道双向阻塞子场景仅在 block 组执行，线程退出子场景适用于四组。有意的消融配置按适用格子运行，不使用学生默认的 Q1、Q3 门槛给旧路径判功能失败。 |
| 重绘 | `python3 UTtests/bench_lab2.py --from-raw reports/bench/bench_raw.csv --plot` | 读已有数据和对应运行清单，重新分组、汇总和绘图，可在其它机器重绘，无需构建或运行 QEMU。 |

基线清单记录起点提交、只读基座与测例版本、二进制 SHA-256、QEMU 与 RustSBI 版本、机器和核绑定、客机参数、`icount` 状态、探针结果、种子和原始轮次。核对基线与平台分组的一致性，平台改变时在目标宿主的同一绑核配置重测预编译二进制并更新官方 JSON。缺失、校验失败或环境不匹配按评测设施错误报告。不同平台基线数据不用于推导相对收益。

团队产物统一写至 `reports/bench/`。至少含 `bench_raw.csv`（一行一个 `rep × config × case × path × size × chunk`）、`bench_summary.csv` 和 `bench_summary.json`（有效样本数、中位数、IQR、CV、相对比值、稳定性）、运行清单与逐轮串口日志。原始表区分 `ok`、`failed`、`unsupported` 与 `not_applicable`，汇总失败数量与原因，不把缺失数据填零。三张报告图使用相同的配置名、字节单位、轮次和数据来源。

| 输出图 | 数据和标注 |
| --- | --- |
| `fig1_poll_block.png` | 同一复制策略下 poll/block 各自的空读无效调度、让出次数与计算线程完成耗时。计数和时间分面，标明 150 ms 等待与每组样本量。 |
| `fig2_pipe_copy.png` | 固定等待策略下 byte/slice 在 512 B、4096 B 调用长度的 64 KiB 吞吐与耗时，比值由同轮配对计算，CSR 可比时列出同源比值。 |
| `fig3_pipe_shm.png` | 管道、共享内存两条 64 KiB／256 KiB 带宽曲线，固定块长 4 KiB，两条路径的 API 次数与载荷拷贝字节在附表列出。 |

### 8.3 定向负向验收

`UTtests/negative_checks_lab2.py` 在团队专用临时测试分支上，以同版 `lab2_answer` 正向输出为对照，一次只注入一个定向故障。复用官方只读基座与测试输入，执行目标功能用例。每次先核验应用的变体只改预定逻辑，再检查明确的目标 `[FAIL]` 原因和同套件其余可执行项的状态。测试结束撤销本次变体。编译失败、客机全局超时、通用 panic 或缺少串口标记均为验收脚本失败。该脚本用于课程发布前的功能回归和测例有效性验证，不参与学生得分。

| 编号 | 单点注入 | 触发和预期结果 |
| --- | --- | --- |
| N1a | 将学生白名单范围内 `Pipe::read/write` 等待分支退回释放借用后 `suspend_current_and_run_next()` 轮询。保持缓冲复制与端点语义。 | `W1C` 让对端延迟 80 ms。空读／满写等待出现 `block_cnt=0`、空转调度或让出增加。预期 `[FAIL] IPC_STAGE1.W1C reason=wait_not_blocked`，或在先观测到空转时输出 `reason=wait_yielded`。 |
| N1b | 将 `sys_waitpid` 目标仍存活时的阻塞分支退回返回 `-2`。 | `W1A` 先等后退分支在真实子进程退出前调用原始 `waitpid`，检查提前返回 `-2` 或没有完成阻塞观测。预期 `[FAIL] IPC_STAGE1.W1A reason=wait_not_blocked`。 |
| N2 | 将 `wake_fitting` 退化成只唤醒队首的 `wake_one()`，保留 64 B 原子边界。 | `P2B` 先证明 A(64 B)、B(16 B) 依序阻塞，读端只腾出 16 B。A 被错误唤醒并重新入阻塞，B 仍未完成。检查 A 的唤醒计数和 B 的完成标记后再放行清理。预期 `[FAIL] IPC_STAGE2.P2B reason=nonfitting_writer_woke`。判定前不再次操作这条管道，后续释放只用于清理。 |
| N3 | 去掉 64 B 短写的整体占位判定，使非空短写也按 `needed=1` 执行。保留原有长写路径和片段复制。 | `P2A` 先让等长 A、B 依次因满管道阻塞，随后只释放 16 B。变体使 A 写入 16 B 再阻塞到 B 后面，控制器确认 A 的再次阻塞后再读出一条记录长度。待 B 完成后按夹具继续收流。正确结果为 `F·A·B`，变体结果为 `F·A[..16]·B·A[16..]`（`F` 为填充数据）。预期 `[FAIL] IPC_STAGE2.P2A reason=short_write_interleaved`。 |
| N4 | 仅在 `MemorySet::shm_map` 路径把传入的 `PTEFlags::SHARED` 改成 `PTEFlags::empty()`，保留 `prot=3`、合法 PTE 的原权限规则及 `fork_cow`。 | 父、子均持页时，父首次写应在错误变体上触发普通私有页 COW 和新帧分配。`S3B` 的精确写窗先检测 `412` 差值，再继续握手与清理。预计 `[FAIL] IPC_STAGE3.S3B reason=shared_write_cow`，并可观察到双向共享可见性破坏。`SHARED` 的语义由 AhaCore 内核的 `fork_cow` 解释。 |

### 8.4 实验报告（5 分，人工评阅）

提交 `reports/lab2.md` 或 `reports/lab2.pdf`，按下表对四项分别给分。实验数据给出运行命令、配置、样本数、单位和原始数据路径。学生默认内核可使用课程提供的官方轮询对照与团队消融数据，标明提供者与配置；自己的成绩与课程对照数据分别注明版本。

| 评分维度 | 分值 | 验收证据 |
| --- | ---: | --- |
| 三张性能图及量化分析 | 2 | 图一含轮询与阻塞的无效调度、主动让出及对计算线程的干扰。图二含逐字节和切片复制的吞吐对照。图三含普通管道与共享内存在 64 KiB、256 KiB 的带宽曲线。每图给分子、分母、单位及同机条件，引用原始数据或可复现汇总表；分析比较机制相对值，并解释跑分方向、波动或计数器不支持对读图的影响。 |
| 状态转换与按需唤醒轨迹 | 1 | 给出至少一条实测 `Running → Blocked → Ready → Running` 时间线，标记条件检查、等待登记、释放借用、调度和重新检查条件。用 `P2B` 轨迹记录队列顺序、16 B 空位、B 完成和 A 在后续空位达到 64 B 时才完成，并解释 `wake_one()` 如何破坏进展。 |
| 三道指导书思考题 | 1 | 第一题解释为何 `waitpid`、`waittid` 和管道唤醒后需要循环检查。第二题推演 A 请求 64 B、B 请求 1 B、释放 16 B 时 `wake_one()` 的结果。第三题说明 Lab 3 如何通过目录组织、块缓存和断电一致性机制将数据可靠写入磁盘。 |
| 代码统计与诚信 | 1 | 提供 `git diff --stat <实验起点>...HEAD` 和核心文件改动说明，声明代码及数据来源、协作范围与独立完成情况，并署名。 |

未提交报告时 `report_score=null`，机评仍按 95 分输出。报告经人工登记后计入 100 分总评。

## 九、评测工程、构建与发布验收

### 9.1 文件归属和覆盖清单

OJ 从受保护的官方源树创建每次评测的工作目录，仅复制学生白名单内五个普通文件。拒绝 symlink、目录替换及超出白名单的内容进入构建树。用官方只读副本覆盖固定基座，即使提交包含同名文件也以官方副本为准。其余未列为白名单的路径采用官方版本。

| 归属 | 路径和处理 |
| --- | --- |
| 官方强制覆盖 · 内核 | `os/src/eval/`、`os/src/mm/frame_allocator.rs`、`os/src/syscall/mod.rs`、`os/src/task/mod.rs`、`os/src/task/processor.rs`、`os/src/task/manager.rs`、`os/src/task/mlfq.rs` |
| 官方强制覆盖 · 构建与输入 | `os/build.rs`、`Makefile`、`os/Makefile`、`UTtests/`、`user/`、`bootloader/` |
| 官方树中的配套固定入口 | `os/src/main.rs` 接入 eval、初始化可用计数器，`os/src/trap/mod.rs` 保留 Lab 1 COW 观测，`os/src/fs/mod.rs` 提供通用连续段复制 |
| 学生白名单 · 步骤与队列 | `os/src/syscall/process.rs`、`os/src/syscall/thread.rs`、`os/src/fs/pipe.rs`、`os/src/task/wait.rs`、`os/src/mm/memory_set.rs` |
| 发布起点的 480 | `syscall/mod.rs` 在官方基座提前分发 `480 => sys_shm_map(args[0],args[1])`，题目 `syscall/process.rs` 只提供返回 -1 的 stub。参考实现用合法映射入口替换 stub |

`user/` 是上游 Git 子模块。官方 `build_user.py` 工作在临时构建副本，按 CHAPTER=8 发现 `UTtests/user/ch5b_*.rs` 并注入 `user/src/bin/`，把共享内联汇编 `UTtests/user/eval_abi.rs` 注入 `user/src/`。程序用 `#[path = "../eval_abi.rs"]` 引用。构建结束清理临时注入，保留上游子模块的原始 Git 状态。`os/src/main.rs` 的 `#![deny(missing_docs)]` 与 `#![deny(warnings)]` 均启用。公开项、受 cfg 影响的导入、未使用的探针和编译参数须在每个支持的目标检查。

### 9.2 兼容命令和启动协议

| 入口 | 执行顺序与输出 |
| --- | --- |
| `python3 UTtests/test_ipc.py` | 保留原调用的五个旧测例和顺序，完成后运行第 1～3 关专项 |
| `python3 UTtests/test_ipc.py --legacy-only` | 只运行原五项，保留原始标记及兼容输出 |
| `python3 UTtests/test_ipc.py --stage 1/2/3` | `1/2/3` 为三个独立取值，选择对应专项。第 3 关并跑现有 `ch5b_ipc_probe`，不增加独立分值 |
| `python3 UTtests/grade_lab2.py --oj --baseline-json <path>` | 编译学生默认映像，用同一二进制依次运行回归、三关和 A～D 场景，导出成绩单。旧综合用例与 S3B 验收绑定，其他旧项分别计入 R1 和 R3 |
| `make run BASE=1 CHAPTER=8 UT_TESTS=1` | 进入原交互 shell，可用程序名手动运行 |

```text
ch5b_ipc_probe         IPC_TEST PASS
ch7b_pipe_large_test   pipe_large_test passed!
ch8b_threads_arg       threads with arg test passed!
ch8b_test_condvar      test_condvar passed!
ch5b_cow_probe         COW_TEST PASS
```

宿主 `qemu.py` 为 `run_app(app, selector, kernel, timeout)` 提供独立冷启动，`selector` 为 FULL、注册子项或子项内固定场景。官方镜像提供可选的可信启动器 `ch5b_lab2_launcher.rs`，由固定启动入口根据 OJ 启动方式加载。启动器先等待宿主选择，按受支持的名称和 selector 启动程序，将 selector 作为继承的专用控制输入传给自研程序，由可信测试读完并关闭。窗口内启动器用原生 sleep 保持挂起，禁止 shell 反复检查 260。真实结束状态由固定退出路径按测试根 PID 上报，启动器自身驻留。手动运行采用现有 shell，结构化单字符应答与启动菜单使用不同通道或阶段。部分执行后若超时，则单独启动剩余子项，不重编学生内核。

S3A 的注入轮由可信启动选择器登记，运行中不能由学生业务路径开启。基座根据测例任务身份及目标 480 的起始地址和长度建立一次性计划，注入计数由可信分配器提供。正常测试和故障轮共用同一内核二进制。

### 9.3 两轨构建与容器

- OJ 镜像为 Intel i3-8350K 单物理核、Docker、`tmpfs`、QEMU 8.2 TCG/RV64。固定 `-accel tcg,thread=single -smp 1`、内存和 RustSBI，默认关闭 `-icount`，禁止默认启用 `-icount shift=0`。容器单核独占，限制内存、进程数和网络，工作目录为可执行 tmpfs。跨架构采用 TCG。[架构与 KVM 说明](../通用参考/架构支持和kvm硬件直通.md) · [性能指标参考](../通用参考/性能指标参考.md)
- 构建 OJ 镜像时预装锁定的 Rust 工具链、组件、目标和依赖，包含 `rust-toolchain.toml` 指定组件，离线构建。为评测镜像配置专用 dockerignore，保留官方子模块、bootloader 和测试源码。复用仅来自官方的预热缓存。提交树和基线以只读方式挂载。评分产物写入单独输出目录。
- 预编译轮询基线使用 `lab2@bd13dda6` 加同版只读基座与测试，内含轮询和逐字节路径。封存 `baseline_lab2_poll.bin` 及 `baseline_lab2_poll.json`，默认位于 `/opt/oj/baselines/`。按同机、同核、同负载取得基线统计。学生只编默认映像，清除外部传入的 `PIPE_MODE` 和 `PIPE_COPY`；不得以学生代码构建轮询或逐字节对照。默认学生目标标记由信任的构建目标提供。
- 团队仅在参考分支提供 `PIPE_MODE=poll|block`、`PIPE_COPY=byte|slice`，拒绝非法值。`Makefile` / `os/Makefile` 透传，`os/build.rs` 对两变量发出 `cargo:rerun-if-env-changed`，配置 cfg 前先声明合法值。基线、学生 OJ、团队参数的允许集合分别由官方构建目标决定。默认团队镜像为 block/slice。按性能章节选择适用场景。

### 9.4 成绩文件

`grade_lab2.py` 写 `reports/grade.json`。对每个机评条目记录 `id,name,score,max_score,status,reason,duration_s,metrics`。合法运行的必做 `auto_score` 满分 95，`LAB2_PERF` 附加题 5 项 × 2 分共 +10 分（不占总分，最终总分 `min(100, auto_score + report_score + perf_bonus_score)`）。成绩未发布的基础设施中断设 `status="infra_error"`，受影响项及整卷 `auto_score` 置 null，并保留已完成条目的证据。报告未评阅时 `report_score=null`、`total_score=null`。评分后以给定 0～5 分更新报告和总分，重新计算校验值。

| 字段 | 口径 |
| --- | --- |
| `auto_score` / `auto_max` | 必做机评实际得分 / 95 |
| `perf_bonus_score` / `perf_bonus_max` | 性能附加题得分 / 10（Q0～Q4 各 2 分，不占总分，加分后封顶 100） |
| `report_score` / `report_max`、`total_score` | 报告实际得分 / 5，以及 `min(100, auto_score + report_score + perf_bonus_score)` |
| `mechanism_metrics` | 按子项和路径保存断言的实际计数、阈值、单位与结果 |
| `time_metrics` | 记录负载、窗口、样本数及采样来源，并列原始耗时和吞吐 |
| `performance_board` | 相对官方基线或同轮路径的可用对照，附来源、稳定性与样本数 |
| `git_commit`、`baseline_id`、`env` | 提交、预编译基线标识和运行环境，支持复核 |
| `grade_json_sha256` | 由可信宿主对删除该字段后的 JSON 求 SHA-256。编码为 UTF-8，键递归排序、`separators=(",",":")`、`ensure_ascii=False`、`allow_nan=False`，末尾无换行。十六进制小写写回字段，宿主以同样规则验证 |

### 9.5 零答案泄漏与发布门禁

`UTtests/check_no_leak_lab2.py` 比较同版本学生起点和参考分支的 `os/src/eval/`。以 Git blob 枚举相对路径集合并比较每个文件的字节，报告缺项、额外文件及差异。扫描学生起点的有效 Rust 定义、字段和实现，确认无 `wake_fitting`、`ATOMIC_WRITE`、`PipeState::readers/writers`、`MemorySet::shm_map` 实体，允许必要的 480 分发和返回 -1 的 stub。测试代码与文档出现标识符可以解释用例，不能据此代替语法或路径检查。

以官方构建命令在起点验证 `PIPE_MODE=block`、`PIPE_COPY=slice` 分别命中明确的 `compile_error!`，确认实际原因。起点默认构建与预编译基线应通过编译门禁。参考分支需验证默认和完整团队组合。禁止把参考实现包含在学生镜像的可见源码或条件编译分支中。连续段函数共享给两分支，仅包含通用的单片复制。

发布按顺序取得正向参考 95 分、五个旧标记、各分关、N1～N4 定向结果、只读覆盖、子模块洁净、有效成绩校验和与完整基准产物的证据。快照中的历史 PASS 仅支持旧验收，S3A 页对齐、R2 线程轨迹、各性能分和定向门禁均以部署后的实际试验为准。[Lab 1 OJ 工程记录](../Lab1-进程管理/Lab1-OJ评测工程改动设计方案.md) · [Lab 1 通俗版](../Lab1-进程管理/（第二版）Lab1测试用例说明（通俗易读版）.md)
