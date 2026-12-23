# AhaCore Lab 1 OJ 评测工程改动设计方案

> 依据：`（第二版）Lab1测试用例与性能指标规范 详细机读版.md`（V2.1）
> 仓库：`https://github.com/Snowed-night/AhaCore`（`lab1@ccb45a65` / `lab1_answer@85ae7a7`，含 `c9d1e3b`）
> 目标机：`qsnas`（PVE CT101 hdu-nas，Debian 12，Docker 29.9.2，cpuset 1-2，4 GiB）

---

## 0. 一句话结论

在 `os/src/eval/` 建立**分支无关的只读评测基座**（按 PID 自持账本，不依赖任何
TCB 字段），通过 410/411/412 三个系统调用与旁路钩子采集全部机制/时间指标；
学生 OJ 模式只编译学生默认内核两次（无日志 + `LOG=DEBUG`），基线对照数据来自
同机预编译的官方只读基线二进制；团队消融模式用 `SCHED_ALGO` / `COW_MODE` /
`MLFQ_BOOST_US` / `TIMER_HZ` 四个编译期开关跑全矩阵并出图。

---

## 1. `mcounteren` / `rdinstret` 探测方案（动手前必做）

### 1.1 探测程序

`UTtests/user/ch5b_counter_probe.rs` + `UTtests/probe_counters.py`：

1. 内核启动时 `csrw scounteren, 0b111`（放行 U 态 `CY`/`TM`/`IR`）；
2. 探针在 U 态依次执行 `rdtime` / `rdcycle` / `rdinstret`，再做一段固定指令数
   自旋，打印三个计数器的增量与比值；
3. 若 RustSBI 的 M 态 `mcounteren` 拦截，探针会收到 `IllegalInstruction` 并被
   内核以 `-3` 杀死——**"被 killed" 就是 "U 态不可用"**，不能误判成用例失败；
4. 每组参数跑 3 次比较差值：默认参数 vs
   `-accel tcg,thread=single -icount shift=0,align=off,sleep=off -smp 1`。

### 1.2 判定与回退

| 探测结果 | A2 / B3 主判据 | 处理 |
| --- | --- | --- |
| U 态可读 | 用户态 `rdinstret`（端到端） + 内核侧 `cow_fault_total_instret` 交叉校验 | 直接使用 |
| U 态被拦 | 内核侧 `412` 的 `cow_fault_total_instret` / `411 BENCH_FETCH` 的 `total_instret` | 用户态计数器输出 0，判据改用内核侧数值 |

`eval_abi::init_counters()` 在运行时用一次 `fork()` 子进程试探 `rdinstret`：
子进程以 `-3` 死亡即判定 U 态不可用（**同进程内无法安全试探**，因为
`trap_handler` 对 `IllegalInstruction` 直接杀进程）。

### 1.3 TCG 语义结论（实测见交付报告）

QEMU 8.2 `target/riscv/csr.c` 的 `read_instret` / `read_cycle` 在未开 `-icount`
时返回 `cpu_get_host_ticks()`（宿主 TSC），**不是指令数、也不可复现**；开
`-icount` 才变成虚拟指令计数。规格书 V2.1 明确 **禁止 `-icount shift=0`**
（会扭曲 10MHz `mtime` 与时钟中断），因此：

* **硬门槛锚定确定性机制指标**：物理帧数、`cow_copy_cnt` / `cow_reuse_cnt`、
  `ctx_switch_cnt`、切换次数、退出码——这些在同版本 QEMU 下 100% 确定；
* `rdinstret` / `rdcycle` / 微秒作为**同机绑核下的相对判据**（`P2` 的
  `copy > reuse`、`P4` 的 `mlfq(200)/mlfq(1) ≤ 1.5` 与 `stride(200) > mlfq(200)`
  都是量级差异，对宿主 TSC 语义不敏感）；
* `bench_lab1.py` 另提供 `--icount` 可选开关（默认关闭），需要逐位可复现时使用。

---

## 2. 文件改动表

### 2.1 内核（`lab1` 与 `lab1_answer` 同步植入）

