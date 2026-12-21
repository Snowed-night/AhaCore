> **V3 双轨 100 分体系同步说明（2026-12-19）**：本实验现为 **Lab 1 · 进程管理（纯 MLFQ，`lab1`/`lab1_answer`）**，COW 章节已迁入 `../Lab2-内存管理/`。必做机评 `100` 分（`USERTEST 10` + `U1~U5 10` + `S1A 8/S1B 5/S1C 3` + `2A 16/2B 16` + `3A 16/3B 16`），取消 5 分报告分（平台一键生成 Word）；性能测试独立为 `100` 分线性榜（5×20）。
> 下文历史版本正文与实跑记录保持原样归档，最新权威权重以平台 `labs/*.json` 及各指导书第五节为准。


# AhaCore Lab 1（COW + MLFQ）：测试与性能评测规格书（V2.1 定稿版）

> **文档定位**：面向下游代码实现 Agent、学生 OJ 自动评测平台（`Intel i3-8350K + Docker + QEMU TCG`）及项目团队消融实验的严谨工程规格书；人类阅读速览请见同目录 [（第二版）Lab1测试用例说明（通俗易读版）.md](./（第二版）Lab1测试用例说明（通俗易读版）.md)。
> **适用范围与仓库基准**：
> - 仓库地址：`https://github.com/Snowed-night/AhaCore`
> - 核心分支与提交：
>   - `main`：基线内核（Stride 调度 + `spawn` + 匿名 `mmap`/`munmap` + 10MHz `get_time` 跨页写回 + `exec` 堆边界复位）
>   - `lab1@ccb45a65`：学生实验起点分支（`os/` 与 `main` 相同）
>   - `lab1_answer@c9d1e3b9`：官方参考实现（第 1 关 COW + 第 2～4 关单核三级 MLFQ）
> - 兼容保留说明：目录名 `UTtests/` 与构建开关 `UT_TESTS=1` 沿用历史工程（原名 `UTcore`）仓库既有命名约定，以确保现有 `Makefile` 与 `UTtests/build_user.py` 无缝兼容；文档其余部分全局统一使用 **AhaCore**。
> - 构建约束：`user/` 为上游 git submodule，**严禁直接修改**；所有自研用户态测试程序与辅助负载一律存放在 `UTtests/user/` 且文件名以 `ch5b_` 开头，由 `UTtests/build_user.py` 在编译期注入 `user/src/bin/` 并于构建结束后自动清理（若遇同名文件冲突则报错中止）。

---

## 一、测试体系总览、关卡映射与代码树规划

### 1.1 100 分制分值分配总表（精确到子测例）

本规格书采用 **100 分制**，共由 **6 个功能/性能评测套件 + 1 份原有回归套件 + 1 份实验报告** 组成，所有子测例分值精确汇总如下：

| 序号 | 套件 / 交付物（`UTtests/user/` 或路径） | 对应指导书范围 | 性质 | 分值构成（子项明细） | 满分 |
| ---: | --- | --- | --- | --- | ---: |
| 1 | `ch5b_usertest`（上游原有） | 原第五章前向兼容（排除 `ch5_stride`，校验 `sys_set_priority`） | 基线回归 | 整体回归通过 | **10** |
| 2 | `ch5b_utbase_perf.rs`（新建） | 基线五大改动功能与微基准 | 基线验证 | `U1`(2) + `U2`(2) + `U3`(2) + `U4`(2) + `U5`(2) | **10** |
| 3 | （已迁至 Lab 2 内存管理 `MM_STAGE2`） | — | — | V3 起 COW 移入新 Lab 2 | **0** |
| 4 | `ch5b_mlfq_stage1.rs`（新建） | **第 2 关：多级就绪队列与同级轮转** | 分关验收 | `S1A`(5) + `S1B`(3) + `S1C`(2) | **10** |
| 5 | `ch5b_mlfq_stage2.rs`（新建） | **第 3 关：累计用时与逐级降级** | 分关验收 | `2A`(10) + `2B`(10) | **20** |
| 6 | `ch5b_mlfq_stage3.rs`（新建） | **第 4 关：抢占回队首与周期提升** | 分关验收 | `3A`(10) + `3B`(10) | **20** |
| 7 | `reports/lab1.md` / `.pdf` | 实验报告（图表、轨迹、思考题、代码与诚信声明） | 报告规范 | 图表(2) + 轨迹分析(1) + 思考题(1) + 统计与声明(1) | **5** |
| **必做合计** | | | | `10 + 10 + 25 + 10 + 20 + 20 + 5`（必做机评 95 + 报告 5） | **100** |
| 8 | `ch5b_lab1_perf.rs`（附加题） | 模块 A（内存/创建）+ 模块 B（MLFQ 性能与消融） | 性能附加题 | `P0`(2) + `P1`(2) + `P2`(2) + `P3`(2) + `P4`(2)（不占总分，加分后封顶 100） | **+10** |

### 1.2 指导书关卡与仓库评测入口映射表

指导书共分 **第 1～4 关**，而仓库现有脚本 `UTtests/test_lab1.py` 仅从 MLFQ 部分开始编号（`--stage 1/2/3`）。为消除歧义并严格保持向下兼容，建立如下显式映射：

| 指导书关卡编号与名称 | 仓库原生入口命令 | 兼容别名 / `Makefile` 目标 | 新增 V2 验收套件 | 原有回归 / 兼容保留项 | 编译日志模式 |
| --- | --- | --- | --- | --- | --- |
| **基线检查**（五大改动） | `python3 UTtests/test_baseline.py` | `make test-baseline` | `ch5b_utbase_perf` | `ch5b_exec_heap_probe`、`ch5b_gettime_crosspage`、`ch5b_mmap_regression`、`ch5b_spawn_ptr_probe` | 关闭（`LOG=` 空） |
| **第 1 关：写时复制（COW）** | `python3 UTtests/test_cow.py`（无 `--stage`） | `make test-cow` | `ch5b_cow_suite` | `ch5b_cow_probe`、`ch5b_usertest` 及基线 4 个 probe | 关闭 |
| **第 2 关：多级就绪队列** | `python3 UTtests/test_lab1.py --stage 1` | `python3 UTtests/test_lab1.py --level 2` / `make test-lab1 STAGE=1` / `LEVEL=2` | `ch5b_mlfq_stage1` | `ch5b_mlfq_probe`（`S1C` 输出 `任务 1 同级轮转通过`） | 关闭 |
| **第 3 关：累计用时与降级** | `python3 UTtests/test_lab1.py --stage 2` | `python3 UTtests/test_lab1.py --level 3` / `make test-lab1 STAGE=2` / `LEVEL=3` | `ch5b_mlfq_stage2`（含 stage 1 回归） | `ch5b_mlfq_probe`（`LOG=DEBUG` 检查 `demote`，输出 `任务 2 累计用时与降级通过`） | **`LOG=DEBUG`** |
| **第 4 关：抢占与周期性提升** | `python3 UTtests/test_lab1.py --stage 3` | `python3 UTtests/test_lab1.py --level 4` / `make test-lab1 STAGE=3` / `LEVEL=4` | `ch5b_mlfq_stage3`（含 stage 1～2 回归） | `ch5b_mlfq_probe`（`LOG=DEBUG` 检查 `preempt`/`boost`，输出 `任务 3 抢占与周期性提升通过`） | **`LOG=DEBUG`** |

**向下兼容硬性规则**：
1. 运行 `python3 UTtests/test_lab1.py --stage N`（`N ∈ {1, 2, 3}`）时，脚本**必须先按原有逻辑运行 `ch5b_mlfq_probe` 并保留原中文通过提示**（`任务 1 同级轮转通过`、`任务 2 累计用时与降级通过`、`任务 3 抢占与周期性提升通过`），再顺序执行对应的 V2 关卡套件（且 `--stage 2` 自动回归 stage 1，`--stage 3` 自动回归 stage 1～2）。
2. `UTtests/test_lab1.py` 新增 `--legacy-only` 参数（仅执行原 `ch5b_mlfq_probe` 逻辑）和 `--level {2,3,4}` 参数（与 `--stage {1,2,3}` 等价）。
3. `UTtests/test_cow.py` 保留运行 `ch5b_cow_probe`（`COW_TEST PASS`）及基线 probe，新增运行 `ch5b_cow_suite`（支持 `--legacy-only` 退回旧行为）。

### 1.3 代码树组织规划

```text
AhaCore/
├── Makefile                              # [修改] 透传 UT_TESTS/LOG/SCHED_ALGO/COW_MODE/MLFQ_BOOST_US/TIMER_HZ；
│                                         #        新增 test-baseline / test-cow / test-lab1 / grade-lab1 / bench-lab1
├── grade-lab1                            # [新增] 仓库根目录一键 100 分评分入口（转发至 python3 UTtests/grade_lab1.py）
├── os/
│   ├── Makefile                          # [修改] 将 LOG/SCHED_ALGO/COW_MODE/MLFQ_BOOST_US/TIMER_HZ export 给 cargo
│   ├── build.rs                          # [修改] 补充 cargo:rerun-if-env-changed 监听全部评测编译环境变量
│   └── src/
│       ├── config.rs / timer.rs          # [小改] 支持 TIMER_HZ 编译期配置（必须整除 CLOCK_FREQ=10_000_000）
│       ├── eval/                         # [新增] 统一旁路评测框架（lab1 与 lab1_answer 分支必须逐字节一致）
│       │   ├── mod.rs                    #        syscall 410~412 分发、copy_out() 经 MemorySet::copy_to_user 写回
│       │   ├── sched_stat.rs             #        TaskSchedStat / GlobalSchedMetrics / SelfSched / BENCH_FETCH
│       │   ├── mem_stat.rs               #        MemCowStat / frame_alloc & dealloc 埋点 / observe_cow_fault()
│       │   ├── feed.rs                   #        FEED 内核定时短任务投喂队列与 PARK 静默等待队列
│       │   └── trace.rs                  #        4096 条环形 SchedTraceEntry 缓冲区与 TRACE_CTL/TRACE_READ
│       ├── mm/
│       │   ├── frame_allocator.rs        # [小改] available_frames() 开放给 eval；alloc/dealloc 接入 eval 计数钩子
│       │   ├── memory_set.rs             # [学生第1关] fork_cow / ensure_user_writable / resolve_cow_fault / copy_to_user
│       │   └── page_table.rs             # [学生第1关] PTEFlags u16 + COW/SHARED + replace_leaf
│       ├── task/
│       │   ├── mlfq.rs                   # [学生第2~4关] 三级队列、has_higher_ready、boost（支持 MLFQ_BOOST_US）
│       │   ├── manager.rs                # [学生第2~4关] MlfqScheduler 接入；支持 SCHED_ALGO(rr/stride/mlfq)
│       │   ├── processor.rs              # [修复+埋点] charge_current() 防御性移除 .unwrap()；切入/切出接入 eval
│       │   ├── task.rs                   # [小改] 挂载 eval 统计元数据
│       │   └── mod.rs                    # [修复+埋点] exit_current_and_run_next() 退出前补调 charge_current()；
│       │                                 #        run_tasks() idle 分支与时钟中断接入 PARK/FEED 到期检查
│       ├── trap/mod.rs                   # [小改] StorePageFault 包裹 eval::observe_cow_fault；时钟中断统计 ticks
│       └── syscall/
│           ├── mod.rs                    # [小改] 注册 SYSCALL_WAITPID_STAT(410)、SYSCALL_SCHED_METRICS(411)、SYSCALL_MEM_STAT(412)
│           └── process.rs / fs.rs        # [学生第1关] sys_read/sys_get_time/sys_waitpid 走 MemorySet::copy_to_user
├── user/                                 # 上游 git submodule（严禁修改，保持工作区干净）
├── UTtests/
│   ├── build_user.py                     # [已有] 编译期注入 UTtests/user/*.rs 到 user/src/bin/ 并清理
│   ├── qemu.py                           # [增强] 支持 AHA_QEMU_TIMEOUT、单用例超时、LOG 传入、[INPUT] 自动应答、panic 检测
│   ├── gradelib.py                       # [新增] 通用评分库（@test 装饰器、子项正则解析、JSON 报告、彩色汇总）
│   ├── grade_lab1.py                     # [新增] 100 分制自动评分脚本
│   ├── bench_lab1.py                     # [新增] 自动化性能采集脚本（多组编译矩阵 + 5 次重复 + CSV + matplotlib 出图）
│   ├── check_no_leak.py                  # [新增] 零答案泄漏门禁脚本（校验 lab1 学生分支不含参考答案）
│   ├── test_baseline.py                  # [扩展] 兼容旧 probe 并加入 ch5b_utbase_perf
│   ├── test_cow.py                       # [扩展] 兼容 ch5b_cow_probe 与回归，加入 ch5b_cow_suite
│   ├── test_lab1.py                      # [扩展] 兼容 --stage 1/2/3 与 ch5b_mlfq_probe，新增 --level 2/3/4、--legacy-only 与 stage1~3 套件
│   └── user/
│       ├── ch5b_cow_probe.rs             # [已有保留]
│       ├── ch5b_exec_heap_probe.rs       # [已有保留]
│       ├── ch5b_gettime_crosspage.rs     # [已有保留]
│       ├── ch5b_mlfq_probe.rs            # [已有保留]
│       ├── ch5b_mmap_regression.rs       # [已有保留]
│       ├── ch5b_spawn_ptr_probe.rs       # [已有保留]
│       ├── ch5b_utbase_perf.rs           # [新建] 基线五大改动功能 + 微基准（10 分）
│       ├── ch5b_cow_suite.rs             # [新建] 第 1 关 COW 专项套件（25 分）
│       ├── ch5b_mlfq_stage1.rs           # [新建] 第 2 关 MLFQ 队列与 FIFO（10 分）
│       ├── ch5b_mlfq_stage2.rs           # [新建] 第 3 关累计用时与降级（20 分）
│       ├── ch5b_mlfq_stage3.rs           # [新建] 第 4 关抢占回队首与周期提升（20 分）
│       ├── ch5b_lab1_perf.rs             # [新建] 模块 A + 模块 B 综合性能与消融套件（附加题 +10 分）
│       ├── ch5b_dummy_exit.rs            # [新建辅助] 空程序直接 exit(0)（供 spawn/exec 创建延迟测试，因 spawn 无参数）
│       ├── ch5b_w_heapchk.rs             # [新建辅助] exec 后 sbrk(4096) 读写 + sbrk(-4096) 验证程序
│       ├── ch5b_w_burn5.rs               # [新建辅助] 精确消耗 5 ms CPU 时间后退出
│       ├── ch5b_w_burn6.rs               # [新建辅助] 精确消耗 6 ms CPU 时间后退出
│       ├── ch5b_w_burn35.rs              # [新建辅助] 精确消耗 35 ms CPU 时间后退出
│       ├── ch5b_w_burn50.rs              # [新建辅助] 精确消耗 50 ms CPU 时间后退出
│       └── ch5b_w_burn300.rs             # [新建辅助] 精确消耗 300 ms CPU 时间后退出
└── reports/
    ├── lab1.md / lab1.pdf                # 实验报告（5 分）
    ├── grade.json                        # grade_lab1.py 自动导出的结构化评分明细
    └── bench/                            # bench_lab1.py 自动导出的 CSV 与 matplotlib 图表
```

### 1.4 快速测试指令与构建开关

| 用途 | 命令（仓库根目录执行） | 说明 |
| --- | --- | --- |
| 手动进入 QEMU 跑单个测例 | `make run BASE=2 UT_TESTS=1` | 在 `>> ` 提示符后输入 `ch5b_cow_suite`、`ch5b_mlfq_stage2` 等 |
| 验收第 1 关（COW） | `make test-cow` 或 `python3 UTtests/test_cow.py` | 默认 `BASE=2 UT_TESTS=1`，`LOG` 关闭 |
| 验收第 2～4 关（MLFQ） | `make test-lab1 STAGE=1\|2\|3` 或 `LEVEL=2\|3\|4` | 等价调用 `python3 UTtests/test_lab1.py --stage ...` |
| 仅跑旧版探针（向下兼容） | `python3 UTtests/test_lab1.py --stage 3 --legacy-only` | 仅运行 `ch5b_mlfq_probe` |
| 一键 100 分自动评分 | `./grade-lab1` 或 `make grade-lab1` | 覆盖全部 100 分条目并生成 `reports/grade.json` |
| 全套性能对比与消融出图 | `make bench-lab1` 或 `python3 UTtests/bench_lab1.py --all --plot` | 强制关闭 `LOG`，多编译配置各独立运行 5 次取中位数 |
| 零答案泄漏门禁检查 | `python3 UTtests/check_no_leak.py` | 发题前 CI 校验 `lab1` 分支无参考实现泄漏 |

---

## 二、测试指标体系定义（Metrics Specification）

对照 `实验测试设计.md` 与 `性能指标参考.md`，结合 Lab 1（COW + MLFQ）完整特性，性能评测严格覆盖 **模块 A（内存与进程创建性能）** 与 **模块 B（MLFQ 调度性能与参数消融）**。

### 2.1 模块 A：内存与进程创建性能指标

由 `ch5b_lab1_perf.rs`（`A1`、`A2`、`A3`）与 `ch5b_utbase_perf.rs` 配合 `SYSCALL_MEM_STAT(412)` 及 RISC-V `rdcycle` / 10MHz `get_time_us` 采集：