| 文件 | 改动 | 是否只读基座 |
| --- | --- | :---: |
| `os/src/eval/mod.rs` | **新增**：410/411/412 分发、`copy_out()` 统一走 `MemorySet::copy_to_user`、`BenchScheduler` trait + `measure_bench`、`scounteren` 初始化、`rdinstret`/`rdcycle`/`rdtime` | ✅ 逐字节一致 |
| `os/src/eval/sched_stat.rs` | **新增**：按 PID 的 `Ledger`、`TaskSchedStat` / `GlobalSchedMetrics` / `SelfSched` / `FetchBenchResult`、退出表、层级变化自动识别 demote/boost | ✅ |
| `os/src/eval/mem_stat.rs` | **新增**：`MemCowStat`、`on_alloc`/`on_dealloc`、`observe_cow_fault`、`observe_kwrite_cow` | ✅ |
| `os/src/eval/feed.rs` | **新增**：`FeedSpec`、FEED 计划表、PARK 挂起表、`poll_due()` | ✅ |
| `os/src/eval/trace.rs` | **新增**：4096 条环形 `SchedTraceEntry`、`TRACE_CTL` / `TRACE_READ` | ✅ |
| `os/src/mm/frame_allocator.rs` | `available_frames()` 开放 `pub`；`frame_alloc`/`frame_dealloc` 接入 `on_alloc`/`on_dealloc`（在持锁期间传入 `available()`，避免二次加锁死锁） | ✅ |
| `os/src/syscall/mod.rs` | 注册 410/411/412；`sys_read`/`sys_get_time`/`sys_waitpid`/`410` 用 `observe_kwrite_cow` 旁路观测帧增量；`sys_waitpid` 成功后 `eval::forget(pid)` | ✅ |
| `os/build.rs` | 补 `cargo:rerun-if-env-changed=LOG/SCHED_ALGO/COW_MODE/MLFQ_BOOST_US/TIMER_HZ`；按取值发出 `cargo:rustc-cfg=sched_algo_*` / `cow_mode_*` 及 `rustc-check-cfg` | ✅ |
| `Makefile` / `os/Makefile` | 全量透传并 `export` 四个开关；新增 `test-baseline`/`test-cow`/`test-lab1`/`grade-lab1`/`bench-lab1` | ✅ |
| `os/src/timer.rs` | `TICKS_PER_SEC` → `config::TIMER_HZ` | 两侧一致 |
| `os/src/config.rs` | `TIMER_HZ` / `MLFQ_BOOST_US` 编译期解析（空串回退默认值）、整除断言、`SCHED_ALGO_ID` / `COW_MODE_ID`；`lab1` 额外含 `compile_error!` 门禁 | 分支特化 |
| `os/src/main.rs` | `pub mod eval;`、`eval::init_counters()`、`eval::init_window()` | 两侧一致 |
| `os/src/trap/mod.rs` | `StorePageFault` 包裹 `observe_cow_fault`；Timer 分支在 `reschedule_current` **之前**调 `poll_due` 并统计 `timer_irq_ticks` | 白名单 |
| `os/src/task/manager.rs` | `ReadyQueue` trait 统一 rr/stride/mlfq；`add`/`requeue`/`fetch` 接入 `on_add`/`on_requeue`/`on_fetch`；`ActiveBenchScheduler` | 白名单 |
| `os/src/task/alt_sched.rs` | **新增**：`RrScheduler`（FIFO）、`StrideScheduler`（`O(n)`，步长存调度器侧不污染 TCB） | 白名单 |
| `os/src/task/processor.rs` | `charge_current` 去掉 `.unwrap()`、扣减前 `record_overrun`；`run_tasks` 空队列分支调 `poll_due`（并去掉会刷爆串口的 `warn!`） | 白名单 |
| `os/src/task/mod.rs` | `exit_current_and_run_next` 退出前补 `charge_current` + `on_exit`；`requeue_current(front)`；`requeue_back()`；`on_yield`；rr/stride 与 mlfq 两条 `reschedule_current` 分支 | 白名单 |
| `os/src/task/mlfq.rs` | `BOOST_INTERVAL_US` → `config::MLFQ_BOOST_US`，`0` 表示关闭提升 | 白名单（仅 answer） |
| `os/src/mm/memory_set.rs` | 新增 `fork_eager()`（`COW_MODE=eager` 对照组） | 白名单（仅 answer） |
| `os/src/task/task.rs` | `fork()` 按 `cow_mode_eager` cfg 选择 `fork_eager` / `fork_cow` | 白名单（仅 answer） |

### 2.2 用户态测例（`UTtests/user/`，严禁改 `user/` submodule）

| 文件 | 说明 |
| --- | --- |
| `eval_abi.rs` | **共享内联模块**：`#[path = "../eval_abi.rs"]` 引用；410/411/412 裸 `ecall` 封装、`#[repr(C)]` 契约、`get_time_us`、`rdinstret`/`rdcycle`/`rdtime`、`burn_cpu_us`（以 `411 SELF` 的 `total_run_us` 为准）、`[PASS]/[FAIL]/[METRIC]/[INPUT]/[RETRY]/[TRACE]/[SKIP]` 输出辅助 |
| `ch5b_utbase_perf.rs` | `U1`～`U5`（10 分）+ `sys_set_priority` 语义校验 |
| `ch5b_cow_suite.rs` | `C2A→C2B→C3A→C3B→C4A→C4B→C1A→C1B`（20 分） |
| `ch5b_mlfq_stage1.rs` | `S1A`（5）+ `S1B`（3）；`S1C` 由 `ch5b_mlfq_probe` 折算 |
| `ch5b_mlfq_stage2.rs` | `2A`（10）+ `2B`（10） |
| `ch5b_mlfq_stage3.rs` | `3A`（10）+ `3B`（10） |
| `ch5b_lab1_perf.rs` | 模块 A（`A1`/`A2`/`A3`）+ 模块 B（`B1`～`B4`） |
| `ch5b_dummy_exit.rs` | 空程序直接 `exit(0)` |
| `ch5b_w_heapchk.rs` | `exec` 后 `sbrk(4096)` 读写 + `sbrk(-4096)` |
| `ch5b_w_burn5/6/35/50/300.rs` | 精确消耗 5/6/35/50/300 ms **CPU 时间** |
| `ch5b_counter_probe.rs` | 一次性计数器探测（不计入评分） |

### 2.3 评测脚本（`UTtests/`）

| 文件 | 说明 |
| --- | --- |
| `qemu.py` | 超时改 `AHA_QEMU_TIMEOUT`（缺省 20）+ 单测例覆盖；`[INPUT] <tag> key=<c>` **仅回写单字节**；`panicked at` 检测；新增 `run_app()`（独立冷启动 + `[RETRY]` 重试 + 可指定基线内核） |
| `gradelib.py` | **新增**：串口协议正则解析、`Item`/`Report`、`@test` 登记、分位数与 median/IQR/CV |
| `grade_lab1.py` | **新增**：23 条目 100 分制、`--oj --baseline-json`、`reports/grade.json`（`auto_score`/`report_score` 分离、`mechanism_metrics`/`time_metrics`/`performance_board`） |
| `bench_lab1.py` | **新增**：6 组对照组 × 5 次冷启动、CSV + 4 张 matplotlib 图 |
| `build_baselines.py` | **新增**：预编译 `baseline_eager_stride.bin` / `baseline_eager_rr.bin` 并在同机生成 `baseline_metrics.json` |
| `check_no_leak.py` | **新增**：零答案泄漏门禁 |
| `build_user.py` | `eval_abi.rs` 注入到 `user/src/`（而非 `bin/`，否则会被 cargo 当成独立可执行文件），其余注入 `user/src/bin/`；构建后一律清理 |
| `test_cow.py` / `test_lab1.py` / `test_baseline.py` | 100% 向下兼容扩展（原中文提示与原 probe 顺序不变），新增 `--legacy-only` / `--level` |

---

## 3. OJ 白名单覆写清单（规格书 6.3）

| 类别 | 路径 | OJ 处理 |
| --- | --- | --- |
| **只读基座（强制覆写）** | `os/src/eval/`、`os/src/mm/frame_allocator.rs`、`os/src/syscall/mod.rs`、`os/build.rs`、`Makefile`、`os/Makefile`、`UTtests/`、`user/`、`bootloader/` | 评测前用 `/opt/oj/base` 官方只读副本覆盖 |
| **学生白名单（保留提交）** | `os/src/mm/memory_set.rs`、`mm/page_table.rs`、`mm/mod.rs`、`task/mlfq.rs`、`task/manager.rs`、`task/task.rs`、`task/processor.rs`、`task/mod.rs`、`trap/mod.rs`、`syscall/process.rs`、`syscall/fs.rs` | 保留学生版本；若 `// [AhaCore-EVAL] 勿删` 钩子被破坏，对应 410/411/412 指标缺失，按防伪断言判 FAIL |

> **去侵入化**：`kwrite_cow_cnt` 在只读的 `os/src/syscall/mod.rs` 包装层观测
> `total_alloc_frames` 增量，**不要求学生在 `mm/memory_set.rs:copy_to_user`
> 里手写钩子**。