| 指标分组 | 子指标名称 | 采集方式与计算公式 | 对照组与负载参数 |
| --- | --- | --- | --- |
| **A1：进程创建三方横向对比** | `avg_us`、`p99_us`、`alloc_frames`、`peak_new_frames` | 父进程映射并写脏 `N` 页后，单次测量“创建子进程（含子进程执行 `ch5b_dummy_exit`）到父进程 `waitpid` 回收”全路径；`alloc_frames = total_alloc_after - total_alloc_before`；`peak_new_frames = avail_before - min_available_frames` | 对照路径：**`eager_fork_exec`**（`lab1` 基线 / `COW_MODE=eager`）vs **`cow_fork_exec`**（`lab1_answer` / `COW_MODE=cow`）vs **`spawn`**；脏页规模 $N \in \{16, 64, 256, 1024\}$ 页，每组重复 30 次 |
| **A2：COW 写缺页恢复延迟** | `copy_raw_cycles`、`copy_net_cycles`、`copy_p99_cycles`、`reuse_raw_cycles`、`reuse_net_cycles`、`reuse_p99_cycles`、`kernel_avg_cycles`、`kernel_max_cycles` | 围绕对 COW 页的首次字节写指令，用户态用 `rdcycle` 测端到端恢复周期（`raw`），减去已可写页单次 `store` 空载周期得 `net`；同时读取 412 内核侧 `cow_fault_total_cycles / cow_fault_cnt` 交叉校验 | 区分两条路径（256 页）：**Copy 路径**（父子均未写，子写触发分配新帧+整页拷贝）vs **Reuse 路径**（子已退出回收，`refcount == 1`，父写原地恢复 `W` 位、0 帧分配） |
| **A3：基线内存与系统调用微基准** | `mmap_us`、`sbrk_us`、`getpid_ns`、`getpid_cycles`、`yield_us` | 映射+写脏+解除 16 页内存（`mmap+munmap` vs `sbrk(+64K)/sbrk(-64K)`，循环 100 次均值）；`sys_getpid()` 10,000 次均值；双进程交替 `yield_()` 2,000 次单次切换均值 | 衡量基线内存映射接口与陷入/上下文切换开销 |

### 2.2 模块 B：MLFQ 调度性能与参数消融指标

由 `ch5b_lab1_perf.rs`（`B1`～`B4`）与 `bench_lab1.py` 配合 `SYSCALL_WAITPID_STAT(410)` 及 `SYSCALL_SCHED_METRICS(411)` 采集：

| 指标分组 | 子指标名称 | 采集方式与计算公式 | 对照组与负载参数 |
| --- | --- | --- | --- |
| **B1：长中短混合负载对比** | `short_resp_us`、`short_tat_us`、`med_tat_us`、`long_tat_us`、`throughput_tps`、`ctx_switch_cnt` | 响应时间 $= \text{first\_run\_us} - \text{created\_us}$；周转时间 $= \text{finished\_us} - \text{created\_us}$；吞吐量 $= \text{completed\_tasks} / [(\max(\text{finished\_us}) - \min(\text{created\_us})) / 10^6]$ | 三算法对比：**`RR (10ms)`**（`SCHED_ALGO=rr`）vs **`Stride (等权重 16)`**（`SCHED_ALGO=stride`）vs **`MLFQ (10/20/40ms, Boost=200ms)`**（`SCHED_ALGO=mlfq`）；负载：3 长（300ms）+ 3 中（50ms）+ 4 短（5ms） |
| **B2：高优冲击与 Boost 消融** | `long_max_wait_us`、`long_starved`、`short_resp_us`、`long_boost_cnt` | 长任务沉入 Q2 后持续投喂短任务；`max_wait_us = max(dispatch_us - ready_since_us)`；若投喂窗口结束时长任务仍未完成且未推进则判定趋势 | `MLFQ_BOOST_US` 编译开关消融：**`0`（关闭）** / **`100_000`（100ms）** / **`200_000`（200ms 默认）** / **`500_000`（500ms）**；负载：1 长（250ms）+ 连续 160 个 6ms Q0 短任务（每 5ms 投喂，持续 800ms） |
| **B3：大规模就绪队列选队复杂度** | `avg_cycles`、`total_cycles`、`scale_ratio_200_1` | 调用 411 `cmd=2 (BENCH_FETCH)`，内核在独立调度器实例填充 $N$ 个任务后连续执行 10,000 次 `enqueue + fetch`，用 RISC-V `cycle` 寄存器统计单次均值 | **`Stride O(n)`** vs **`MLFQ O(1)`**；就绪队列规模 $N \in \{1, 10, 50, 100, 200\}$ |
| **B4：时钟检查周期工程权衡** | `avg_overrun_us`、`max_overrun_us`、`irq_overhead_pct` | `overrun_us = elapsed_us.saturating_sub(remaining_us)`（在 `charge_current` 扣减前计算）；`irq_overhead_pct = timer_irq_ticks / window_ticks * 100` | `TIMER_HZ` 编译开关消融：**`1000`（1ms）** / **`500`（2ms）** / **`200`（5ms）** / **`100`（10ms 默认）**；负载：4 个 200ms 纯计算进程 |

### 2.3 统计口径与重复测量约束

1. **纯净环境**：性能评测（模块 A/B）必须关闭 `LOG`（即不传递 `LOG=DEBUG`），固定 QEMU 参数为 `qemu-system-riscv64 -machine virt -nographic`（单核默认内存 128 MiB，对应 `MEMORY_END = 0x8800_0000`）。
2. **多轮统计**：`bench_lab1.py` 对每个（算法, 参数）配置**独立冷启动 QEMU 重复 5 次**（`R = 5`），取 **中位数（Median）** 作为主指标，同时计算 **四分位距（IQR = Q3 − Q1）** 与 **变异系数（CV = std / mean）**；若 `CV > 20%`，在报告与输出中标记 `unstable=1` 提示宿主机负载抖动。
3. **分位数定义**：对于单次实验内的 $n$ 个样本，升序排序为 $x_0 \le x_1 \le \dots \le x_{n-1}$，第 $q$ 分位数（如 $P_{50}$ 取 $q=0.50$，$P_{99}$ 取 $q=0.99$）按索引 $k = \max(0, \lceil q \cdot n \rceil - 1)$ 取 $x_k$。
4. **窗口清零**：每个子实验开始前必须先调用 `sys_sched_metrics(RESET)`（`cmd=1`）与 `sys_mem_stat(RESET)`（`cmd=1`），消除前序任务及 shell 初始化污染。

---

## 三、公共测试协议与分关卡功能测试用例详述（90 分核心部分）

### 3.0 公共测试协议与防干扰约束（所有自研套件必遵）

#### 3.0.1 串口机器解析协议（正则规范）

所有自研用户程序通过串口输出结构化事件行，供 `UTtests/gradelib.py`、`grade_lab1.py`、`bench_lab1.py`、`test_cow.py`、`test_lab1.py` 逐行正则解析：

| 协议类型 | 正则表达式（Python `re` 语法，按行匹配） | 语义与处理动作 |
| --- | --- | --- |
| **子项 / 套件通过** | `^\[PASS\] (?P<suite>[A-Z0-9_]+)(?:\.(?P<sub>[A-Z0-9_]+))?(?: (?P<kv>.*))?$` | 含 `.sub` 为子测例通过；无 `.sub` 为整套测试通过（所有子项通过后才能输出）。 |
| **子项 / 套件失败** | `^\[FAIL\] (?P<suite>[A-Z0-9_]+)(?:\.(?P<sub>[A-Z0-9_]+))? reason=(?P<reason>\S+)(?: (?P<kv>.*))?$` | 记录失败原因 `reason`；套件失败后立即打印整套 `[FAIL] <SUITE> reason=...` 并调用 `exit(1)`。 |
| **性能指标** | `^\[METRIC\] case=(?P<case>[a-z0-9_.]+)(?P<kv>(?: [a-z0-9_]+=[^\s]+)+)$` | 解析为结构化键值对存入 CSV / `grade.json`。 |
| **跳过标记** | `^\[SKIP\] (?P<suite>[A-Z0-9_]+)(?:\.(?P<sub>[A-Z0-9_]+))? reason=(?P<reason>\S+)(?: (?P<kv>.*))?$` | 仅用于如非对称实验组显式跳过的场景（如在 `COW_MODE=eager` 跑基准时跳过 COW 专项）。 |
| **调度相位重试** | `^\[RETRY\] (?P<suite>[A-Z0-9_]+)\.(?P<sub>[A-Z0-9_]+)? reason=(?P<reason>\S+)(?: (?P<kv>.*))?$` | 仅当 MLFQ 测例窗口被开机相位决定的 200ms 周期提升命中时触发；评分脚本冷重启 QEMU 最多重试 3 次。 |
| **交互输入请求** | `^\[INPUT\] (?P<tag>[A-Z0-9_]+) key=(?P<key>\S)$` | `UTtests/qemu.py` 捕获后立即向 QEMU `stdin` **仅发送单字节 `<key>`（严禁附带 `\r` 或 `\n`）**，防止残留字符污染后续 `user_shell` 提示符同步。 |
| **轨迹事件** | `^\[TRACE\] (?P<kv>.*)$` | 用于用户态输出采样片段或轮次序列（如 `S1A`）。 |

- **全局命名枚举**：
  - 套件名（`<SUITE>`）：`USERTEST`（由上游 `Basic usertests passed!` 映射）、`UTBASE_PERF`、`COW_SUITE`、`MLFQ_STAGE1`、`MLFQ_STAGE2`、`MLFQ_STAGE3`、`LAB1_PERF`。
  - 子项名（`<SUB>`）：`U1`～`U5`、`C1A`/`C1B`/`C2A`/`C2B`/`C3A`/`C3B`/`C4A`/`C4B`、`S1A`/`S1B`/`S1C`、`2A`/`2B`、`3A`/`3B`、`P0`～`P4`。
- **Kernel Panic 连坐判负规则**：只要单次 QEMU 启动的串口输出中任意位置出现 `panicked at`（大小写不敏感），本次启动内**所有后续子项及该套件一律强制判 FAIL**，即使此前曾输出部分 `[PASS]`。

#### 3.0.2 系统调用内联汇编与高精度计时约定

1. **410～412 裸 `ecall` 调用**：因为上游 `user/` submodule 不可修改，`user_lib` 中不存在 `410`、`411`、`412` 的封装函数。所有自研 `UTtests/user/ch5b_*.rs` 必须参照现有 `ch5b_cow_probe.rs` 中的写法，通过 `UTtests/user/eval_abi.rs`（或内联模块）封装内联 RISC-V `ecall` 调用 `SYSCALL_WAITPID_STAT = 410`、`SYSCALL_SCHED_METRICS = 411`、`SYSCALL_MEM_STAT = 412`。
2. **微秒级时钟与 CPU 周期**：
   - `user_lib::get_time()` 返回毫秒（`isize`），精度不足；微秒级测量必须通过内联 `ecall` 直接调用 `SYSCALL_GET_TIME = 169` 并读取 `TimeVal { sec: usize, usec: usize }`（总微秒 $= \text{sec} \times 10^6 + \text{usec}$）。
   - 确定性指令与周期测量：在 QEMU TCG（跨架构动态翻译）环境下，**优先采用 `rdinstret`（已执行指令数）作为完全确定性的机制/复杂度主判据**，`rdcycle` 与墙钟微秒仅作为同机绑核下的相对参考指标（**禁止使用 `-icount shift=0`**，以免扭曲 `10MHz` `mtime` 与时钟中断测试）。内核初始化需检查并开启 `scounteren` 允许 U 态读取 `CY`/`TM`/`IR`；若 RustSBI 的 M 态 `mcounteren` 拦截 U 态 CSR 读取，则 `A2` 等微基准自动回退至 S 态 `eval` 内采集 `rdinstret`/`rdcycle`。

#### 3.0.3 MLFQ 静默预热与防抖动协议（关键工程约定）

在真实内核运行环境中有两个常见干扰源会导致 MLFQ 测例失真，所有 MLFQ 与性能测例必须遵守以下协议：

1. **避免 `user_shell` 与父进程抢占测试负载**：
   - `user_shell` 通过 `waitpid` 自旋（内部不断调用 `yield_()`）等待子进程结束，若其仍留在 Q0 或频繁让出并恢复，将在时钟检查点不断被选入，或在 Q0 抢占处于 Q1/Q2 的测试子进程。
   - **静默预热与隔离流程**：
     1. 套件进入测试前，父进程先执行 `PARK(60_000)`（调用 411 `cmd=5`）并配合短暂自旋，使前置就绪的 `user_shell` 耗尽配额下沉至 Q2（或同样进入休眠等待）；
     2. 父进程调用 `fork()` / `FEED` 创建实验工作负载；
     3. **实验窗口期间，父进程自身必须调用 `PARK(window_us)` 挂起**，绝不能在 `waitpid` 循环中轮询 `yield_()` 干扰就绪队列；
     4. 窗口期结束后父进程唤醒，调用 `SYSCALL_WAITPID_STAT(410)` 依次回收全部子进程并校验 `TaskSchedStat` 与 `TRACE_READ` 缓冲区。
2. **`PARK` 与 `FEED` 到期检查双点轮询**：rCore 内核态默认关闭中断，若所有任务均进入 `PARK` 而 `run_tasks()` 找不到就绪任务（idle 分支）又不检查到期队列，系统将永久死锁。因此内核 `eval::feed::poll_due(now_us)` 必须在**时钟中断处理入口（`reschedule_current(Timer)` 之前）**和**`run_tasks()` 空队列空闲分支**两处同时调用。
3. **非预期全局提升（Boost）相位处理**：仓库 `mlfq.rs` 中 `last_boost_us` 在系统启动时初始化，因此 200ms 周期提升时刻相对于某个具体测例的起始时刻呈随机相位。在 `2A`、`2B`、`3A` 等不希望窗口中途发生 boost 的测例中，若测试后读取 `TRACE_READ` 或 `TaskSchedStat` 发现窗口内触发了非预期 `boost`（层级回升或 `boost_cnt > 0`），程序应打印 `[RETRY] <SUITE>.<SUB> reason=unexpected_boost` 并退出以触发评分脚本重跑（单子项最多重试 3 次）。
4. **CPU 时间负载 `burn_cpu_us(x)`**：所有工作负载（含辅助程序 `ch5b_w_burn*`）严禁使用墙钟 `get_time_us()` 判断自己跑了多久（否则被抢占期间的等待时间也会计入工作量）。必须以 411 `cmd=8 (SELF)` 读出的 `total_run_us` 为准：记录起点 `base = self_stat().total_run_us`，在循环中每空转约 `1000` 次 `core::hint::spin_loop()` 查询一次 `SELF`，直到 `total_run_us - base >= target_us` 为止。

---

### 3.1 基线前向兼容回归：`ch5b_usertest`（10 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `USERTEST` / 上游内置 `ch5b_usertest`（`user/src/bin/ch5b_usertest.rs`）+ `ch5b_utbase_perf` 内附加 `sys_set_priority` 校验 |
| **对应关卡 / 映射** | 第五章前向兼容回归（`test_cow.py` 与 `grade_lab1.py` 必跑） |
| **分值** | **10 分**（整体通过计 10 分，否则 0 分） |
| **前置条件** | `BASE=2 UT_TESTS=1` 构建，关闭 `LOG`（或允许任意日志级别但不 panic）。 |
| **执行步骤** | 1. 在 QEMU shell 中运行 `ch5b_usertest`（上游原有第 5 章回归集，已排除基于 Stride 权重分配语义的 `ch5_stride`）；<br>2. 在 `ch5b_utbase_perf` 开头顺带调用 `sys_set_priority`（syscall 140）：依次传入 `-1`、`0`、`1`、`2`、`16`、`100`。 |
| **断言阈值与容差** | 1. `ch5b_usertest` 全部子测例无异常完成，串口打印 `Basic usertests passed!` 且无 `panicked at`；<br>2. `sys_set_priority(p)` 当 `p < 2` 时必须返回 `-1`；当 `p >= 2` 时必须返回 `p`（保持与 `lab1` / `lab1_answer` 一致的参数校验语义）。 |
| **防假实现击穿点** | 捕获引入 COW 或 MLFQ 后破坏原有 `fork`/`exec`/`waitpid`/`sbrk`/`exit`/异常终止（如 `ch4_mmap1`、空指针访问退出码 `-2`）及删除 `SYSCALL_SET_PRIORITY` 导致 `panic` 的退化实现。 |
| **串口解析协议** | 匹配到 `Basic usertests passed!` 且未见 `panicked at` 时，由 `grade_lab1.py` 折算为 `[PASS] USERTEST`。 |

---

### 3.2 基线五大改动功能与微基准套件：`ch5b_utbase_perf.rs`（10 分）

针对 `内核改动.md` 中的五项基线改动，收敛为 `U1`～`U5` 共 5 个子项（每项 2 分，共 10 分）。

#### 子测例 U1：`exec()` 后用户堆边界重置校验（2 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `UTBASE_PERF.U1` / `UTtests/user/ch5b_utbase_perf.rs` + 辅助程序 `ch5b_w_heapchk.rs` |
| **对应关卡 / 映射** | 基线改动 #1（`test_baseline.py`、`test_cow.py`、`grade_lab1.py`） |
| **分值** | **2 分** |
| **前置条件** | `BASE=2 UT_TESTS=1` 构建；`ch5b_w_heapchk` 已被打包进内核 ELF 表。 |
| **执行步骤** | 1. 父进程调用 `sbrk(+8192)` 扩展堆并逐页写入 `0x33` 确认可写；<br>2. 调用 `fork()` 创建子进程；<br>3. 子进程立即调用 `exec("ch5b_w_heapchk\0")`；<br>4. `ch5b_w_heapchk` 内执行 `p = sbrk(4096)`，检查 `p > 0`（非 `-1`），向 `[p, p+4096)` 全部写入校验字节 `0x7A` 并读回比对，随后调用 `sbrk(-4096)` 回收，正常 `exit(0)`；<br>5. 父进程 `waitpid` 回收子进程后，读取自身原堆内 `0x33` 确认未受影响，并 `sbrk(-8192)` 复原。 |
| **断言阈值与容差** | 子进程 `waitpid` 返回子 PID 且 `exit_code == 0`；父进程原堆数据保持 `0x33`。 |
| **防假实现击穿点** | 直接击穿“上游 `exec()` 替换 `memory_set` 后未将 `heap_bottom` 和 `program_brk` 重置为新 `user_sp`，导致新程序 `sbrk` 落在错误地址或页表未映射而触发缺页 `-2` 死亡”的 Bug。 |
| **串口解析协议** | `[PASS] UTBASE_PERF.U1` 或 `[FAIL] UTBASE_PERF.U1 reason=exec_heap_reset_failed` |

#### 子测例 U2：`mmap/munmap` 正确性与内存映射微基准（2 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `UTBASE_PERF.U2` / `UTtests/user/ch5b_utbase_perf.rs` |
| **对应关卡 / 映射** | 基线改动 #4（匿名 `mmap` / `munmap`） |
| **分值** | **2 分** |
| **前置条件** | 地址 `0x4200_0000` 空闲；`PAGE_SIZE = 4096`。 |
| **执行步骤** | 1. **非法参数校验**：`mmap(0x4200_0001, 4096, 3)`（非页对齐）、`mmap(0x4200_0000, 4096, 0)`（全零权限）、`mmap(0x4200_0000, 4096, 8)`（含非法权限位 `~7`）、`munmap(0x4200_0000, 4096)`（未映射）均应返回 `-1`；<br>2. **重叠与部分解除校验**：`mmap(0x4200_0000, 2*4096, 3)` 返回 `0`，再次对其重叠部分 `mmap(0x4200_1000, 4096, 3)` 应返回 `-1`；写第 1、2 页为 `0x5A`、`0x6B` 后调用 `munmap(0x4200_0000, 4096)` 仅解除第 1 页；<br>3. `fork()` 子进程访问已解除的第 1 页，验证子进程触发异常终止；父进程读写未解除的第 2 页仍等于 `0x6B`，再 `munmap(0x4200_1000, 4096)`；<br>4. **微基准对比**：循环 100 次“映射 4 页（`16 KiB`）→ 每页首字节写 1 → 解除映射”，分别测量 `mmap+munmap` 总耗时与 `sbrk(+16384)/sbrk(-16384)` 总耗时（微秒）。 |
| **断言阈值与容差** | 所有非法调用返回 `-1`；访问已解除映射的子进程 `exit_code == -2`；微基准 `mmap_us > 0 && sbrk_us > 0`（不预设固定大小写死胜负，如实上报）。 |
| **防假实现击穿点** | 击穿 `mmap` 未检查对齐/权限/重叠、`munmap` 未真正取消页表映射或误删相邻映射页的错误实现。 |
| **串口解析协议** | `[METRIC] case=base.mem mmap_us=<u64> sbrk_us=<u64> iters=100 pages=4`<br>`[PASS] UTBASE_PERF.U2` |

#### 子测例 U3：`10MHz` 时钟校准与跨页 `sys_get_time` 写回（2 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `UTBASE_PERF.U3` / `UTtests/user/ch5b_utbase_perf.rs` |
| **对应关卡 / 映射** | 基线改动 #5（10MHz `CLOCK_FREQ` + 跨页 `copy_to_user`） |
| **分值** | **2 分** |
| **前置条件** | 映射两页 `0x4300_0000`（`len = 8192`, `prot = 3`），构造跨页地址 `tv_ptr = 0x4300_0000 + 4096 - 8`（前 8 字节 `sec` 在第 1 页尾，后 8 字节 `usec` 在第 2 页首）。 |
| **执行步骤** | 1. 向 `[tv_ptr, tv_ptr+16)` 预填充哨兵字节 `0xFF`；<br>2. 连续 3 次调用裸 syscall 169 写入 `tv_ptr`，记录 `t0, t1, t2`（微秒）；<br>3. 读取用户态 `rdtime` 值 `c0` 与 `get_time_us()` 值 `u0`，自旋忙等约 `50 ms` 后再读 `c1` 与 `u1`；<br>4. 计算硬件换算微秒 `hw_us = (c1 - c0) / 10`（10 MHz 下 10 ticks = 1 us）与软件微秒 `sw_us = u1 - u0`。 |
| **断言阈值与容差** | 1. 写入后 `tv_ptr+15` 不再为 `0xFF`（跨两页均真实写回），且 `t0 <= t1 <= t2`；<br>2. 相对偏差 `|sw_us - hw_us| * 100 <= hw_us`（偏差 `<= 1%`），且 `sw_us ∈ [45_000, 65_000]`；<br>3. 清理 `munmap`。 |
| **防假实现击穿点** | 直接击穿“未修正 `CLOCK_FREQ=12_500_000`（实测偏差达 25%）”及“内核 `sys_get_time` 直接按起始物理页 `+offset` 写回导致跨页 `usec` 写入相邻物理页错误内存”的经典缺陷。 |
| **串口解析协议** | `[METRIC] case=base.clock sw_us=<u64> hw_us=<u64> err_ppm=<u64>`<br>`[PASS] UTBASE_PERF.U3` |

#### 子测例 U4：`sys_getpid()` 与 `yield_()` 基础延迟微基准（2 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `UTBASE_PERF.U4` / `UTtests/user/ch5b_utbase_perf.rs` |
| **对应关卡 / 映射** | 基线微基准 |
| **分值** | **2 分** |
| **前置条件** | 预热跳过或无额外干扰进程。 |
| **执行步骤** | 1. 连续调用 `sys_getpid()` `10_000` 次，用 `rdcycle` 与 `get_time_us()` 同时计时，求单次平均耗时 `getpid_ns` 与 `getpid_cycles`；<br>2. `fork()` 一个子进程，父子均各自循环调用 `yield_()` `1_000` 次（共约 `2_000` 次上下文/调度切换，记录开始到父回收结束的总微秒 `dt_us`），求单次切换均值 `yield_us = dt_us / 2000`。 |
| **断言阈值与容差** | 健全性阈值：`0 < getpid_ns < 50_000`（50 us）且 `0 < yield_us < 1_000`（1 ms），且子进程正常退出（`exit_code == 0`）。 |
| **防假实现击穿点** | 捕捉系统调用路径异常阻塞或 `yield_()` 退化为无效空转/死锁的异常实现。 |
| **串口解析协议** | `[METRIC] case=base.syscall getpid_ns=<u64> getpid_cycles=<u64> yield_us=<u64>`<br>`[PASS] UTBASE_PERF.U4` |

#### 子测例 U5：`spawn()` 与 `exec()` 非法路径指针安全与正确性（2 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `UTBASE_PERF.U5` / `UTtests/user/ch5b_utbase_perf.rs` |
| **对应关卡 / 映射** | 基线改动 #3（`spawn()` + `read_user_cstr()` 安全指针检查） |
| **分值** | **2 分** |
| **前置条件** | 映射 1 页 `0x4400_0000`（`len = 4096, prot = 3`），其后一页 `0x4400_1000` 未映射。在 `0x4400_0000 + 4096 - 100` 处填充 `100` 字节非零 `'a'`（跨越至未映射页，无 `\0` 终止符）；另准备栈上 `300` 字节无 `\0` 缓冲区。 |
| **执行步骤** | 1. 分别对 `spawn(ptr)` 与 `exec(ptr)` 测试以下 5 类非法参数：<br>   - 空指针 `0`；<br>   - 内核高地址指针 `0xffff_ffc0_0000_0000`；<br>   - 跨入未映射页且无 `\0` 的指针 `0x4400_0f9c`；<br>   - 同页但超过 256 字节无 `\0` 终止符的缓冲区；<br>   - 合法指针但不存在的程序名 `"ch5b_not_exist\0"`；<br>2. 使用合法名称 `spawn("ch5b_dummy_exit\0")` 验证正常创建并 `waitpid` 回收。 |
| **断言阈值与容差** | 上述 5 类非法参数共 10 次调用必须全部安全返回 `-1`（**不得引发内核 panic 或当前进程被杀**）；合法 `spawn` 返回有效 `pid > 0` 且子进程 `exit_code == 0`。 |
| **防假实现击穿点** | 击穿直接在内核 `translated_str` 对裸指针解引用或未限制最大长度导致越界页错误 panic 的隐患。 |
| **串口解析协议** | `[PASS] UTBASE_PERF.U5`（5 项全过后再打印 `[PASS] UTBASE_PERF`） |

---

### 3.3 第 1 关专项：`ch5b_cow_suite.rs`（25 分，对应 `UTtests/test_cow.py`）

> **执行顺序强制规定**：`ch5b_cow_suite.rs` 内**必须按 `C2A → C2B → C3A → C3B → C4A → C4B → C1A → C1B` 的顺序执行**。原因：`C1B` 会在 `cow_mode=eager`（假 COW / 学生基线）上故意耗尽物理页帧并可能触发帧分配失败或内存枯竭，必须置于最后，以免前序功能测例被连坐中断；但在下表规格中仍按 `C1`～`C4` 逻辑编号归类阐述。

#### 子测例 C1A：物理帧共享证明（大块匿名页 `fork` 低开销，4 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `COW_SUITE.C1A` / `UTtests/user/ch5b_cow_suite.rs` |
| **对应关卡 / 映射** | 指导书 **第 1 关（写时复制）** ↔ `UTtests/test_cow.py` |
| **分值** | **4 分** |
| **前置条件** | 当前进程可用匿名基址 `0x4000_0000` 空闲；`N = 1024` 页（4 MiB）；系统可用帧 `> 2048`。 |
| **执行步骤** | 1. 父进程 `mmap(0x4000_0000, 1024 * 4096, 3)`；<br>2. 逐页向 `page_i + 0` 和 `page_i + 4088` 写入确定性图样 `pattern(i) = (i * 131 + 7) as u64`，确保 1024 个物理页帧全数真实分配并写脏；<br>3. 调用 `sys_mem_stat(RESET)`（412 `cmd=1`），记录 `avail_before` 与 `alloc_before`；<br>4. 调用 `fork()`；<br>5. **父进程**在 `fork()` 返回后**立即**（不写匿名区，仅读取栈变量）调用 `sys_mem_stat(READ)` 读取 `alloc_after_fork`；<br>6. **子进程**以只读方式遍历校验全部 `1024` 页的 `pattern(i)`，全数一致后 `exit(0)`；<br>7. 父进程 `waitpid` 回收子进程后再次调用 `sys_mem_stat(READ)`，随后 `munmap`。 |
| **断言阈值与容差** | 1. 增量物理帧 `delta_alloc = alloc_after_fork - alloc_before <= 64`（仅允许子进程页表页 + 1 页内核栈 + 1 页陷阱上下文 + 栈/数据局部 COW 分离，远小于 `N = 1024`）；<br>2. 子进程 `exit_code == 0`；<br>3. 全程 `cow_copy_cnt <= 8`（子进程只读校验本身不应触发写时拷贝，仅栈/标准库局部写最多少量拷贝）。 |
| **防假实现击穿点** | **直接击穿“假 COW / 立即复制”实现**：任何在 `fork()` 时立即为 1024 页分配并复制物理帧的实现，`delta_alloc` 必 `>= 1024`，直接判 FAIL。 |
| **串口解析协议** | `[PASS] COW_SUITE.C1A delta_alloc=<u64> cow_copy=<u64>` |

#### 子测例 C1B：大内存多子进程只读 `fork` 不耗尽物理内存（3 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `COW_SUITE.C1B` / `UTtests/user/ch5b_cow_suite.rs` |
| **对应关卡 / 映射** | 指导书 **第 1 关（写时复制）** ↔ `UTtests/test_cow.py` |
| **分值** | **3 分** |
| **前置条件** | 运行时先调用 `sys_mem_stat(READ)` 读取当前 `A = available_frames`（注意不可写死 128 MiB 帧数，按真实可用帧动态计算）。 |
| **执行步骤** | 1. 设每进程脏页数 `P = 2048`（8 MiB，需先确认 `A > P + 1024`，若小内存环境则自适应降为 `P = A / 4`）；<br>2. 父进程 `mmap` 并逐页写脏 `P` 页后重读 `A = available_frames`；<br>3. 计算并发存活子进程数 `K = (A / P) + 2`（上限不超过 `16`，保证 `K * P > A`）；<br>4. 调用 `sys_mem_stat(RESET)`，记录基准 `A_base = available_frames` 与全局截至时间 `deadline_us = get_time_us() + 500_000`；<br>5. 父进程连续 `fork()` `K` 个**同时存活**的子进程；每个子进程只读抽检首、中、尾共 64 页图样正确，然后循环 `yield_()` 等待直到 `get_time_us() >= deadline_us` 再 `exit(0)`（确保 `K` 个子进程重叠存活而不是逐个退出复用）；<br>6. 父进程待全部创建完成后 `waitpid` 回收全部 `K` 个子进程，读取 `sys_mem_stat(READ)` 并 `munmap`。 |
| **断言阈值与容差** | 1. `K` 次 `fork()` 全部成功返回（无 `-1` OOM 失败）；<br>2. `min_available_frames >= A_base.saturating_sub(K * 64)`（峰值额外消耗不超过每个子进程 64 帧页表/内核栈开销）；<br>3. 全部 `K` 个子进程均以 `exit_code == 0` 退出。 |
| **防假实现击穿点** | **物理极限击穿假 COW**：`K * P` 严格超出系统剩余全部物理内存 `A`，任何立即复制的实现都会在 `fork()` 中途耗尽物理页帧返回 `-1` 或内核 panic。 |
| **串口解析协议** | `[PASS] COW_SUITE.C1B k=<u64> p=<u64> min_avail=<u64>` |

#### 子测例 C2A：写时分离与父→子→孙三代隔离（4 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `COW_SUITE.C2A` / `UTtests/user/ch5b_cow_suite.rs` |
| **对应关卡 / 映射** | 指导书 **第 1 关（写时复制）** ↔ `UTtests/test_cow.py` |
| **分值** | **4 分** |
| **前置条件** | `mmap(0x4000_0000, 4096, 3)` 写入初始值 `17`；`sys_mem_stat(RESET)`。 |
| **执行步骤** | 1. 父进程 `fork()` 子进程；<br>2. 子进程先读 `0x4000_0000` 确认等于 `17`，随后写入 `42`，读取 `sys_mem_stat(READ)` 验证 `cow_fault_cnt >= 1` 且 `cow_copy_cnt >= 1`；<br>3. 子进程再次 `fork()` 孙进程；<br>4. 孙进程读到 `42` 后写入 `91` 并 `exit(23)`；<br>5. 子进程回收孙进程（验证退出码 `23`），读取自身地址仍为 `42` 后 `exit(19)`；<br>6. 父进程回收子进程（验证退出码 `19`），读取自身地址仍为 `17`；再向该页写入 `51` 并读回为 `51`，最后 `munmap`。 |
| **断言阈值与容差** | 父读 `17`→写 `51`，子读 `42`，孙写 `91`；子写入后 `cow_fault_cnt >= 1` 且 `cow_copy_cnt >= 1`；各级退出码与隔离值完全吻合。 |
| **防假实现击穿点** | 击穿“共享后未写保护导致子/孙写入互相污染”“多级 `fork`（COW 页再次 `fork`）时丢失 `COW` 标记或误恢复 `W` 位”的实现。 |
| **串口解析协议** | `[PASS] COW_SUITE.C2A` |

#### 子测例 C2B：跨页内核写回不污染共享页（`get_time` / `waitpid` / `waitpid_stat` / `read`，3 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `COW_SUITE.C2B` / `UTtests/user/ch5b_cow_suite.rs` |
| **对应关卡 / 映射** | 指导书 **第 1 关 1.4 节** ↔ `UTtests/test_cow.py` |
| **分值** | **3 分** |
| **前置条件** | 映射 **4 组互不重叠的独立匿名页区（共 7 页，`0x4000_0000..0x4000_7000`，`prot=3`）**：<br>1) `TV` 区（2 页，`0x4000_0000..0x4000_2000`）：跨页 `TimeVal` 指针 `0x4000_0000 + 4096 - 8`；<br>2) `EC` 区（2 页，`0x4000_2000..0x4000_4000`）：跨页 `i32` 退出码指针 `0x4000_2000 + 4096 - 2`；<br>3) `STAT` 区（2 页，`0x4000_4000..0x4000_6000`）：跨页 `TaskSchedStat` 指针 `0x4000_4000 + 4096 - 16`；<br>4) `RD` 区（1 页，`0x4000_6000..0x4000_7000`）：`sys_read` 1B 目标 `0x4000_6000 + 512`。<br>全部 7 页在 `fork()` 前均预填充 `0xA5`。 |
| **执行步骤** | 1. 调用 `sys_mem_stat(RESET)` 后 `fork()` 子进程；<br>2. 子进程调用裸 syscall 169 向 `TV` 写入当前时间，验证 `TV` 跨页前后两页均被改写（`!= 0xA5`）；<br>3. 子进程 `fork()` 孙进程（孙立即 `exit(0x1234)`），用 `sys_waitpid` 将 `exit_code` 写入跨页 `EC`（确认读出 `0x1234`），再另 `fork()` 一个孙进程（`exit(0x5678)`）并用 `SYSCALL_WAITPID_STAT(410)` 写跨页 `STAT`（确认 `stat.exit_code == 0x5678`）；<br>4. 子进程打印 `[INPUT] C2B key=Z`（由 `qemu.py` 自动向串口**仅发送单字节 `Z`，无 `\r`**），立即调用 `sys_read(0, RD, 1)` 读入 1 字节到 `RD` 并确认收到 `'Z'`（`sys_read` 仅支持 `len==1`）；随后 `exit(0)`；<br>5. 父进程回收子进程后，**校验父进程地址空间内 4 组独立页区（`TV`、`EC`、`STAT`、`RD` 共 7 页）所有字节仍严格等于 `0xA5`**，并读取 `sys_mem_stat(READ)` 检查 `kwrite_cow_cnt`；最后 `munmap`。 |
| **断言阈值与容差** | 父进程 4 组独立缓冲区（7 页）所有原字节全部等于 `0xA5`；子进程各系统调用返回值与写入结果全正确；`kwrite_cow_cnt >= 4`（4 个独立系统调用入口各自触发内核写回 COW，总计覆盖全部 7 个共享页的写回分离）。 |
| **防假实现击穿点** | 击穿“内核态直接翻译旧物理页号写入导致污染父进程共享页”以及“跨页缓冲区只检查/拷贝首页而遗漏第二页 COW 分离”的隐蔽 Bug。 |
| **串口解析协议** | `[INPUT] C2B key=Z`<br>`[PASS] COW_SUITE.C2B kwrite_cow=<u64>` |