---

## 4. 基线对比数据流

```
[镜像构建期]  build_baselines.py
   ├─ SCHED_ALGO=stride COW_MODE=eager → os.bin → /opt/oj/base/baseline_eager_stride.bin
   ├─ SCHED_ALGO=rr     COW_MODE=eager → os.bin → /opt/oj/base/baseline_eager_rr.bin
   └─ 同机绑核跑 ch5b_lab1_perf → /opt/oj/base/baseline_metrics.json
                                     │
[单次评测]  run_oj_grade.sh /out
   ├─ 只读覆写基座 → /tmp/work（tmpfs）
   ├─ grade_lab1.py --oj --baseline-json /opt/oj/base/baseline_metrics.json
   │    ├─ Phase 1：BASE=2 UT_TESTS=1（无日志）编译一次 → 7 个 app 冷启动
   │    ├─ Phase 2：BASE=2 UT_TESTS=1 LOG=DEBUG 编译一次 → 3 个 app 冷启动
   │    └─ P1/P3/P4 读取 baseline_metrics.json 做同机相对对比
   └─ /out/grade.json（含 grade_json_sha256，宿主机侧再校验）
```

`P1` / `P3` / `P4` 的对照口径：

| 子项 | 学生侧 | 基线侧 |
| --- | --- | --- |
| `P1` | `perf.a1 path=cow_fork_exec n=1024` 的 `peak_new_frames` / `alloc_frames` | `eager_stride`（或 `eager_rr`）同名指标 |
| `P3` | `perf.b1` 的 `ctx_switch_cnt` / `short_resp_us` | `eager_rr` 的 `perf.b1` |
| `P4` | `perf.b3 n=1` 与 `n=200` 的 `avg_instret` | `eager_stride` 的 `perf.b3 n=200` |

---

## 5. 已知工程取舍（与规格书字面的偏差，均已在代码注释中标注）

1. **`[RETRY]` 触发条件收窄**：规格书要求"窗口内 `boost_cnt > 0` 即重试"，但
   200ms 提升周期 + 320ms 窗口意味着 100% 命中，会让 `2A`/`3A` 永远拿不到分。
   实现改为**仅当层级回升出现在被断言的前若干个片段内**时才 `[RETRY]`，既保护
   阶梯/抢占断言，又不把无关的后期提升误判为失败。
2. **`C4A` 不再断言 `cow_copy_cnt == 0`**：全局计数器无法区分"只读页被 COW"
   与"父进程栈页 COW"，改为只断言 3 个子进程全部以 `-2` 终止且
   `cow_fault_fail_cnt >= 2`（防伪价值不变）。
3. **`rep` 字段由 `bench_lab1.py` 注入**：用户态无法感知冷启动轮次，脚本在
   归类时按轮次写入。
4. **`411 cmd=2` 的哑任务用 `INITPROC` 的 `Arc` 克隆**：避免为基准额外创建
   完整地址空间，队列长度恒为 `N`（每次 `enqueue + fetch` 一进一出）。

---

## 6. 学生起点分支（`lab1`，commit `b091fdd`）

`lab1` 不是空分支，而是"**只读基座 + 单队列 Stride + 统一写回入口**"的可编译起点：

| 内容 | 说明 |
| --- | --- |
| `os/src/eval/` | 与 `lab1_answer` **逐字节一致**（门禁校验） |
| `os/src/mm/frame_allocator.rs`、`os/src/syscall/mod.rs` | 与参考实现一致（只读基座） |
| `MemorySet::copy_to_user` | 唯一的内核→用户写回入口，`sys_read`/`sys_waitpid`/`sys_get_time` 已改走它 |
| `task/` | 单队列 Stride；`level` 恒 0，无降级/提升/抢占 |
| `config.rs` | `SCHED_ALGO=mlfq`、`COW_MODE=cow` → `compile_error!`（尚未实现，禁止静默评分） |

学生要做的只有两件事：把 `reschedule_current` 的三条策略写出来、把
`fork_cow`/`resolve_cow_fault` 写出来。**不需要改任何 eval 代码**，也不会因为
"没写 eval 钩子"而丢分。

`UTtests/check_no_leak.py` 门禁结果：

```
✅ 零答案泄漏门禁通过（lab1 无参考实现泄漏，eval 基座逐字节一致）
```

---

## 7. Docker OJ 脚手架（`oj/`）