#### 子测例 C3A：唯一持有者原地复用——子未写先退出后父写（3 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `COW_SUITE.C3A` / `UTtests/user/ch5b_cow_suite.rs` |
| **对应关卡 / 映射** | 指导书 **第 1 关 1.3 节**（`Arc::strong_count == 1` 原地复用） |
| **分值** | **3 分** |
| **前置条件** | 映射 1 页 `0x4000_0000`（`prot = 3`）并写入 `0x11`；调用 `fork()` 创建子进程。 |
| **执行步骤** | 1. 子进程**不写入该页**（仅只读确认 `== 0x11`），立即 `exit(0)`；<br>2. 父进程调用 `waitpid` 回收子进程（确保子进程 `MemorySet` 已被彻底 `drop`，该物理页帧引用计数降回 `1`）；<br>3. 父进程调用 `sys_mem_stat(RESET)`，记录 `copy_0 = cow_copy_cnt`、`reuse_0 = cow_reuse_cnt`、`alloc_0 = total_alloc_frames`；<br>4. 父进程执行单次字节写入 `*(0x4000_0000 as *mut u8) = 0x22`；<br>5. 立即调用 `sys_mem_stat(READ)` 并 `munmap`。 |
| **断言阈值与容差** | `cow_fault_cnt - fault_0 == 1`、`cow_reuse_cnt - reuse_0 == 1`、`cow_copy_cnt == copy_0`、`total_alloc_frames == alloc_0`（**零新帧分配**），读回值等于 `0x22`。 |
| **防假实现击穿点** | 同时击穿两种偷懒实现：1) “每次 COW 缺页无论引用计数如何都无脑分配新页并复制”；2) “在 `fork` 时没有对父页清 `W` 位（因此不触发 COW 缺页）”。 |
| **串口解析协议** | `[PASS] COW_SUITE.C3A reuse=1 copy=0 alloc_delta=0` |

#### 子测例 C3B：唯一持有者原地复用——子写复制后父写（3 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `COW_SUITE.C3B` / `UTtests/user/ch5b_cow_suite.rs` |
| **对应关卡 / 映射** | 指导书 **第 1 关 1.3 节** |
| **分值** | **3 分** |
| **前置条件** | 映射 1 页 `0x4000_0000`（`prot = 3`）并写入 `0x33`；调用 `sys_mem_stat(RESET)` 后 `fork()`。 |
| **执行步骤** | 1. 子进程写入 `*(0x4000_0000 as *mut u8) = 0x44`（此时物理帧被复制为新帧，原帧只剩父进程一个引用者）；<br>2. 子进程调用 `PARK(100_000)` 保持存活 100ms（保证子进程未退出时即完成测试）；<br>3. 父进程用 `PARK(30_000)` 等待子进程先完成写入，随后读取快照 `(fault_0, copy_0, reuse_0, alloc_0)`，向 `0x4000_0000` 写入 `0x55`；<br>4. 父进程再读 `sys_mem_stat(READ)`，然后等待子进程退出并 `munmap`。 |
| **断言阈值与容差** | 子进程写入阶段触发 `cow_copy_cnt == 1`；父进程写入阶段触发 `cow_fault_cnt` 加 1、`cow_reuse_cnt` 加 1、`cow_copy_cnt` 不再增加、`total_alloc_frames == alloc_0`；父读出 `0x55`。 |
| **防假实现击穿点** | 验证即使子进程仍存活，只要其自身写入脱离了原共享帧，父进程所持原帧引用计数已降为 1，写时也必须原地复用而非再次分配。 |
| **串口解析协议** | `[PASS] COW_SUITE.C3B` |

#### 子测例 C4A：只读映射页与代码段写保护（不得误走 COW，3 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `COW_SUITE.C4A` / `UTtests/user/ch5b_cow_suite.rs` |
| **对应关卡 / 映射** | 指导书 **第 1 关 1.2～1.3 节** |
| **分值** | **3 分** |
| **前置条件** | 无冲突映射。 |
| **执行步骤** | 1. 调用 `sys_mem_stat(RESET)`；<br>2. 场景 1（只读匿名页写入）：父进程 `mmap(0x4000_0000, 4096, 1)`（仅 `PROT_READ`），`fork()` 子进程，子进程尝试向 `0x4000_0000` 写入，父进程回收；<br>3. 场景 2（只读 `.text` 代码段写入）：`fork()` 子进程，子进程将 `main as usize` 强转为 `*mut u8` 尝试写入，父进程回收；<br>4. 场景 3（只读页经 `fork` 继承后写入）：在步骤 2 的父进程只读页基础上再次验证 `fork` 后读写权限未被 `fork_cow` 误加 `COW` 位；<br>5. 调用 `sys_mem_stat(READ)` 并 `munmap`。 |
| **断言阈值与容差** | 上述 3 个子进程均必须以 **`exit_code == -2`** 异常终止；`cow_fault_fail_cnt >= 2`，且测试期间不应对该只读页产生任何 `cow_copy_cnt` 或 `cow_reuse_cnt`。 |
| **防假实现击穿点** | **致命安全漏洞击穿**：拦截在 `fork_cow()` 中未区分原本只读页而一刀切全部打上 `COW` 标记、或在 `ensure_user_writable()` 中未检查 `COW` 位导致只读页/代码段竟能被非法写入的严重缺陷。 |
| **串口解析协议** | `[PASS] COW_SUITE.C4A fail_cnt=<u64>` |

#### 子测例 C4B：局部与全量 `munmap` 后引用释放与物理帧归还（2 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `COW_SUITE.C4B` / `UTtests/user/ch5b_cow_suite.rs` |
| **对应关卡 / 映射** | 指导书 **第 1 关 1.1 节** |
| **分值** | **2 分** |
| **前置条件** | 测试前读取基线可用帧 `A0 = available_frames`。 |
| **执行步骤** | 1. 父进程 `mmap(0x4000_0000, 64 * 4096, 3)`，向全部 64 页写入唯一图样并检查可用帧已至少减少 64；<br>2. `fork()` 子进程；<br>3. 子进程记录 `avail_before_unmap = available_frames`，调用 `munmap(0x4000_0000, 32 * 4096)` 仅解除前 32 页，读取 `avail_after_unmap`；随后只读校验第 32～63 页图样无误并 `exit(0)`；<br>4. 父进程回收子进程后，读取全部 64 页图样确认前 32 页未被误拆、内容全对；<br>5. 父进程调用 `munmap(0x4000_0000, 64 * 4096)` 全部解除后读取 `A1 = available_frames`。 |
| **断言阈值与容差** | 1. 子进程解除前 32 页时共享帧不得被提前回收：`avail_after_unmap - avail_before_unmap <= 4`（仅允许释放子进程局部空叶表页，绝不允许等于 `+32`）；<br>2. 父进程全量 `munmap` 且子进程回收完毕后，`|A1 - A0| <= 3`（容差说明：Rust 运行时/多级页表回收时序可能保留不超过 3 页中间页表碎片，但绝不能泄漏 64 帧）；<br>3. 父进程 64 页数据与子进程后 32 页数据 100% 一致。 |
| **防假实现击穿点** | 击穿“未先 `unmap_one` 清除页表就移除 `Arc`”“`unmap` 时直接调用 `frame_dealloc` 释放尚被父进程持有的共享物理页（Use-After-Free）”“`Arc` 循环引用/泄漏导致物理帧永久丢失”。 |
| **串口解析协议** | `[PASS] COW_SUITE.C4B a0=<u64> a1=<u64>` |

---

### 3.4 第 2 关专项：`ch5b_mlfq_stage1.rs`（10 分，对应 `--stage 1` / `--level 2`）

- **对应内核实现**：`os/src/task/mlfq.rs`（`TIME_SLICE_US`、`QueuePosition`、`MlfqScheduler::new/enqueue/fetch`）、`os/src/task/task.rs`（`level` / `remaining_us` 初始化）、`os/src/task/manager.rs`（`add` / `fetch` / `requeue`）。
- **分值分解**：`S1A`（5 分） + `S1B`（3 分） + `S1C`（2 分） = **10 分**。

#### 子测例 S1A：三子进程同级 Q0 严格 FIFO 轮转（5 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `MLFQ_STAGE1.S1A` / `UTtests/user/ch5b_mlfq_stage1.rs` |
| **对应关卡 / 映射** | 指导书 **第 2 关（多级就绪队列）** ↔ `test_lab1.py --stage 1` / `--level 2` |
| **分值** | **5 分** |
| **前置条件** | 执行 `PARK(60_000)` 预热将 `user_shell` 沉降；`TRACE_CTL(2)` 清空缓冲区后 `TRACE_CTL(1)` 开启记录。 |
| **执行步骤** | 1. 父进程依次 `fork()` 三个子进程 `A`、`B`、`C`；<br>2. 父进程立即调用 `PARK(120_000)` 让出 CPU；<br>3. 每个子进程循环 `r = 0..4` 共 4 轮：每轮通过 `burn_cpu_us(500)` 消耗 `0.5 ms` CPU（远小于 10ms 时间片，不触发时钟降级），打印 `[TRACE] S1A id=<A|B|C> r=<r>` 后立即调用 `yield_()`；<br>4. 4 轮完成后退出；父进程唤醒后通过 410 回收 `A`、`B`、`C`。 |
| **断言阈值与容差** | 1. 串口提取到的 `12` 条 `[TRACE] S1A` 序列必须**严格等于** `A,B,C, A,B,C, A,B,C, A,B,C`（零容差，不允许插队、连续重复或漏轮）；<br>2. `A/B/C` 各自 `TaskSchedStat.yield_cnt >= 4`。 |
| **防假实现击穿点** | 击穿“队列入队方向写反（LIFO 栈式插队）”“`requeue` 到队首导致同一任务霸占 CPU”“忘记把让出任务重新放回就绪队列导致任务丢失”。注：原基线等权 Stride 在仅 `yield_()` 下可能凑巧呈现轮转，因此需结合 `S1B`、`S1C` 及后续第 3、4 关进行彻底区分。 |
| **串口解析协议** | `[PASS] MLFQ_STAGE1.S1A` |

#### 子测例 S1B：新进程入 Q0 队尾与防重复入队校验（3 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `MLFQ_STAGE1.S1B` / `UTtests/user/ch5b_mlfq_stage1.rs` |
| **对应关卡 / 映射** | 指导书 **第 2 关（多级就绪队列）** ↔ `test_lab1.py --stage 1` / `--level 2` |
| **分值** | **3 分** |
| **前置条件** | 预热沉降 `user_shell`；`TRACE_CTL(2)` 清空后 `TRACE_CTL(1)` 开启；`sys_sched_metrics(RESET)`。 |
| **执行步骤** | 1. 父进程连续 `fork()` 4 个工作进程 `B0, B1, B2, B3`（均调用 `burn_cpu_us(60_000)` 并每 `2 ms` 打印无、仅在首次就绪/运行期间正常触发调度）；<br>2. 约定 `B0` 在运行到第 `2 ms` CPU 时间（即刚经历约 2ms、处于 Q0 尚未降级）时，调用 `fork()` 创建新子进程 `W`（`burn_cpu_us(5_000)` 后退出），随后 `B0` 立即 `yield_()` 让出；<br>3. 父进程调用 `PARK(350_000)` 覆盖实验窗口，唤醒后调用 `TRACE_READ` 读出所有调度轨迹，并通过 410 回收 `B0..B3` 与 `W`。 |
| **断言阈值与容差** | 1. 在 `TRACE_READ` 记录中，新进程 `W` 创建时刻之后、首次获得调度（`start_us`）**必须晚于**当时已在 Q0 排队的 `B1, B2, B3` 各自下一轮调度（证明 `W` 进入的是 Q0 **队尾**而非队首）；<br>2. 检验所有任务的运行片段：同一 `pid` 不得在没有其他同级就绪任务穿插、或 `dispatch_cnt` 异常翻倍的情况下被连续重复调度入队（若窗口内恰好发生 1 次全局 boost，允许最多 1 次由提升导致的次序重置）。 |
| **防假实现击穿点** | 击穿“新进程误入队首插队”“`add_task()` 与 `requeue_task()` 重复入队导致同一个 `TaskControlBlock` 被调度两次甚至 panic”。 |
| **串口解析协议** | `[PASS] MLFQ_STAGE1.S1B` |

#### 子测例 S1C：兼容原有 `ch5b_mlfq_probe` 首次运行次序（2 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `MLFQ_STAGE1.S1C` / `UTtests/user/ch5b_mlfq_probe.rs`（保留原有程序） |
| **对应关卡 / 映射** | 指导书 **第 2 关** ↔ `test_lab1.py --stage 1` 原生验收 |
| **分值** | **2 分** |
| **前置条件** | 正常构建即可（不依赖 `LOG=DEBUG`）。 |
| **执行步骤** | 由 `test_lab1.py` / `grade_lab1.py` 运行原有 `ch5b_mlfq_probe`。 |
| **断言阈值与容差** | 匹配 `MLFQ_TEST CHILDREN first=(\d+) second=(\d+)` 与 `MLFQ_TEST RUN pid=(\d+)`，首次报告运行顺序严格为 `[first, second]`，且输出 `MLFQ_TEST PASS`（`test_lab1.py` 同时打印 `任务 1 同级轮转通过`）。 |
| **防假实现击穿点** | 保证 V2 评分体系 100% 向下兼容指导书现有脚本与原探针输出格式。 |
| **串口解析协议** | 匹配 `MLFQ_TEST PASS` 且序列表正确后计 `[PASS] MLFQ_STAGE1.S1C`；阶段套件全部通过后输出 `[PASS] MLFQ_STAGE1`。 |

---

### 3.5 第 3 关专项：`ch5b_mlfq_stage2.rs`（20 分，对应 `--stage 2` / `--level 3`）

- **对应内核实现**：`os/src/task/processor.rs`（`run_started_us`、`charge_current`、`restart_accounting`）、`os/src/task/mod.rs`（`RescheduleReason`、`reschedule_current`）、`os/src/trap/mod.rs`（时钟中断接入）。
- **分值分解**：`2A`（10 分） + `2B`（10 分） = **20 分**。
- **构建模式要求**：本关正式评分与 `test_lab1.py --stage 2` 必须开启 **`LOG=DEBUG`** 以同时核验指导书规定的 `[mlfq] demote` 日志格式。

#### 子测例 2A：连续 CPU 密集型任务逐级降级与 10/20/40ms 递增时间片（10 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `MLFQ_STAGE2.2A` / `UTtests/user/ch5b_mlfq_stage2.rs` |
| **对应关卡 / 映射** | 指导书 **第 3 关（累计用时与降级）** ↔ `test_lab1.py --stage 2` / `--level 3` |
| **分值** | **10 分** |
| **前置条件** | `LOG=DEBUG` 构建；预热 `PARK(60_000)` 将 `user_shell` 沉至 Q2；`TRACE_CTL(2)` 清空后 `TRACE_CTL(1)` 开启；`sys_sched_metrics(RESET)`。 |
| **执行步骤** | 1. 父进程并发 `fork()` 两个纯计算子进程 `A` 和 `B`，父进程随即 `PARK(320_000)`；<br>2. `A` 和 `B` 各自通过 `burn_cpu_us(120_000)` 持续消耗 `120 ms` CPU 时间；在自旋循环中不断调用裸 syscall 169 读取微秒时间 `cur`，若发现相邻两次采样跳变 `cur - prev > 4_000 us`（表明曾被时钟切换让对方运行后切回），记录刚结束的连续独占片段长度，并将全部分段打印为 `[TRACE] 2A pid=<pid> seg0=<us> seg1=<us> seg2=<us> ...`；<br>3. 父进程唤醒后读取 `TRACE_READ`，并通过 410 回收 `A`、`B` 获取 `TaskSchedStat`；若检测到窗口内出现 `boost_cnt > 0`（或 trace 层级回升），打印 `[RETRY] MLFQ_STAGE2.2A reason=unexpected_boost`。 |
| **断言阈值与容差** | 1. **用户态独占片段阶梯增长校验**（核对 `A` 和 `B` 各自前 3 个完整被切出片段）：<br>   - `seg[0] ∈ [7_000, 21_000] us`（**容差解释**：首段从某两个 10ms 时钟中断之间的任意相位启动，若首次检查发生在启动后 `~2ms` 时还剩 8ms 余额、下一次检查在 `~12ms` 时才会结算降级，故真实首段实际耗费可能接近 `[10, 20) ms`，因此上界放宽至 `21_000 us`）；<br>   - `seg[1] ∈ [16_000, 26_000] us`（对应 Q1 20ms 配额，跨过约两次 10ms 时钟检查）；<br>   - `seg[2] ∈ [34_000, 48_000] us`（对应 Q2 40ms 配额，跨过约四次 10ms 时钟检查）；<br>   - 若存在 `seg[3]`，同样需满足 `seg[3] ∈ [34_000, 48_000] us`（验证 Q2 满 40ms 后回 Q2 队尾、重置 40ms 不越界 panic）；<br>2. **410 统计校验**：`A` 与 `B` 均满足 `demote_cnt >= 2` 且 `final_level == 2`；<br>3. **`LOG=DEBUG` 日志校验**：评分脚本对 `A`、`B` 均能匹配 `[mlfq] demote pid=<pid> from=0 to=1` 与 `[mlfq] demote pid=<pid> from=1 to=2`，且**不存在 `from=2 to=3`（Q2 满额留本级不打印 demote）**。 |
| **防假实现击穿点** | **直接击穿两类典型错误**：1) 虽然能把 `level` 改为 1/2，但时钟中断处理写成“每 10ms 无条件切换进程”的假 MLFQ（其 `seg[1]`、`seg[2]` 全为 `~10_000 us`）；2) Q2 耗尽配额后下标越界 `ready_queue[3]` 导致内核 panic。 |
| **串口解析协议** | `[PASS] MLFQ_STAGE2.2A` |

#### 子测例 2B：频繁主动 `yield_()` 分段累计配额（防钻空子，10 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `MLFQ_STAGE2.2B` / `UTtests/user/ch5b_mlfq_stage2.rs` + `ch5b_w_burn6` |
| **对应关卡 / 映射** | 指导书 **第 3 关（累计用时与降级）** ↔ `test_lab1.py --stage 2` / `--level 3` |
| **分值** | **10 分** |
| **前置条件** | `LOG=DEBUG` 构建；预热 `PARK(60_000)`；`TRACE_CTL(2)` 清空后 `TRACE_CTL(1)` 开启；`sys_sched_metrics(RESET)`。 |
| **执行步骤** | 1. 父进程 `fork()` 投机进程 `G` 后自身进入 `PARK(160_000)`；<br>2. `G` 执行 `12` 轮循环：每轮调用 `burn_cpu_us(3_000)`（仅运行 `3 ms`，远小于 10ms 时间片）→ 立即调用 `yield_()`；总计消耗 `36 ms` CPU 时间（其中在第 6 轮结束即累计约 `18 ms` 时，`G` 调用 `FEED`（411 `cmd=3`）以 `start_delay_us=0, period_us=0, count=1` 请求在下一时钟检查点投入一个短任务 `S = ch5b_w_burn6`，但**仅在 Q0→Q1 已发生之后**或按 `FEED` 约定由 `G` 第 6 轮后注入）；<br>3. 若窗口内出现非预期 boost 触发 `[RETRY]`；否则父进程唤醒后读取 `TRACE_READ`，并通过 410 回收 `G` 与 `S`。 |
| **断言阈值与容差** | 1. **内核轨迹累计结算校验**：从 `TRACE_READ` 提取 `G` 首次降级（出现 `level == 1` 的时刻）前各段 `end_us - start_us` 累加值，必须落在 **`[10_000, 13_500] us`**（即前 3 轮合计 `~9 ms < 10 ms` 期间**不得提前降级**，累计刚越过 `10 ms` 后必降级）；首次从 `1 → 2` 时累计总运行时间必须落在 **`[30_000, 34_500] us`**；<br>2. **410 统计校验**：`G.yield_cnt >= 12`、`G.demote_cnt >= 2`、`G.final_level == 2`；<br>3. **短任务防压制校验**：`S` 的周转时间 `S.finished_us - S.created_us <= 20_000 us`（证明 `G` 无法再留在 Q0 阻挡 `S`）；<br>4. **`LOG=DEBUG` 校验**：存在 `[mlfq] demote pid=<G> from=0 to=1` 与 `from=1 to=2`。 |
| **防假实现击穿点** | **彻底击穿以下钻空子与错误实现**：1) 在 `Yield` 分支重置 `remaining_us` 导致 `G` 永远赖在 Q0 不降级；2) 忘记在 `charge_current()` 结算主动让出前的最后一段耗时；3) 错误地“按 `yield` 次数（如每让出 3 次）”而非真实微秒用时降级。 |
| **串口解析协议** | `[PASS] MLFQ_STAGE2.2B`<br>（`2A` 与 `2B` 全过后打印 `[PASS] MLFQ_STAGE2`） |

---

### 3.6 第 4 关专项：`ch5b_mlfq_stage3.rs`（20 分，对应 `--stage 3` / `--level 4`）

- **对应内核实现**：`os/src/task/task.rs`（`reset_mlfq_level`）、`os/src/task/mlfq.rs`（`last_boost_us`、`has_higher_ready`、`boost`）、`os/src/task/manager.rs`（`QueuePosition::Front/Back`、`boost_ready_tasks`、`has_higher_ready`）、`os/src/task/mod.rs`（`reschedule_current` 提升与抢占顺序）。
- **分值分解**：`3A`（10 分） + `3B`（10 分） = **20 分**。
- **构建模式要求**：本关正式评分与 `test_lab1.py --stage 3` 必须开启 **`LOG=DEBUG`** 以核验 `[mlfq] preempt` 与 `[mlfq] boost` 日志。

#### 子测例 3A：高优先级抢占、放回原级队首与保留余额（三任务击穿 `Front` vs `Back`，10 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `MLFQ_STAGE3.3A` / `UTtests/user/ch5b_mlfq_stage3.rs` + `ch5b_w_burn6` |
| **对应关卡 / 映射** | 指导书 **第 4 关（抢占与周期性提升）图 2 原理扩展** ↔ `test_lab1.py --stage 3` / `--level 4` |
| **分值** | **10 分** |
| **前置条件** | `LOG=DEBUG` 构建；预热 `PARK(60_000)`；`TRACE_CTL(2)` 清空后 `TRACE_CTL(1)` 开启；`sys_sched_metrics(RESET)`。 |
| **执行步骤** | 1. 父进程依次 `fork()` 两个长计算任务 `A`（`burn_cpu_us(45_000)`）和 `B`（`burn_cpu_us(35_000)`），随后自身 `PARK(220_000)`；<br>2. `A` 和 `B` 依次在 Q0 用满 10ms 降入 Q1 排队：此时 **`A` 在 Q1 运行，`B` 在 Q1 就绪队列排队等待**；<br>3. `A` 在自旋中通过 411 `SELF` 监测自身状态：当检测到 `level == 1` 且进入 Q1 后已累计运行 `>= 1_000 us` 且 `< 9_000 us`（即到达下一检查点时约消耗 10ms、剩余约 **10ms** 余额）时，调用 `FEED`（411 `cmd=3`）以 `app="ch5b_w_burn6"`、`start_delay_us=0, period_us=0, count=1` 请求内核在**下一个时钟检查点**向 Q0 注入短任务 `C`（约 `6 ms` CPU）；<br>4. 下一次时钟中断到来时，内核先将 `C` 放入 Q0 队尾，`reschedule_current(Timer)` 检测到 Q0 有就绪任务 `C`，将 `A` 放回 **Q1 队首（`QueuePosition::Front`，排在 `B` 之前）** 并保留剩余余额，切换到 `C`；`C` 在 Q0 跑完 6ms 直接退出；<br>5. 若窗口内发生非预期 boost，输出 `[RETRY] MLFQ_STAGE3.3A reason=unexpected_boost` 重试；否则父进程唤醒后读取 `TRACE_READ` 并通过 410 回收 `A`、`B`、`C`。 |
| **期望时间线对照（三任务）** | `0–10ms`: A(Q0)→降 Q1；`10–20ms`: B(Q0)→降 Q1 队尾(在 A 后)；`20–30ms`: A(Q1) 跑 10ms（剩 10ms），检查点 C 到 Q0 并抢占→**A 回 Q1 队首（仍领先 B）**；`30–36ms`: **C(Q0) 跑完 6ms 最先退出**；`36–46ms`: **A 先于 B 恢复(Q1)** 仅跑完剩余 ~10ms→降入 Q2；`46–66ms`: B(Q1) 跑满 20ms→降入 Q2；随后 A、B 在 Q2 依次完成退出。 |
| **断言阈值与容差** | 1. **抢占与 `Front` 入队校验**：在 `TRACE_READ` 中，`A` 在 `level=1` 存在 `out_kind == 2`（被抢占回队首）片段，紧随其后执行的必须是 `C`（`level == 0`），且 `C` 必须最先完成退出；<br>2. **击穿 `Back` 错放与余额重置校验**：`C` 退出后的下一段 `Q1` 执行片段**必须属于 `A`（严禁出现 `B` 先于 `A` 恢复）**；且 `A` 恢复后在 `Q1` 的这一段连续运行时间必须落在 **`[7_000, 13_000] us`** 随即降入 `Q2`（**直接击穿“抢占时重置余额为 20ms”**），紧接着在 Q1 轮到 `B` 运行；<br>3. **410 与 `LOG=DEBUG` 校验**：`A.preempt_cnt >= 1`；日志中存在 `[mlfq] preempt pid=<A> level=1 remaining_us=<rem>`，且 `rem ∈ [8_000, 12_000]`（同时兼容原脚本 `0 < rem <= 20_000`）。 |
| **防假实现击穿点** | 同时击穿以下四大典型错误：1) 抢占时放回 `QueuePosition::Back`（在三任务下 `C` 退出后 `B` 会抢在 `A` 前面运行，**100% 击穿**）；2) 抢占时错误调用 `reset_mlfq_level(1)` 导致 `A` 余额恢复满血 20ms；3) `has_higher_ready()` 未在当前仍在运行的低层任务上检查；4) 时钟检查点未先投喂再检查抢占导致滞后一拍。 |
| **串口解析协议** | `[PASS] MLFQ_STAGE3.3A` |

#### 子测例 3B：200ms 周期性全局提升与防饥饿（10 分）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `MLFQ_STAGE3.3B` / `UTtests/user/ch5b_mlfq_stage3.rs` + `ch5b_w_burn6` |
| **对应关卡 / 映射** | 指导书 **第 4 关（抢占与周期性提升）** ↔ `test_lab1.py --stage 3` / `--level 4` |
| **分值** | **10 分** |
| **前置条件** | `LOG=DEBUG` 构建；预热 `PARK(60_000)`；`TRACE_CTL(2)` 清空后 `TRACE_CTL(1)` 开启；`sys_sched_metrics(RESET)`。 |
| **执行步骤** | 1. 父进程 `fork()` 长任务 `L`（`burn_cpu_us(120_000)`）后自身 `PARK(450_000)`；<br>2. `L` 运行约 `35 ms` 确认 `SELF.level == 2`（已稳固沉入 Q2）后，调用 `FEED`（411 `cmd=3`）设置 `app="ch5b_w_burn6"`, `start_delay_us=0, period_us=5_000, count=60`（即在随后约 `300 ms` 内每当经过检查点按周期补充 6ms Q0 短任务，确保 Q0 长期非空）；<br>3. 观测 `L` 跨越 200ms 全局提升时刻后被提升回 Q0 并推进至自身 120ms CPU 计算完成；<br>4. `L` 完成计算后调用 410 `waitpid_stat(-1, ...)` 回收全部 `60` 个由自己发起的短任务并确认其 `exit_code == 0` 随后退出；父进程唤醒后读取 `TRACE_READ` 并通过 410 回收 `L`（获取 `L` 的 `TaskSchedStat`）。 |
| **断言阈值与容差** | 1. `L.boost_cnt >= 1`；<br>2. **防饥饿核心判据**：`L.max_wait_us <= 240_000 us`（考虑 200ms 周期 + 最多一轮 10ms 时钟粒度 + Q0 排队延迟，绝不超过 240ms）；<br>3. `L` 与全部 60 个短任务均以 `exit_code == 0` 正常结束；<br>4. **`LOG=DEBUG` 校验**：串口日志包含 `[mlfq] boost pid=<L> from=[12]`；且若有原 Q0 任务在提升前已就绪，其顺序和余额不被破坏。 |
| **防假实现击穿点** | 击穿“未实现 200ms 周期提升导致低层任务在持续 Q0 冲击下永久饥饿”“`boost()` 未更新 `last_boost_us` 导致每次检查都疯狂全员提升”“提升仍在运行的低层任务时未将其放入 Q0 并重置 10ms 余额”“提升时把原 Q0 队列也重置回满 10ms”。 |
| **串口解析协议** | `[PASS] MLFQ_STAGE3.3B`<br>（`3A` 与 `3B` 全过后打印 `[PASS] MLFQ_STAGE3`） |

---

## 四、性能评测与消融实验规范（`ch5b_lab1_perf.rs` 附加题 +10 分 + 实验报告 5 分）

### 4.0 统一测量约束、对照编译矩阵与子项分值

#### 4.0.1 测量与统计约束

1. **纯净构建与固定平台**：所有性能实验必须关闭调试日志（不设置 `LOG=DEBUG`）；统一在单核 QEMU `virt` 机器（默认 128 MiB 内存）下运行。
2. **多轮独立冷启动**：`UTtests/bench_lab1.py` 对每一个（调度算法, 参数配置）组合**独立冷启动 QEMU 运行 5 次**（`R = 5`），每轮内部于各场景开始前执行 `411 RESET` 与 `412 RESET` 清零全局统计。
3. **统计输出口径**：
   - 单次运行多样本均值：$\bar{x} = \frac{1}{n}\sum_{i=0}^{n-1} x_i$；
   - 分位数（$P_{50}$、$P_{99}$）：样本升序后按索引 $k = \max(0, \lceil q \cdot n \rceil - 1)$ 取值；
   - 吞吐量（Throughput）：$\text{completed\_tasks} / [(\max(\text{finished\_us}) - \min(\text{created\_us})) / 10^6]$（单位：`tasks/s`）；
   - 时钟中断开销占比：$\text{irq\_overhead\_pct} = \frac{\text{timer\_irq\_ticks}}{\text{window\_ticks}} \times 100\%$；
   - 平均配额超支：$\text{avg\_overrun\_us} = \frac{\text{total\_overrun\_us}}{\text{overrun\_samples}}$；
   - 跨 5 次冷启动汇总：**中位数（Median）**为主值，同时报告 **四分位距（IQR）** 与 **变异系数（CV）**；若 `CV > 20%`，在 `[METRIC]` 汇总与 CSV 中附加标记 `unstable=1`。
4. **标准 `[METRIC]` 必填公共字段**：所有性能输出行均必须携带 `algo=<rr|stride|mlfq> cow_mode=<eager|cow> rep=<1..5>`，以供 `bench_lab1.py` 自动归类。

#### 4.0.2 双轨评测模式与对照组编译开关矩阵

鉴于正式指导书《Lab1.md》已要求学生删除 `from_existed_user()`、`stride_total` 等旧实现，**严禁在学生提交代码上尝试以 `COW_MODE=eager` 或 `SCHED_ALGO=rr/stride` 重新编译**。本规范严格区分以下两条运行轨道：

1. **学生 OJ 自动评测模式（`grade_lab1.py --oj --baseline-json <path>`）**：
   - 学生提交的内核仅以**默认配置编译一次**（COW + MLFQ），绝不切换学生代码中的算法/COW 模式；
   - `P1`、`P3`、`P4` 所需的基线对照数据（`eager_stride`、`eager_rr`），由评测 Docker 镜像中**预先编译好的官方只读基线二进制**（`baseline_eager_stride.bin`、`baseline_eager_rr.bin`）在**同物理机、同绑核容器**下生成的 `baseline_metrics.json` 提供，确保公平对比且不要求学生保留旧代码。
2. **项目团队基准消融模式（`bench_lab1.py --all --plot`）**：
   - 仅用于官方 `lab1_answer` / `lab1` 分支跑完整编译开关矩阵与项目展示图表：

| 实验对照组标签 | 对应分支起点 | 编译期开关组合 | 说明 |
| --- | --- | --- | --- |
| `eager_stride`（学生基线 / OJ 预编译） | `lab1` + `eval` | `SCHED_ALGO=stride COW_MODE=eager` | 生成 `baseline_eager_stride.bin`（立即复制 + Stride） |
| `eager_rr`（单队列 RR / OJ 预编译） | `lab1` + `eval` | `SCHED_ALGO=rr COW_MODE=eager` | 生成 `baseline_eager_rr.bin`（10ms 单队列 RR，非答案泄漏） |
| `cow_mlfq`（Lab 1 完整默认） | `lab1_answer` + `eval` | `SCHED_ALGO=mlfq COW_MODE=cow MLFQ_BOOST_US=200000 TIMER_HZ=100` | Lab 1 完整交付默认配置 |
| `eager_mlfq`（团队 COW 消融对照） | `lab1_answer` + `eval` | `SCHED_ALGO=mlfq COW_MODE=eager` | 同调度器下单独消融对比 Eager fork vs COW fork |
| `boost_ablation`（团队 Boost 消融） | `lab1_answer` + `eval` | `MLFQ_BOOST_US ∈ {0, 100000, 200000, 500000}` | `0` 表示关闭周期提升 |
| `timer_ablation`（团队时钟消融） | `lab1_answer` + `eval` | `TIMER_HZ ∈ {1000, 500, 200, 100}` | 必须整除 `CLOCK_FREQ = 10_000_000` |