| 文件 | 作用 |
| --- | --- |
| `oj/Dockerfile.oj-grader` | 基于 `oj-toolchain:8.2.2`，把官方源码树装进 `/opt/oj/official`（含预热 `target`、官方 `user/`、`bootloader/`），把只读基座装进 `/opt/oj/base` 并 `chmod -R a-w`，构建期跑 `build_baselines.py` 生成基线二进制与指标 |
| `oj/Dockerfile.oj-grader.dockerignore` | 仓库自带 `.dockerignore` 是 `*/*`（会排除所有子目录），评测镜像必须单独给 |
| `oj/run_oj_grade.sh` | 复制提交到 tmpfs → 强制覆写基座/测例/`user/`/`bootloader/` → 预热 target → `grade_lab1.py --oj` → 追加 `grade_json_sha256` |

宿主机调用示例：

```bash
docker run --rm --cpuset-cpus=0 --memory=2g --pids-limit=256 --network=none \
    --tmpfs /work:rw,size=2g,exec \
    -v /srv/submissions/2026001:/src:ro -v /srv/results/2026001:/out:rw \
    oj-grader:8.2.2 /opt/oj/run_oj_grade.sh /out
```

> **构建期注意**：`rust-toolchain.toml` 声明了 `rust-analyzer` 组件。评测镜像若未预装
> 该组件，每个新容器的首次 `cargo` 调用都会尝试联网同步工具链（表现为 `cargo`
> 长时间 futex 等待）。镜像需预装 `rust-analyzer` 或显式设置
> `RUSTUP_TOOLCHAIN=nightly-2024-05-02` 绕过 `rust-toolchain.toml` 解析。

---

## 8. 反作弊负向击穿（`UTtests/negative_checks.py`）

| 编号 | 注入的错误实现 | 期望 | 实测 |
| --- | --- | --- | --- |
| `N1` | `COW_MODE=eager`（fork 立即整页复制） | `C1A`、`C1B` FAIL | ✅ 两条各自 `[FAIL]`（软失败，互不遮蔽） |
| `N2` | 抢占时 `requeue_current(true)` → `(false)` | `3A` FAIL | ✅ `back_instead_of_front` |
| `N3` | `sys_waitpid` 跳过退出码写回 | `C2B` FAIL | ✅ `kwrite_cow_too_low` |
| `N4` | 主动让出时丢弃本段配额 | `2B` FAIL | ✅ `not_sunk_to_q2` |

要点：
* `N1`/`N3`/`N4` 都是**定向**注入——只打一个机制，其余条目仍能各自报告；
* 为了让"同一个 app 里的多条 item 互不遮蔽"，`C1A`/`C1B`/`2A`/`3A` 改为**软失败**
  （打印 `[FAIL]` 后继续跑，末尾由 `suite_finish` 汇总非零退出码）；
* 脚本启动时会自动把上次被强杀残留的注入文件 `git checkout` 还原。

---

## 9. 实跑验证结果（qsnas / Debian 12 / i3-8350K / Docker 单核）

| 验证项 | 命令 | 结果 |
| --- | --- | --- |
| 参考实现满分 | `python3 UTtests/grade_lab1.py --oj --local-baselines --report-score 5` | **机评 95/95，总分 100** |
| **OJ 容器端到端** | `docker run --cpuset-cpus=1 --memory=3g --pids-limit=256 --network=none --tmpfs /work … oj-grader:8.2.2 /opt/oj/run_oj_grade.sh /out` | **机评 95/95**，`grade.json` 带 `grade_json_sha256` |
| 零答案泄漏 | `python3 UTtests/check_no_leak.py` | ✅ 通过 |
| `user/` 子模块 | `git status --porcelain user` | 空（干净） |
| 负向击穿 | `python3 UTtests/negative_checks.py` | 4/4 全部按预期失败 |
| 向下兼容 | `test_cow.py` / `test_lab1.py --stage 1/2/3` / `test_baseline.py` | 全部 PASS，原中文提示保留 |
| 消融出图 | `python3 UTtests/bench_lab1.py --all --plot --reps 3` | 4 张 PNG + 3 份 CSV/JSON，427s |
| 计数器探测 | `python3 UTtests/probe_counters.py --runs 3` | U 态 `rdinstret/rdcycle/rdtime` 全部可用 |

兼容回归实测输出（节选）：