#### 4.0.3 `ch5b_lab1_perf.rs` 10 分附加题评分分解（机制指标为主门限、时间指标入榜单）

> **附加题计分规则**：`P0`～`P4` 每项 **2 分**（共 **+10 分**），不计入必做 100 分总分；达成对应子项即可累加得分，最终总分不超过 **100 分**（`min(100, 必做得分 + 附加题得分)`）。

在 QEMU TCG 跨架构翻译环境下，时间受宿主机调度轻微影响，而**机制指标（物理帧、切换次数、`rdinstret` 已执行指令数）在同版本 QEMU 下具有 100% 确定性**。因此 `P0`～`P4` 的 OJ 自动判分硬门槛全部锚定确定性机制指标，同时将时间加速比输出至 `grade.json` 的 `performance_board` 字段供榜单可视化展示：

| 子项 ID | 检验目标 | 分值 | OJ 硬通过判定准则（机制指标为主门限） | `performance_board` 辅助展示 |
| --- | --- | ---: | --- | --- |
| `LAB1_PERF.P0` | 全场景完整性 | **+2** | 套件完整跑通无 panic，模块 A（`A1`、`A2`、`A3`）与模块 B（`B1`～`B4`）所有 `[METRIC]` 行字段完整且为合法有限正数 | 全量时间/指令/周期指标入库 |
| `LAB1_PERF.P1` | 模块 A1 收益判据 | **+2** | `N = 1024` 时，`cow_fork_exec.peak_new_frames < 0.25 * baseline_eager.peak_new_frames` 且 `cow_fork_exec.alloc_frames < 0.25 * baseline_eager.alloc_frames` | `cow_fork_exec.avg_us` 相对 `baseline_eager` 加速比 |
| `LAB1_PERF.P2` | 模块 A2 COW 微基准 | **+2** | `256` 页下 Copy 路径 `cow_copy_cnt == 256`、Reuse 路径 `cow_reuse_cnt == 256`（`cow_copy_cnt == 0`），且 **`copy_net_instret > reuse_net_instret`**（及 `kernel_avg_instret` 满足 Copy > Reuse） | `copy_net_cycles` vs `reuse_net_cycles` |
| `LAB1_PERF.P3` | 模块 B1 混合负载收益 | **+2** | **`mlfq.ctx_switch_cnt < baseline_rr.ctx_switch_cnt`** 且 `mlfq.short_resp_us <= 1.25 * baseline_rr.short_resp_us`（实际预期远小于 RR，保留 1.25x 防 TCG 抖动误杀） | `short_resp_us`、`short_tat_us`、`throughput_tps` |
| `LAB1_PERF.P4` | 模块 B3 $O(1)$ 复杂度判据 | **+2** | **`mlfq.avg_instret(N=200) / mlfq.avg_instret(N=1) <= 1.5`** 且 `baseline_stride.avg_instret(N=200) > mlfq.avg_instret(N=200)` | `avg_cycles(N=1..200)` 曲线 |

> 注：`A3`（基础微基准）、`B2`（Boost 消融）与 `B4`（`TIMER_HZ` 消融）的完整运行与合法 `[METRIC]` 输出计入 `P0` 与实验报告图表（不单设硬性跨编译胜负门限，避免不同宿主机 QEMU 抖动导致误判）。

---

### 4.1 模块 A：内存与进程创建性能

#### A1：进程创建三方横向对比（`Eager fork + exec` vs `COW fork + exec` vs `spawn`）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `perf.a1` / `UTtests/user/ch5b_lab1_perf.rs` + `ch5b_dummy_exit.rs` |
| **负载参数** | 父进程匿名脏页规模 $N \in \{16, 64, 256, 1024\}$ 页（64 KiB ～ 4 MiB），每页至少写脏首尾字节以建立真实页帧；每组创建路径重复 **`30` 次**。 |
| **对照组** | 1. **`eager_fork_exec`**：在 `COW_MODE=eager`（或 `lab1` 基线）下跑 `fork() → exec("ch5b_dummy_exit") → waitpid`；<br>2. **`cow_fork_exec`**：在 `COW_MODE=cow`（`lab1_answer`）下跑 `fork() → exec("ch5b_dummy_exit") → waitpid`；<br>3. **`spawn`**：直接调用 `spawn("ch5b_dummy_exit") → waitpid`（在两种模式下均可测作参考基线）。 |
| **采集与统计** | 每次迭代前 `sys_mem_stat(RESET)`，记录创建前时间戳 `t0`（169 微秒）、`waitpid` 返回后 `t1`，以及 `sys_mem_stat(READ)` 中的 `total_alloc_frames` 增量与 `avail_before - min_available_frames`。统计 `avg_us`、`p99_us`、`alloc_frames`、`peak_new_frames`。 |
| **输出协议示例** | `[METRIC] case=perf.a1 algo=mlfq cow_mode=cow path=cow_fork_exec n=1024 avg_us=<u64> p99_us=<u64> alloc_frames=<u64> peak_new_frames=<u64> rep=<1..5>` |
| **预期趋势与判据** | 随 $N$ 增大，`eager_fork_exec` 耗时与 `peak_new_frames` 呈 $O(N)$ 线性增长；`cow_fork_exec` 与 `spawn` 近似 $O(1)$/极缓增长。$N=1024$ 时 COW 延迟显著低于 Eager（`< 0.5×`），峰值新增物理帧低于 Eager 的 `0.25×`（`P1`）。 |

#### A2：COW 写缺页恢复延迟微基准（`Copy` vs `Reuse`）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `perf.a2` / `UTtests/user/ch5b_lab1_perf.rs` |
| **负载参数** | 匿名映射 `N = 256` 页（1 MiB）逐页写脏后 `fork()`，区分两条路径各自测量 `256` 次首次写缺页；`bench_lab1.py` 取 5 次冷启动中位数。 |
| **测量步骤** | 1. **基线测量（Writable Store）**：在已可写匿名页上连续测量 `256` 次 `rdinstret/rdcycle -> byte_write -> rdinstret/rdcycle`（若 U 态读 CSR 被 `mcounteren` 拦截则退回 S 态 `eval` 读取），求单次空载写入均值 `base_store_instret` / `base_store_cycles`；<br>2. **Copy 路径**：`fork()` 后子进程（与父进程共享全部 256 页）调用 `412 RESET`，对每页执行写操作触发共享拷贝，记录 `256` 个指令数/周期样本与 412 侧 `cow_fault_total_instret / cow_fault_max_instret / cow_fault_total_cycles`；<br>3. **Reuse 路径**：另一次 `fork()` 后子进程不写立即退出并被父进程 `waitpid` 回收（全部 256 页引用计数归 `1`），父进程调用 `412 RESET` 后同样逐页触发原地权限恢复，记录 `256` 个样本与 412 内核侧统计。 |
| **统计公式** | $\text{net\_instret} = \max(0, \text{raw\_instret} - \text{base\_store\_instret})$（`net_cycles` 同理）；主判据使用确定性 `instret`，辅报 `cycles`。 |
| **输出协议示例** | `[METRIC] case=perf.a2 algo=mlfq cow_mode=cow path=copy pages=256 net_mean_instret=<u64> p99_instret=<u64> kernel_avg_instret=<u64> net_mean_cycles=<u64> copy_cnt=256 reuse_cnt=0 rep=<1..5>`<br>`[METRIC] case=perf.a2 algo=mlfq cow_mode=cow path=reuse pages=256 net_mean_instret=<u64> p99_instret=<u64> kernel_avg_instret=<u64> net_mean_cycles=<u64> copy_cnt=0 reuse_cnt=256 rep=<1..5>` |
| **预期趋势与判据** | `Reuse` 路径省去了分配物理页帧与 `4096 B` 整页内存拷贝，其 `net_mean_instret` 与 `kernel_avg_instret` 在 QEMU TCG 下稳定、确定性地远低于 `Copy` 路径，且严格满足 `copy_cnt == 256` 与 `reuse_cnt == 256`（`P2`）。 |

#### A3：基线内存映射与系统调用微基准

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `perf.a3` / `UTtests/user/ch5b_lab1_perf.rs` |
| **负载与采集** | 1. 批量分配释放 `16` 页（`64 KiB`）并逐页触写：循环 `100` 次对比 `mmap+munmap` vs `sbrk(+65536)/sbrk(-65536)` 平均耗时（us）；<br>2. 连续 `10_000` 次 `sys_getpid()` 平均耗时（ns 与 cycles）；<br>3. 双进程交替 `2_000` 次 `yield_()` 单次切换平均耗时（us）。 |
| **输出协议示例** | `[METRIC] case=perf.a3 algo=<...> cow_mode=<...> mmap16_us=<u64> sbrk16_us=<u64> getpid_ns=<u64> getpid_cycles=<u64> yield_us=<u64> rep=<1..5>` |

---

### 4.2 模块 B：MLFQ 调度性能与参数消融

#### B1：长中短混合负载三算法横向对比

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `perf.b1` / `UTtests/user/ch5b_lab1_perf.rs` + `ch5b_w_burn300/50/5` |
| **对照组** | **`RR (10ms)`**（`SCHED_ALGO=rr`）vs **`Stride (等权重 16)`**（`SCHED_ALGO=stride`）vs **`MLFQ (10/20/40ms, Boost=200ms)`**（`SCHED_ALGO=mlfq`）。 |
| **负载配置（10 任务）** | 预热 `PARK(60_000)` + `411 RESET` 后：<br>1. `FEED` 立即投入 **3 个长任务**（`ch5b_w_burn300`，各消耗 `300 ms` CPU，`start_delay_us=0, period_us=0, count=3`）；<br>2. 同时预约 `start_delay_us=100_000`（`100 ms` 后同一检查点，此时 MLFQ 下长任务已沉至 Q2）投入 **3 个中任务**（`ch5b_w_burn50`，`count=3`）和 **4 个短任务**（`ch5b_w_burn5`，`count=4`）；<br>3. 父进程 `PARK(1_300_000)` 覆盖窗口，唤醒后用 410 依次回收全部 10 个任务并读 `411 READ`。 |
| **输出协议示例** | `[METRIC] case=perf.b1 algo=<rr|stride|mlfq> cow_mode=<...> short_resp_us=<u64> short_tat_us=<u64> med_tat_us=<u64> long_tat_us=<u64> throughput_tps=<f64> ctx_switch_cnt=<u64> rep=<1..5>` |
| **预期趋势与判据** | MLFQ 让新到的 5ms 短任务进入 Q0 立即抢占已沉入 Q2 的长任务，因此 `short_resp_us` 远低于 RR（RR 需排队等长任务依次用完 10ms）；长任务在 Q2 用 40ms 时间片运行使总 `ctx_switch_cnt` 显著低于 RR 与 Stride（`P3`）。 |

#### B2：持续高优冲击与 `MLFQ_BOOST_US` 周期消融

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `perf.b2` / `UTtests/user/ch5b_lab1_perf.rs` + `ch5b_w_burn6` |
| **对照组（编译期消融）** | `SCHED_ALGO=mlfq` 下切换 `MLFQ_BOOST_US` ∈ **`0`（关闭提升）** / **`100_000`（100ms）** / **`200_000`（200ms 默认）** / **`500_000`（500ms）**。 |
| **负载配置** | 预热后 `fork()` 1 个长任务 `L`（`burn_cpu_us(250_000)`，同时兼容内建看门狗：若墙钟超过 `1_200 ms` 仍未完成则停止自旋并标记 `starved=1` 退出，避免 `BOOST=0` 永久卡死）；待 `L` 运行约 `35 ms` 沉入 Q2 后，`FEED` 连续注入 **`80` 个** `ch5b_w_burn6` 短任务（`period_us=10_000`，覆盖 `800 ms` 持续 Q0 冲击）。<br>**内核堆内存预算注记**：AhaCore `KERNEL_HEAP_SIZE = 0x200_0000`（32 MiB），`KERNEL_STACK_SIZE = 8 KiB`；将短任务上限控制在 `80～100` 个并发僵尸态 PCB（约占 `< 1 MiB` 内核堆）并在父进程唤醒后立即循环 `waitpid(-1)` 回收，可确保绝不触发内核堆 OOM。 |
| **输出协议示例** | `[METRIC] case=perf.b2 algo=mlfq cow_mode=<...> boost_us=<u64> long_max_wait_us=<u64> long_starved=<0|1> short_resp_us=<u64> long_boost_cnt=<u64> rep=<1..5>` |
| **预期趋势** | `boost_us=0` 时 `long_starved=1` 且 `long_max_wait_us` 逼近整个 `800 ms` 窗口；`100ms` 延迟最低但短任务微有干扰；`200ms`（默认）将 `long_max_wait_us` 控制在 `~200–240 ms` 内且几乎零扰动；`500ms` 长任务最大等待升至 `~500 ms`。 |

#### B3：大规模就绪队列选队复杂度对比（`Stride O(n)` vs `MLFQ O(1)`）

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `perf.b3` / `UTtests/user/ch5b_lab1_perf.rs` |
| **对照组与负载** | **`SCHED_ALGO=stride`** vs **`SCHED_ALGO=mlfq`**（可附 `rr`）；就绪队列规模 $N \in \{1, 10, 50, 100, 200\}$。用户态循环调用 `411 cmd=2 (BENCH_FETCH, N)`，内核在独立调度器实例中填充 $N$ 个哑任务克隆后连续执行 `10_000` 次 `enqueue + fetch`，同时以 RISC-V `instret`（主判据）与 `cycle`（辅报）计算单次均值。 |
| **输出协议示例** | `[METRIC] case=perf.b3 algo=<stride|mlfq> cow_mode=<...> n=<1|10|50|100|200> iters=10000 total_instret=<u64> avg_instret=<u64> total_cycles=<u64> avg_cycles=<u64> rep=<1..5>` |
| **预期趋势与判据** | Stride 每次遍历整个 `VecDeque` 求最小值，`avg_instret` 与 `avg_cycles` 随 $N$ 呈 $O(n)$ 线性飙升；MLFQ 仅检查至多 3 个队列队首，在 QEMU TCG 下 `avg_instret(200) / avg_instret(1) <= 1.5` 且 `N=200` 时明显低于 Stride（`P4`）。 |

#### B4：时钟检查周期 `TIMER_HZ` 工程权衡消融

| 规格字段 | 内容 |
| --- | --- |
| **测例 ID / 文件名** | `perf.b4` / `UTtests/user/ch5b_lab1_perf.rs` |
| **对照组（编译期消融）** | `SCHED_ALGO=mlfq` 下切换 `TIMER_HZ` ∈ **`1000`（1ms）** / **`500`（2ms）** / **`200`（5ms）** / **`100`（10ms 默认）**。 |
| **负载与采集** | 预热 + `411 RESET` 后，并发运行 4 个纯计算进程（各 `200 ms` CPU），期间 `eval` 在 `charge_current()` 扣减 `remaining_us` **之前**统计 `overrun_us = elapsed_us.saturating_sub(remaining_us)`，在时钟中断处理入口/出口利用 `rdtime` 累计 `timer_irq_ticks`。 |
| **输出协议示例** | `[METRIC] case=perf.b4 algo=mlfq cow_mode=<...> timer_hz=<100|200|500|1000> avg_overrun_us=<u64> max_overrun_us=<u64> irq_overhead_pct=<f64> timer_irq_cnt=<u64> rep=<1..5>` |
| **预期趋势** | `1000Hz` 将 `max_overrun_us` 压到 `~1ms` 内，但 `irq_overhead_pct` 成倍上升；`100Hz`（10ms 默认）在保证可接受配额控制精度的同时将中断 CPU 开销占比保持在极低水平，实证 10ms 周期选取的合理性。 |

---

### 4.3 实验报告规范（`reports/lab1.md` / `.pdf`，5 分）

| 评分维度 | 分值 | 必须包含内容与验收要求 |
| --- | ---: | --- |
| **1. 性能图表与量化分析** | **2** | 至少包含由 `UTtests/bench_lab1.py` 实测生成的 4 张核心图表及数据表：<br>① 模块 A1 进程创建三方对比柱状/折线图（延迟 + 峰值物理帧随 $N$ 变化）；<br>② 模块 A2 COW `Copy` vs `Reuse` 周期对比图；<br>③ 模块 B1+B3 混合负载对比与 $O(1)$ vs $O(n)$ 选队复杂度曲线图；<br>④ 模块 B2+B4 `Boost` 周期与 `TIMER_HZ` 消融权衡图。 |
| **2. 调度轨迹与 COW 页表分析** | **1** | 复现指导书图 2（`A 75ms / B 35ms`）实测时间线并与理论边界（0/10/20/30/40/60/100/105/110 ms）对比误差原因；画出一组父/子/孙 `fork_cow` 前后页表 `PTEFlags`（`V/R/W/U/COW`）及 `Arc` 引用计数演进表。 |
| **3. 指导书思考题作答** | **1** | 完整严谨回答《Lab1-进程管理实验指导书》第五章全部 3 道思考题（`fork+exec` 省去哪一步复制、A 余额重置为 20ms 后首个变化区间、主动让出到 Lab 2 阻塞唤醒的轨迹演变）。 |
| **4. 代码统计与诚信声明** | **1** | `git diff --stat` 核心改动文件行数统计、已知边界说明，以及独立完成实验的学术诚信（Honor Code）声明与签名。 |

---

## 五、100 分制自动评分细则、脚本规程与串口协议汇总

### 5.1 100 分制完整评分矩阵

| 编号 | 套件 / 交付物 | 子测例 ID | 分值 | 核心机器判定条件 |
| ---: | --- | --- | ---: | --- |
| 1 | `ch5b_usertest` | `USERTEST` | **10** | 串口输出 `Basic usertests passed!`，无 panic，且 `sys_set_priority(<2)` 返回 `-1`、`>=2` 返回设置值 |
| 2 | `ch5b_utbase_perf` | `UTBASE_PERF.U1` | **2** | `exec` 复位用户堆后 `sbrk(4096)` 读写及回收全对，子进程 `exit(0)` |
| 3 | `ch5b_utbase_perf` | `UTBASE_PERF.U2` | **2** | 非法 `mmap/munmap` 拦截返回 `-1`，局部解除访问退出码 `-2`，`base.mem` 指标输出合法 |
| 4 | `ch5b_utbase_perf` | `UTBASE_PERF.U3` | **2** | 跨页 `TimeVal` 两页均写回，10MHz 时钟相对 `rdtime/10` 偏差 `<= 1%` |
| 5 | `ch5b_utbase_perf` | `UTBASE_PERF.U4` | **2** | `getpid_ns < 50_000` 且 `yield_us < 1_000`，`base.syscall` 指标合法 |
| 6 | `ch5b_utbase_perf` | `UTBASE_PERF.U5` | **2** | 空指针/内核高址/跨页无 `\0`/超长无 `\0`/不存在程序共 10 次调用全返回 `-1` 且不 panic |
| 7 | `ch5b_cow_suite` | `COW_SUITE.C1A` | **4** | 1024 脏页 `fork` 后父增量分配 `<= 64` 帧，子只读全对，`cow_copy_cnt <= 8` |
| 8 | `ch5b_cow_suite` | `COW_SUITE.C1B` | **3** | $K \cdot P > A$ 个子进程并发存活 `fork` 全成功且 `min_available_frames >= A - K·64` |
| 9 | `ch5b_cow_suite` | `COW_SUITE.C2A` | **4** | 父(`17`→`51`) / 子(`42`) / 孙(`91`) 写入完全隔离，子写触发 `cow_copy_cnt >= 1` |
| 10 | `ch5b_cow_suite` | `COW_SUITE.C2B` | **3** | 4 组独立跨页/共享写回（7 页，`get_time`/`waitpid`/`waitpid_stat`/`read`）均保持父 `0xA5`，`kwrite_cow_cnt >= 4` |
| 11 | `ch5b_cow_suite` | `COW_SUITE.C3A` | **3** | 子未写退出回收后父写：`cow_fault+1`、`cow_reuse+1`、`cow_copy+0`、增量帧 `== 0` |
| 12 | `ch5b_cow_suite` | `COW_SUITE.C3B` | **3** | 子先写 copy 后存活期间父写：`cow_reuse+1`、`cow_copy+0`、增量帧 `== 0` |
| 13 | `ch5b_cow_suite` | `COW_SUITE.C4A` | **3** | 只读匿名页及 `.text` 代码段写入均以 `-2` 终止且 `cow_fault_fail_cnt >= 2` |
| 14 | `ch5b_cow_suite` | `COW_SUITE.C4B` | **2** | 子局部 `munmap` 不释放共享帧，父全量 `munmap` 回收后可用帧回到 `A0 ± 3` |
| 15 | `ch5b_mlfq_stage1` | `MLFQ_STAGE1.S1A` | **5** | 3 子进程 4 轮严格按 `A,B,C × 4` FIFO 轮转 |
| 16 | `ch5b_mlfq_stage1` | `MLFQ_STAGE1.S1B` | **3** | 新建 `W` 进 Q0 队尾（晚于已有 Q0 任务），无重复入队 |
| 17 | `ch5b_mlfq_stage1` | `MLFQ_STAGE1.S1C` | **2** | 原 `ch5b_mlfq_probe` 首次运行次序与 `MLFQ_TEST PASS` 通过 |
| 18 | `ch5b_mlfq_stage2` | `MLFQ_STAGE2.2A` | **10** | `seg0∈[7,21]ms`、`seg1∈[16,26]ms`、`seg2∈[34,48]ms`、`demote_cnt>=2`、`final_level==2`、有 `0→1` 与 `1→2` 日志 |
| 19 | `ch5b_mlfq_stage2` | `MLFQ_STAGE2.2B` | **10** | 频繁 `3ms` `yield_()` 累计至 `[10,13.5]ms` 降入 Q1、`[30,34.5]ms` 降入 Q2，`S` 周转 `<= 20ms` |
| 20 | `ch5b_mlfq_stage3` | `MLFQ_STAGE3.3A` | **10** | 三任务抢占：`C` 抢占 `A` 先退出，`A` 回 Q1 队首保留 `[8,12]ms` 余额并先于 `B` 恢复且仅跑完余量即降 Q2 |
| 21 | `ch5b_mlfq_stage3` | `MLFQ_STAGE3.3B` | **10** | 持续 Q0 短任务冲击下 `L.boost_cnt >= 1`、`L.max_wait_us <= 240_000`、全任务退出且含 `boost` 日志 |
| 22 | `reports/lab1.md`/`.pdf` | `REPORT` | **5** | 图表(2) + 轨迹与页表分析(1) + 思考题(1) + 代码统计与声明(1) |
| **必做总计** | | | **100** | `10 + (2×5) + (4+3+4+3+3+3+3+2) + (5+3+2) + (10+10) + (10+10) + 5 = 100` |
| 23 | `ch5b_lab1_perf`（附加题） | `LAB1_PERF.P0`～`P4` | **+10** | 完整性(2) + A1 COW 帧省(2) + A2 `instret` copy/reuse(2) + B1 切换/响应(2) + B3 $O(1)$ `instret`(2)；加分后封顶 100 |

### 5.2 自动化脚本运行规程与 OJ 平台执行约束

1. **构建与分组运行顺序（`grade_lab1.py`）**：
   - **OJ 模式（`--oj --baseline-json <path>`）**：学生代码**仅在默认配置下编译一次**（`Phase 1` 无日志：`BASE=2 UT_TESTS=1`，`Phase 2` 调试日志：`BASE=2 UT_TESTS=1 LOG=DEBUG`），绝不在学生代码上切 `COW_MODE=eager` 或 `SCHED_ALGO=rr/stride`；`P1`/`P3`/`P4` 直接读取同物理机预编译的官方 `baseline_metrics.json`。
   - **本地/团队完整模式**：`Phase 1` 运行 `ch5b_usertest`、`ch5b_utbase_perf`、`ch5b_cow_probe`、`ch5b_cow_suite`、`ch5b_mlfq_probe`、`ch5b_mlfq_stage1`、`ch5b_lab1_perf`；`Phase 2`（`LOG=DEBUG`）运行 `ch5b_mlfq_probe`、`ch5b_mlfq_stage2`、`ch5b_mlfq_stage3`。
2. **OJ 物理机与容器隔离约束（`Intel i3-8350K + Docker + QEMU TCG`）**：
   - **架构与虚拟化**：宿主机为 Intel x86_64，运行 RISC-V 64 QEMU TCG（跨架构不支持 KVM）；
   - **容器资源与核隔离**：每次评测在独立容器内运行，绑定独占单物理核（`--cpuset-cpus=<core_id>`），禁用网络（`--network=none`），限定内存与进程数（`--memory=2g --pids-limit=256`），并使用 `tmpfs` 挂载工作区消除宿主机磁盘 I/O 抖动。
3. **超时配置（`UTtests/qemu.py`）**：
   - 将原硬编码 `20s` 超时升级为可配置机制：默认读取环境变量 `AHA_QEMU_TIMEOUT`（缺省 `20` 秒），并支持按测例传参覆盖：`ch5b_usertest` 建议 `90s`，`ch5b_cow_suite` 建议 `120s`，`ch5b_mlfq_stage2/3` 建议 `120s`，`ch5b_lab1_perf` 建议 `300s`。
4. **非预期相位重试**：
   - 若 `ch5b_mlfq_stage2` 或 `ch5b_mlfq_stage3` 某子项输出 `[RETRY] ... reason=unexpected_boost`，`gradelib.py` / `test_lab1.py` 立即重启 QEMU 单独重跑该测例（上限 **3 次**）；超过 3 次仍失败则该子项记 0 分。
5. **结构化评分输出（`reports/grade.json`，必做 95 分机评 + 5 分报告 + 性能附加题 10 分封顶 100）**：
   - `grade_lab1.py` 终端打印每子项彩色 `[OK]` / `[FAIL]` 与分值，并导出 `reports/grade.json`：显式分离 `auto_score`（必做机评满分 `95`）、`perf_bonus_score`（性能附加题满分 `10`，5 项 × 2 分）与 `report_score`（实验报告满分 `5`），最终总分 `min(100, auto_score + report_score + perf_bonus_score)`，同时包含 `mechanism_metrics`、`time_metrics`、`performance_board`、`git_commit` 与 `items`。

---

## 六、内核待补齐能力与跨实验模块边界清单（Kernel Gap Checklist）

### 6.1 A 类：支撑 Lab 1 100 分评测与三方对比必补的轻量内核接口

以下 9 项属于**评测基础设施与轻量接口修复**，必须由评测基础设施在 `lab1`（学生起点）与 `lab1_answer`（参考实现）同步植入且保持**接口与 `os/src/eval/` 逐字节一致**：

#### A1. 跨实验无冲突系统调用号分配与 `#[repr(C)]` 契约（410–412）

**跨实验系统调用号分配表（全局防冲突规划）**：

| 号段 | 归属模块 / 实验 | 具体用途 | 状态 |
| --- | --- | --- | --- |
| `63–260` | rCore 上游原有 | `read(63)`、`write(64)`、`exit(93)`、`yield(124)`、`set_priority(140)`、`get_time(169)`、`getpid(172)`、`sbrk(214)`、`munmap(215)`、`fork(220)`、`exec(221)`、`mmap(222)`、`waitpid(260)` | 已存在 |
| `400` | AhaCore 基线 | `sys_spawn(400)` | 已存在 |
| **`410–412`** | **Lab 1 评测接口（本规范定义）** | `SYSCALL_WAITPID_STAT(410)`、`SYSCALL_SCHED_METRICS(411)`、`SYSCALL_MEM_STAT(412)` | **Lab 1 必补** |
| **`413–429`** | **预留给后续 Lab 2～4 评测接口** | 统一 `eval` 观测与压测预留号段，避免挤压业务 syscall | **保留不占用** |
| `460–480` | Lab 2 进程通信业务系统调用 | 线程、互斥锁、信号量、条件变量、共享内存、睡眠等（按指导书规划） | Lab 2 独占 |
| `34–57` | Lab 3 文件系统业务系统调用 | `mkdir`、`chdir`、`link`、`unlink`、`symlink` 等标准 POSIX 风格号段 | Lab 3 独占 |

**系统调用常量与 `#[repr(C)]` 结构体精确定义（`os/src/eval/` 与用户态 `eval_abi.rs` 共用）**：

```rust
pub const SYSCALL_WAITPID_STAT: usize = 410; // (pid: isize, exit_code_ptr: *mut i32, stat_ptr: *mut TaskSchedStat) -> isize
pub const SYSCALL_SCHED_METRICS: usize = 411; // (cmd: usize, arg1: usize, arg2: usize) -> isize
pub const SYSCALL_MEM_STAT: usize = 412;      // (cmd: usize, stat_ptr: *mut MemCowStat) -> isize

/// 410 返回语义与 sys_waitpid 完全一致：
/// -1: 无此子进程；-2: 子进程尚未退出；>0: 实际回收到的子进程 PID。
/// 成功时先写回 exit_code 与 TaskSchedStat，写回成功后再释放子进程 PCB。
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct TaskSchedStat {
    pub pid: u64,          // 子进程 PID
    pub created_us: u64,   // 首次进入就绪队列的微秒时间戳（add_task 采集）
    pub first_run_us: u64, // 首次被调度运行的微秒时间戳（run_tasks 首次切入采集）
    pub finished_us: u64,  // 退出时刻微秒时间戳（exit_current_and_run_next 采集）
    pub total_run_us: u64, // 累计实际占用 CPU 的总微秒数（含最后一段退出结算）
    pub total_wait_us: u64,// 累计处于就绪队列等待调度的总微秒数
    pub max_wait_us: u64,  // 单次连续在就绪队列等待的最长微秒数（防饥饿核心指标）
    pub final_level: u64,  // 退出前所处的 MLFQ 队列层级（0/1/2）
    pub yield_cnt: u64,    // 主动调用 sys_yield 的次数
    pub demote_cnt: u64,   // 观察到的从高层降入低层的累计次数
    pub preempt_cnt: u64,  // 被更高优先级抢占放回本级队首的累计次数
    pub boost_cnt: u64,    // 在全局周期提升中被提拔回 Q0 的累计次数
    pub dispatch_cnt: u64, // 被调度器选中切入运行的总次数
    pub exit_code: i64,    // 进程退出码（符号扩展为 i64，方便定长对齐）
} // 共 14 * 8 = 112 Bytes

/// 411 命令枚举（cmd = args[0]）：
/// cmd = 0 (READ):   将 GlobalSchedMetrics 写入 args[1] 指向的 *mut GlobalSchedMetrics，返回 0
/// cmd = 1 (RESET):  清零所有全局计数与 overrun 水位并重置 window_start_us，返回 0
/// cmd = 2 (BENCH_FETCH): args[1]=queue_len (N), args[2]=*mut FetchBenchResult；
///                        内核新建独立调度器实例并向其填入同一哑 TCB 的 Arc 克隆 N 份，
///                        连续执行 10_000 次 (enqueue + fetch)，同时用 rdinstret 与 rdcycle 测指令数与周期并写回
/// cmd = 3 (FEED):   args[1]=*const FeedSpec；由内核在时钟检查点创建短任务入 Q0 队尾（父进程=调用者）；
///                   start_delay_us=0 表示下一检查点，period_us=0 表示同一检查点全部注入；返回 0 或 -1
/// cmd = 4 (FEED_STOP): 取消当前未投喂完的 FEED 计划，返回 0
/// cmd = 5 (PARK):   args[1]=duration_us；调用者从当前时刻起阻塞/挂起到期前不入就绪队列，
///                   到期后按原级队尾重新入队（Lab 1 无 sys_sleep 时的静默等待机制），返回 0
/// cmd = 6 (TRACE_CTL): args[1]=0(关闭) / 1(开启) / 2(清空 4096 条环形缓冲区)
/// cmd = 7 (TRACE_READ): args[1]=*mut SchedTraceEntry, args[2]=capacity；拷贝并消费环形缓冲记录，返回实际条数
/// cmd = 8 (SELF):   args[1]=*mut SelfSched；读取调用者自身实时累计运行时间（含当前未切出片段）、当前层级与调度次数
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct GlobalSchedMetrics {
    pub ctx_switch_cnt: u64,     // 全局调度切换（schedule() 换入新任务）总次数
    pub fetch_cnt: u64,            // 调度器 fetch() 调用总次数
    pub fetch_total_instret: u64,  // 正常调度路径 fetch() 累计已执行指令数（TCG 确定性）
    pub fetch_total_cycles: u64,   // 正常调度路径 fetch() 累计 CPU 周期数（辅助参考）
    pub timer_irq_cnt: u64,      // 时钟中断触发总次数
    pub timer_irq_ticks: u64,    // 时钟中断处理累计耗时（10MHz 硬件 tick 数）
    pub total_overrun_us: u64,   // 累计配额超支微秒数（在 charge_current 扣减前计算）
    pub max_overrun_us: u64,     // 单次最大配额超支微秒数
    pub overrun_samples: u64,    // 记录到超支事件的样本次数
    pub window_start_us: u64,    // 上次 RESET 的微秒时间戳
    pub completed_tasks: u64,    // 窗口内已退出完成任务总数
    pub sched_algo: u64,         // 当前编译调度算法：0=rr, 1=stride, 2=mlfq
    pub timer_hz: u64,           // 当前编译时钟频率（Hz）
    pub boost_us: u64,           // 当前编译全局提升周期（us，0 表示关闭）
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct FetchBenchResult {
    pub algo: u64,          // 0=rr, 1=stride, 2=mlfq
    pub n: u64,             // 队列规模 N
    pub iters: u64,         // 固定 10_000
    pub total_instret: u64, // 10_000 次 enqueue+fetch 总执行指令数（主判据）
    pub avg_instret: u64,   // total_instret / iters
    pub total_cycles: u64,  // 10_000 次 enqueue+fetch 总周期（辅助）
    pub avg_cycles: u64,    // total_cycles / iters
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct FeedSpec {
    pub app_name_ptr: u64,   // 用户态 C 字符串指针（以 \0 结尾，经安全检查读取）
    pub start_delay_us: u64, // 首次注入延迟（0 表示紧接的下一个时钟检查点）
    pub period_us: u64,      // 连续注入间隔（0 表示同一检查点一次性注入 count 个）
    pub count: u64,          // 计划注入任务总数
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct SchedTraceEntry {
    pub pid: u64,        // 运行任务 PID
    pub level: u64,      // 本运行片段所属层级（0/1/2）
    pub start_us: u64,   // 切入运行的微秒时间戳
    pub end_us: u64,     // 切出或退出的微秒时间戳
    pub out_kind: u64,   // 切出原因：0=退出(Exit), 1=回队尾(Demote/Yield/Boost), 2=回队首(Preempt)
    pub cum_run_us: u64, // 截止本片段结束时该任务累计总运行微秒数
}

#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct SelfSched {
    pub total_run_us: u64, // 截止调用瞬间的实时累计运行微秒（已累加当前片段 now - run_started_us）
    pub level: u64,        // 当前所在层级（0/1/2）
    pub dispatch_cnt: u64, // 当前累计被调度次数
}

/// 412 命令枚举（cmd = args[0]）：
/// cmd = 0 (READ):  写入 MemCowStat 到 args[1] 指向的 *mut MemCowStat
/// cmd = 1 (RESET): 清零统计计数并把 min_available_frames 重置为当前 available_frames
#[repr(C)]
#[derive(Copy, Clone, Default)]
pub struct MemCowStat {
    pub available_frames: u64,       // 当前剩余物理页帧（复用 frame_allocator::available_frames()）
    pub min_available_frames: u64,   // 自上次 RESET 以来出现过的最小可用物理页帧（水位线）
    pub total_alloc_frames: u64,     // 自上次 RESET 以来累计调用 frame_alloc() 成功分配次数
    pub total_dealloc_frames: u64,   // 自上次 RESET 以来累计回收帧次数
    pub cow_fault_cnt: u64,          // StorePageFault 进入 COW 判定路径的总次数
    pub cow_copy_cnt: u64,           // 缺页处理成功且分配了新物理帧（共享复制）的次数
    pub cow_reuse_cnt: u64,          // 缺页处理成功且 0 新帧分配（唯一持有者原地复用）的次数
    pub cow_fault_fail_cnt: u64,     // StorePageFault 处理失败（如写只读页/代码段）的次数
    pub cow_fault_total_instret: u64, // 内核处理可恢复 COW 缺页累计消耗指令数（主判据）
    pub cow_fault_max_instret: u64,   // 内核处理单次 COW 缺页峰值指令数
    pub cow_fault_total_cycles: u64,  // 内核处理可恢复 COW 缺页累计消耗 cycle 数（辅助）
    pub cow_fault_max_cycles: u64,    // 内核处理单次 COW 缺页峰值 cycle 数
    pub kwrite_cow_cnt: u64,          // 经 syscall 包装层观测到的内核写回触发新增物理帧事件次数
    pub cow_mode: u64,               // 当前编译模式：0=eager, 1=cow
}
```