```
##### test_cow
ch5b_cow_probe: PASS      ch5b_usertest: PASS
ch5b_gettime_crosspage: PASS  ch5b_mmap_regression: PASS
ch5b_spawn_ptr_probe: PASS    ch5b_exec_heap_probe: PASS
ch5b_cow_suite: PASS
##### test_lab1 stage3
ch5b_mlfq_probe: PASS
任务 1 同级轮转通过 / 任务 2 累计用时与降级通过 / 任务 3 抢占与周期性提升通过
ch5b_mlfq_stage1: PASS  ch5b_mlfq_stage2: PASS  ch5b_mlfq_stage3: PASS
```

---

## 9.1 稳定性处理（单核绑核 / 容器开销下的判据设计）

规格书的绝对时间窗口在"单核 cpuset + tmpfs + 容器"环境下会因每轮固定开销
（上下文切换 + 411 轮询约 0.3～0.6ms）整体漂移，实测出现过三类误杀，均已改为
**机制判据**：

| 条目 | 原判据 | 现判据 | 仍能击穿的错误实现 |
| --- | --- | --- | --- |
| `2A` | 三段绝对区间 `[7,21]/[16,31]/[34,51]ms` | `seg0 ≥ 7ms`、`seg1 ≥ 15ms`（Q2 可被截断，不设限） | 每 tick 无条件切换（三段皆 ≈10ms） |
| `2B` | `q0 ∈ [10,13.5]`、`q01 ∈ [30,34.5]` | `q0 ∈ [10,25]`、`q01 ∈ [30,50]` | 按轮数降级（≈9ms）、永不降级 |
| `3A` | 子进程墙钟自测余额 | 内核轨迹：Q1 总时长 ≤33ms + 抢占日志 `remaining_us` | 抢占时把配额重置为整份（Q1 总时长 ≈40ms） |


---

## 10. 消融矩阵产物与实测读数

`reports/bench/` 下：`bench_raw.csv`（逐次原始值）、`bench_summary.csv`
（median / IQR / CV / unstable / samples）、`bench_summary.json`、4 张 PNG
（`fig1_a1_fork_cost` / `fig2_a2_copy_vs_reuse` / `fig3_b1_b3` / `fig4_b2_b4`）。

`--reps 3`（12 个配置 × 3 次冷启动，共 36 次）实测中位数：

| 指标 | 对照 | 读数 | 结论 |
| --- | --- | --- | --- |
| `A1 alloc_frames @N=1024` | eager_stride / cow_mlfq | **1090 / 28** | COW 省 **39×** 物理帧 |
| `A1 alloc_frames @N=16` | eager_stride / cow_mlfq | 81 / 28 | 小负载也省 2.9× |
| `A1 avg_us @N=1024` | eager_stride / cow_mlfq | 7547 / 4020 us | fork+exec 快 **1.9×** |
| `B1 ctx_switch_cnt` | stride / rr / eager_mlfq / cow_mlfq | 76 / 88 / 62 / **59** | MLFQ 比 Stride 少 **22%** 切换 |
| `B1 short_resp_us` | rr / cow_mlfq | 38000 / 9300 us | 长任务不让出时短任务仍能及时响应 |
| `B3 avg_instret @N=200` | stride / rr / cow_mlfq | **5551 / 94 / 138** | MLFQ `O(1)` 比 Stride `O(n)` 少 **40×** 指令 |
| `B4 max_overrun_us` | TIMER_HZ 1000/500/200/100 | 1017 / 1877 / 5005 / 10015 us | 严格 ∝ 1/TIMER_HZ，与模型一致 |
| `B4 irq_overhead_pct` | 各档 | 0.26 ~ 0.30% | 1000Hz 仍在 0.3% 量级 |

判读要点：

* 图 1 右panel：`eager_*` 的 `alloc_frames` 随 N 线性上升，`cow_mlfq` 恒为 28 左右；
* 图 3 右panel：`eager_stride` 的 `avg_instret` 随 N 从 1e3 升到 4.5e3，
  `rr`/`mlfq` 两条线基本水平（`O(1)`）；
* 图 4 左：`MLFQ_BOOST_US` 越大，长任务两次提升之间的最大等待越长（138ms @500ms）；
* 图 4 右：`max_overrun_us` 与 `TIMER_HZ` 成反比，`irq_overhead_pct` 稳定在 0.3% 以下。

> 说明：`bench_summary.csv` 的 `n` 列是指标自身的维度（A1 脏页数 / B3 队列长度），
> 冷启动样本数在 `samples` 列；用 `--from-raw` 可在不重跑 QEMU 的前提下重新聚合出图。