> **COW 写回一致性要求（待确认项备注）**：`eval::copy_out()` 向用户空间写回上述所有结构体及退出码时，在完成第 1 关后**必须统一通过 `MemorySet::copy_to_user()`** 执行写回，确保 `C2B` 跨页写回与父子共享页写回完全遵守 COW 语义；建议后续在《Lab1-进程管理实验指导书》第 1.4 节同步标注将评测写回入口纳入 `MemorySet::copy_to_user()` 检查范围（此项列为指导书同步待确认项）。

#### A2. `exit_current_and_run_next()` 退出结算与 `charge_current()` 防御性加固

- **现状缺陷**：`lab1_answer@c9d1e3b9` 中 `exit_current_and_run_next()` 直接调用 `take_current_task().unwrap()`，既未在退出前结算最后一段运行时间（导致不足 10ms 即结束的短任务 `total_run_us` 统计为 `0`），且 `charge_current()` 中的 `processor.run_started_us.take().unwrap()` 在无起点调用时易引发 panic。
- **修复要求**：
  1. 在 `exit_current_and_run_next()` 中 `take_current_task()` 之前先调用 `charge_current(get_time_us())` 完成最后运行段结算与 `eval` 账本归档；
  2. 将 `charge_current()` 内的 `.take().unwrap()` 改为安全分支（`let Some(started) = processor.run_started_us.take() else { return false; };`）；并在扣减 `remaining_us` 之前通知 `eval::record_overrun(elapsed_us, remaining_us)`。

#### A3. 编译期对照组开关（`option_env!` + `const` 解析）

仿照 `os/src/logging.rs`，在内核中引入编译期环境变量开关（缺省时取安全默认值）：

| 环境变量 | 可选值 | 默认值（`lab1_answer`） | 默认值（`lab1` 学生起点） | 行为说明 |
| --- | --- | --- | --- | --- |
| `SCHED_ALGO` | `rr` / `stride` / `mlfq` | `mlfq` | `stride` | 调度器后端选择；`rr` 复用上游 ch5 单队列 10ms 轮转（非答案泄漏） |
| `COW_MODE` | `eager` / `cow` | `cow` | `eager` | `fork()` 页复制策略开关，支持同调度器下消融对比 |
| `MLFQ_BOOST_US` | 非负整数（如 `0`, `100000`, `200000`, `500000`） | `200000` | — | `"0"` 表示关闭周期性全局提升 |
| `TIMER_HZ` | `100` / `200` / `500` / `1000` | `100` | `100` | 编译期 `const _: () = assert!(CLOCK_FREQ % TIMER_HZ == 0);` 强制整除校验 |

#### A4. `os/build.rs` 环境变量变更重编声明

当前 `os/build.rs` 仅声明了 `cargo:rerun-if-changed=../user/src/` 与 `TARGET_PATH`，若仅改 `LOG`、`TIMER_HZ` 等环境变量重新 `make build`，Cargo 不会触发重编导致消融实验跑出旧二进制。必须在 `os/build.rs` 的 `main()` 中补充：
```rust
for var in ["LOG", "SCHED_ALGO", "COW_MODE", "MLFQ_BOOST_US", "TIMER_HZ"] {
    println!("cargo:rerun-if-env-changed={}", var);
}
```

#### A5. `Makefile` 与 `os/Makefile` 参数透传及评测目标

- 根目录 `Makefile` 必须将 `UT_TESTS`、`LOG`、`SCHED_ALGO`、`COW_MODE`、`MLFQ_BOOST_US`、`TIMER_HZ` 全量透传至 `os/Makefile`；`os/Makefile` 通过 `export` 暴露给 `cargo build`。
- 根目录 `Makefile` 新增标准目标：`test-baseline`、`test-cow`、`test-lab1`（支持 `STAGE=1..3` 与 `LEVEL=2..4`）、`grade-lab1`、`bench-lab1`。

#### A6. `UTtests/qemu.py` 超时配置与 `[INPUT]` 自动应答

- 增加环境变量 `AHA_QEMU_TIMEOUT`（缺省 `20` 秒）与 `run_tests(..., timeout=...)` 单测例超时覆盖参数（供 `usertest` 90s、`cow_suite`/`stage2`/`stage3` 120s、`lab1_perf` 300s 使用）。
- 在流式读取串口过程中实时匹配 `[INPUT] <tag> key=<c>`，一旦捕获立即**仅写入单字节 `<c>`（严禁附带 `\r` 或 `\n`）**至 QEMU `stdin`，解除 `C2B` `sys_read(0, RD, 1)` 阻塞且不污染 `user_shell` 提示符同步。

#### A7. 开启用户态 `rdinstret` / `rdcycle` / `rdtime` 计数器访问权限与编译规范

- **计数器权限**：在内核启动阶段（`os/src/main.rs` 或 `trap::init()`）显式设置 RISC-V `scounteren`（允许 U 模式直接执行 `rdinstret`、`rdcycle`、`rdtime` 指令）。若 RustSBI 的 M 态 `mcounteren` 仍拦截 U 态读取（触发 `IllegalInstruction`），则评测微基准自动回退至 S 态 `eval` 内读取 `instret`/`cycle`。
- **严格编译规范注记**：AhaCore `os/src/main.rs` 强制启用 `#![deny(missing_docs)]` 与 `#![deny(warnings)]`。所有 `os/src/eval/` 新增 `pub` 结构体、字段、枚举与函数以及条件编译开关代码，必须补全 `///` 文档注释并在全部 `SCHED_ALGO` / `COW_MODE` 编译组合下做到零警告。

#### A8. `os/src/eval/` 统一旁路观测框架与去侵入化钩子清单

为防止学生代码自我上报数据造假并避免侵入学生修改的 `memory_set.rs`，所有统计均由只读基座 `os/src/eval/` 与只读包装层做**旁路观测**（所有植入行统一标注 `// [AhaCore-EVAL] 勿删`）：

| 所在文件 : 函数 | 植入的 `eval` 钩子 | 观测内容与去侵入化防伪逻辑 |
| --- | --- | --- |
| `mm/frame_allocator.rs : frame_alloc / dealloc` | `eval::mem_stat::on_alloc / on_dealloc` | 统计真实物理帧分配/释放次数与最低可用帧水位线（`available_frames()` 开放 `pub(crate)`） |
| `trap/mod.rs : trap_handler (StorePageFault)` | `eval::mem_stat::observe_cow_fault(\|\| ...)` | 在执行 `resolve_cow_fault(stval)` 前后读取 `total_alloc_frames`、`rdinstret` 与 `rdcycle`：返回 `true` 且增量 `>= 1` 计 `copy`，增量 `== 0` 计 `reuse`，返回 `false` 计 `fail` |
| `syscall/mod.rs : syscall` 分发包装层 | `eval::mem_stat::observe_kwrite_cow(\|\| ...)` | **不在学生 `mm/memory_set.rs:copy_to_user` 内插桩**：改为在只读基座 `os/src/syscall/mod.rs` 包装 `sys_get_time` / `sys_waitpid` / `sys_read` / `410`，观测调用前后 `total_alloc_frames` 增量（增量 `>= 1` 则 `kwrite_cow_cnt += 1`）并配合 `C2B` 黑盒共享隔离断言 |
| `task/manager.rs : add_task / fetch_task / requeue_task` | `eval::sched_stat::on_add / on_fetch / on_requeue` | 记录 `created_us`、`fetch_cnt`、`fetch_total_instret`、`fetch_total_cycles`；通过比对任务当前 `level` 与上次登记层级自动识别 `boost` / `demote`，`QueuePosition::Front` 计 `preempt` |
| `task/processor.rs : run_tasks / schedule / charge_current` | `eval::sched_stat::on_dispatch / on_switch_out / record_overrun` | 记录 `first_run_us`、`total_run_us`、`total_wait_us`、`max_wait_us`、写入环形 `SchedTraceEntry`、记录扣减前 `overrun_us` |
| `task/mod.rs : exit_current_and_run_next` | `eval::sched_stat::on_exit` | 补调 `charge_current()` 后归档 `finished_us` 与 `TaskSchedStat` 至按 PID 索引的退出表，等待 410 读取后清除 |
| `trap/mod.rs`（Timer 分支）+ `task/processor.rs`（`run_tasks` 空队列分支） | `eval::feed::poll_due(now_us)` | 在两处同时检查到期 `PARK` 唤醒与到期 `FEED` 任务创建入 Q0 队尾（Timer 分支必须在 `reschedule_current(Timer)` **之前**调用，保证同检查点触发抢占） |

#### A9. 零答案泄漏门禁规范（`UTtests/check_no_leak.py`）

- 在 `lab1` 学生分支植入 `os/src/eval/`、`410–412` 及编译期开关时，必须严格确保**零参考实现泄漏**：
  1. `lab1` 分支中**不得出现** `os/src/task/mlfq.rs`、`fork_cow`、`ensure_user_writable` 或 `resolve_cow_fault` 实体实现；
  2. 若在 `lab1` 分支尝试以 `SCHED_ALGO=mlfq` 或 `COW_MODE=cow` 编译，应触发明确的 `compile_error!`（或安全回退并打印构建警告）；`SCHED_ALGO=rr` 仅包含上游 rCore ch5 原生 FIFO 轮转，不构成答案泄漏；
  3. `lab1` 分支的 `trap/mod.rs` 中可预先拆分出 `StorePageFault` 分支并包裹 `eval::mem_stat::observe_cow_fault(|| false)` 骨架（默认直接返回失败走 `-2` 退出路径，运行时等价于基线）；
  4. 新增 `UTtests/check_no_leak.py` 作为发题前 CI 校验：`git diff lab1 lab1_answer -- os/src/eval` 必须为空，且检查 `lab1` 不含上述禁用符号/文件。

---

### 6.2 B 类：明确归属后续 Lab 2～4 的模块边界说明

对照《性能指标参考.md》中的通用 OS 全量指标，下表所列模块与指标均属于 AhaCore 课程体系后续 **Lab 2～Lab 4** 各自的独立设计、实现与测试规范范围，**不纳入 Lab 1（COW + MLFQ）必测范围**：

| 通用 OS 指标 / 特性 | 所依赖的核心内核机制 | 精确归属范围（AhaCore 课程规划） |
| --- | --- | --- |
| **进程阻塞/唤醒、同步原语与交互双队列** | 事件等待队列、`Blocked` 状态、阻塞式 `waitpid/waittid`、睡眠唤醒、信号量/互斥锁/条件变量 | 归属 **Lab 2（进程通信实验）** 独立测试规范（`test_ipc.py` 等），不在 Lab 1 必测范围 |
| **IPC 通信延迟与共享内存** | 阻塞式 512B 环形管道（`pipe`）与显式共享页映射（`shm_map` / `PTEFlags::SHARED`） | 归属 **Lab 2（进程通信实验）** 独立测试规范，不在 Lab 1 必测范围 |
| **文件系统 I/O 吞吐量与崩溃恢复** | 树形目录（`mkdir`/`chdir`）、LRU 块缓存淘汰、`Journal` 重做日志（WAL）及软硬链接 | 归属 **Lab 3（文件系统实验）** 独立测试规范（`test_flat_fs.py`、`test_fs.py`），不在 Lab 1 必测范围 |
| **块设备异步并发 I/O 与中断延迟** | PLIC 外部中断驱动、VirtIO 块请求排队、同块读合并与批量日志写提交 | 归属 **Lab 4（块设备 I/O 实验）** 独立测试规范（`test_io.py`），不在 Lab 1 必测范围 |

---

### 6.3 OJ 评测平台文件覆写与防作弊矩阵

为确保学生提交在 OJ 沙箱中无法篡改评测脚本、系统调用分发、物理帧计数或伪造硬件/调度数据，评测容器在编译前执行**强制只读覆写（Force Overwrite）**，严格划分只读基座与学生白名单：

| 类别 | 文件 / 目录路径 | OJ 处理策略 | 防作弊与去侵入化说明 |
| --- | --- | --- | --- |
| **只读基座（强制覆写）** | `os/src/eval/`、`os/src/mm/frame_allocator.rs`、`os/src/syscall/mod.rs`、`os/build.rs`、`Makefile`、`os/Makefile`、`UTtests/`、`user/`、`bootloader/` | **评测前强制用官方只读副本覆写** | 彻底锁死帧分配统计、410–412 分发、内核写回旁路观测、`rdinstret` 测量、构建脚本与全部测试用例，学生无法通过修改 `eval` 或 `UTtests` 伪造 `[PASS]` |
| **学生允许修改（白名单）** | `os/src/mm/memory_set.rs`、`os/src/mm/page_table.rs`、`os/src/mm/mod.rs`、`os/src/task/mlfq.rs`、`os/src/task/manager.rs`、`os/src/task/task.rs`、`os/src/task/processor.rs`、`os/src/task/mod.rs`、`os/src/trap/mod.rs`、`os/src/syscall/process.rs`、`os/src/syscall/fs.rs` | **保留学生提交版本** | 若学生不小心删除或破坏白名单文件中的 `// [AhaCore-EVAL]` 钩子，将直接导致对应 410/411/412 指标或轨迹缺失，在对应测例中按防伪断言判 FAIL |

---

## 附：V2.1 修订变更摘要

1. **三任务完善 `3A`**：`MLFQ_STAGE3.3A` 改为先让 `A`、`B` 均沉入 Q1（`A` 运行、`B` 排队），再向 Q0 注入 `C`（6ms），`C` 退出后严格验证 `A` 先于 `B` 恢复（击穿 `QueuePosition::Back`）且仅跑剩余约 10ms（击穿余额重置）。
2. **`C2B` 独立 7 页隔离**：为 `sys_get_time`、`sys_waitpid`、`410`、`sys_read` 分配 4 组互不重叠的独立匿名页区（共 7 页 `0x4000_0000..0x4000_7000`），确保每个写回入口独立触发共享页分离。
3. **修复 `[INPUT]` 串口协议**：将 `qemu.py` 应答 `[INPUT] <tag> key=<c>` 统一改为**仅发送单字节 `<c>`（严禁附带 `\r` 或 `\n`）**，匹配 `sys_read` 的 `len==1` 语义。
4. **双轨评测与基线分离**：明确学生 OJ 模式（`grade_lab1.py --oj`）仅编译学生默认内核一次，与同机预编译官方只读基线二进制（`baseline_eager_stride.bin`、`baseline_eager_rr.bin`）比对；团队消融模式（`bench_lab1.py`）保留完整编译开关矩阵。
5. **OJ 覆写矩阵与去侵入化**：新增 6.3 节文件覆写与白名单矩阵，移除学生 `mm/memory_set.rs:copy_to_user` 内手插 `on_kwrite_cow()` 的要求，改为在只读 `os/src/syscall/mod.rs` 包装层旁路观测帧增量。
6. **QEMU TCG 指标对齐**：移除 `-icount shift=0` 建议；`MemCowStat` / `FetchBenchResult` / `GlobalSchedMetrics` 与 `A2`/`B3`/`P1`～`P4` 均优先锚定确定性 `rdinstret`（及物理帧/切换次数）为主门限，`rdcycle`/时间作为 `performance_board` 辅助展示；新增 `mcounteren` 拦截时回退 S 态读取与 5.2 节 OJ Docker 单核/95+5 分离规范。
7. **编译规范与内存预算**：补充 `#![deny(missing_docs)]` 与 `#![deny(warnings)]` 零警告全注释要求；将 `B2` 短任务收敛为 `80` 个（`period_us=10_000`）并明确 `KERNEL_HEAP_SIZE = 32 MiB` 下的僵尸 PCB+8KB 栈内存安全边界。
