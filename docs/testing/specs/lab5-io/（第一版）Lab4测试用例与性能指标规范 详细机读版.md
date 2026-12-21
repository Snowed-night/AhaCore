> **V3 双轨 100 分体系同步说明（2026-12-21）**：本实验现顺延为 **Lab 5 · 块设备 I/O（`lab5`/`lab5_answer`，新版入口 `UTtests/grade_lab5.py`，转发兼容 `grade_lab4.py`）**。必做机评 `100` 分（`R1~R3 15` + `I1A 9/I1B 10/I1C 9` + `I2A 10/I2B 9/I2C 9` + `I3A 10/I3B 10/I3C 9`），性能独立 `100` 分线性榜（5×20），报告由平台一键生成下载。
> 下文历史版本正文与实跑记录保持原样归档，最新权威权重以平台 `labs/*.json` 及各指导书第五节为准。


# Lab 4 块设备 I/O 测试用例与性能指标规范（详细机读版）

## 1 范围与计分

源码基准为 `lab4@fff7aef7` 和 `lab4_answer@a02421ce`，写后读回归对照 `79ea433`。本文规定验收条件。实测结果由评分 JSON 和工程报告提供。

| 评分组 | 子项和分值 | 小计 |
| --- | --- | ---: |
| `LAB4_REG` | R1 COW/MLFQ 5，R2 阻塞管道及共享内存 5，R3 目录/WAL 5 | 15 |
| `IO_STAGE1` | I1A 外部中断 8，I1B 描述符流控 10，I1C 交错读写 8 | 26 |
| `IO_STAGE2` | I2A 同块合并 10，I2B 错误唤醒 8，I2C 写后读 9 | 27 |
| `IO_STAGE3` | I3A 批量通知 10，I3B 批内失败回收 9，I3C 混合持久化 8 | 27 |
| `REPORT` | 人工评阅 | 5 |
| **必做合计** | 12 个必做机评子项 95 分，报告 5 分 | **100** |
| `LAB4_PERF`（附加题） | P0 指标完整 2，P1 通知减少 2，P2 在途深度 2，P3 读合并 2，P4 混合负载 2 | **+10** |

> 附加题 `LAB4_PERF` 不占必做总分，达成后加分，最终总分不超过 100 分。

子项独立计分。起点已有逐块阻塞与真实设备中断，允许通过 I1A 和已有文件操作。I1B、I2A、I3A 分别检验起点缺少的批量并发、同块合并与通知合并。

## 2 运行与数据

| 层次 | 约定 |
| --- | --- |
| 主机 | qsnas SSD `/opt/oj` 构建。单容器绑定 CPU 1，内存及内存加 swap 总量均为 2 GiB，256 PIDs，断网，挂载可执行的 2 GiB tmpfs `/work` |
| 客机 | QEMU 8.2.2 单 hart，VirtIO MMIO legacy，512 B 块。子项独立启动。同盘重启沿用第一次写盘的 raw 镜像 |
| 夹具 | 可信工具建空盘和固定母盘，宿主解析 inode 指针校对目标物理块、日志头和槽区，记录镜像 SHA-256 |
| 输入 | shell 接收完整程序名。`[INPUT] LAB2_CASE key=0` 选择单字节子项，`[INPUT] LAB3_SEED key=0` 收固定 8 字节十六进制种子或物理扇区 |
| 计时 | 用 `get_time` 微秒或 `rdtime` ticks。吞吐及平均批量用整数定点数，用户态禁用浮点。设备事实用于判分，耗时用于展示 |
| 结果 | 保留串口、退出和主机输出。夹具、基线或观测设施失效记 `infra_error`。超时、崩溃或判据失败保留原因并继续其他子项 |

测量准备与受测窗口分开，以 `case`、`rep` 区分。串口采用 `[PASS] SUITE.ID`、`[FAIL] SUITE.ID reason=code`、`[METRIC] case=suite.id key=value ...`。最终结果由宿主结合正常退出、指标和轨迹独立裁决。

## 3 只读夹层和 415 ABI

唯一白名单为 `os/src/disk.rs`。复制镜像内官方树后叠加这一普通文件，检查文件及父路径中的符号链接。其余源码、构建、用户测试和固件来自官方树。两分支采用同一受保护的 easy-fs 代码。

上层在 `os/src/fs/durable.rs` 用 `BlockIo` 委托统计逻辑读块、写块、批次及 flush。下层在 `VirtIOBlk::{publish,notify,pop_used,available_descriptors}` 和 `BlockRequest::result` 统计实际发布、门铃、完成及状态。两分支同步纯字段 getter `write_sector()`。物理请求以 token 与队列世代关联。trap 与调度器空闲路径共用 PLIC 观测。以可信任务状态核对设备等待者的真实阻塞和唤醒。

### 3.1 参数与结构

`a7=415, a0=cmd, a1=arg1, a2=arg2, a3=a4=0`。410–414 沿用，416–429 预留。READ 地址可写、8 B 对齐并完整覆盖结构。成功返回 0，非法参数和未授权设置返回 -1。

| cmd | 命令 | arg1 | arg2 | 行为 |
| ---: | --- | --- | --- | --- |
| 0 | READ | `IoDriverMetrics*` | 0 | 读窗口 |
| 1 | RESET | 0 | 0 | 排空后清计数和峰值，保留描述符余量及构建标签 |
| 2 | SET_TEST_HOOK | 1 | 扇区 | `hold_read_sector(sector)`，一次性延后匹配读的实际通知 |
| 2 | SET_TEST_HOOK | 2 | 扇区 | `fail_next_read(sector)`，匹配读回收后注入一次设备错误 |
| 2 | SET_TEST_HOOK | 3 | 从 1 起的序号 | `fail_batch_write_nth(n)`，下一上层写批第 n 个成功发布的写 |

`IoDriverMetrics` 采用 `#[repr(C)]`，顺序如下，19 个 `u64` 共 152 B。

```text
logical_read_blocks logical_write_blocks logical_write_batches logical_flushes
virtio_read_publishes virtio_write_publishes virtio_flush_publishes
virtio_notify_cnt virtio_completed_cnt virtio_error_cnt
virtio_max_in_flight virtio_max_batch_per_notify
virtio_desc_backpressure_cnt virtio_free_desc_now
ext_irq_cnt ext_irq_ticks io_block_cnt io_wakeup_cnt io_mode
```

门铃按实际 MMIO 写计数，批量为相邻门铃之间成功发布数，在途数为已发布减已回收。背压须核对活跃批次、描述符不足、完成回收和续发。模式 0/1/2 对应 A/B/C 构建标签，得分使用真实设备事件。

### 3.2 门控与轨迹

固定测试 ELF 在中断启用后设置一次性门控。驱动借用内只登记延迟门铃，在第二个读者进入同一上层块并获得一次运行机会后，或到达下次时钟检查时，从锁外写实际 MMIO。故障只改变匹配请求回收后的结果，保留正常下发及描述符回收。

I2C 在事务让出边界暂停已准备事务的写线程。旧读取得设备提供的 17 后，可信调度边界延迟旧读者领取结果，写线程提交并刷盘。新读进入测量窗后释放旧读。门控在驱动借用外执行，设退出兜底。N4 回退 `79ea433` 的完整读登记生命周期，使已完成但尚未领取的读登记仍可被错误复用。

轨迹采用 `[TRACE] case=... seq=... event=... pid=... tid=... call=...`。设备事件关联 `kind=read|write|flush sector token free in_flight`，门铃记录 `requests`，完成结果记录 `ok=0|1`。记录 `publish notify complete result backpressure block wake irq hook` 并报告丢失和溢出。



## 4 前向回归（15 分）

| 子项 | 执行与通过条件 | 主要击穿点 |
| --- | --- | --- |
| R1 | 冷启动旧 COW 与 MLFQ 探针，确认 `COW_TEST PASS`、`MLFQ_TEST PASS`。运行继承的 1024 页专项，分配增量 ≤64、目标单次写恰得 1 次 COW fault/copy 和 1 新帧，父端不变。再核对两个线程的 Q0→Q1→Q2 扣账与唤醒轨迹 | 全量急切复制、坏页隔离、线程调度账本丢失 |
| R2 | 运行 `ch5b_ipc_probe`，共享页数据双向可见，私有页保持隔离，关闭管道后返回 EOF。额外构造空读等待，20 ms 窗内读者有阻塞、零额外派发及 yield，成功唤醒并收到控制字节 | 用忙等替代等待、虚假共享映射、端点回收失败 |
| R3 | 按 `ch5b_fs_write`、`ch5b_fs_read` 在同盘两次启动，检查多级目录及完整读回。离线执行必做主机目标 `stage1_directory`、`lab3_cache`、`journal_recovery`、`lab3_perf`，核对 WAL 四阶段、故障恢复与栅栏 | 中断初始化或批量重构后破坏挂载、目录、flush、重放 |

输出 `LAB4_REG.R1/R2/R3`，保留旧标记与各子项的 COW、进程等待、主机测试数和重启结果。

## 5 第 1 关（26 分）

### I1A 外部中断与真实等待（8 分）

`ch5b_io_stage1.rs` 在空队列上准备一个已打开冷文件。以独立的读、预分配文件覆写窗口核对返回长度及内容。逐窗口比较 415 快照及物理时间顺序 `publish→block→irq/complete→wake→return`。要求 `ext_irq_cnt>=1`、`io_block_cnt>=1`，真实完成使读写者继续。受测等待者在阻塞和唤醒之间没有额外派发或主动让出，结尾余 16 描述符。输出 `io_stage1.i1a`。失败采用 `polling_wait`、`missing_irq` 或首个数据错误。

### I1B 16 描述符与续发（10 分）

预分配连续逻辑八块的文件并在窗内调用一次 4096 B 写入。用盘图识别首次多块 WAL 批，要求至少 8 个块进入 `write_blocks`。用真实发布和回收逐 token 对账。空队列内须有前 5 个普通写发布且未回收，空位为 1。后继写在用队列回收后按上层批顺序发布。整窗 `virtio_max_in_flight>=5`、背压大于 0、已发布数等于已回收数、`virtio_free_desc_now=16`。输出 `io_stage1.i1b`。Mode A 式逐块等待触发 `descriptor_depth`，重复 token、顺序错误和结束余量失配分别记录。

### I1C 交错读写和重启（8 分）

至少两个工作线程以独立打开文件对象开展请求，窗内有两条写路径和读回路径。各文件覆盖多块，字节按文件编号、偏移和相同种子生成，逐块校验返回与全量内容。宿主核对提交、回收、不同线程或逻辑调用的请求以及两次启动的状态。写启动全部工作者正常回收后关闭 QEMU，新启动以相同镜像检查存量文件、EOF 和逐字节一致。输出 `io_stage1.i1c phase=write|restart_read`。并发数据错位、请求丢失、跨重启丢写各自触发失败。

## 6 第 2 关（27 分）

### I2A 同块读合并（10 分）

以 `ch5b_io_stage2.rs` 在挂载完成后打开不同 FD，避免共用游标锁。保持首目标数据块冷态，读取 512 B 并通过一次性通知门控令两个读者的真实地面请求重叠。宿主用盘图只选择目标扇区，查到不同线程的至少两次上层读、恰一次下层读发布和回收、两次完整返回和数据匹配。元数据与预读取其他块可单列。输出 `io_stage2.i2a readers=2 logical_read_blocks=2 virtio_read_publishes=1 data_ok=1`，未合并记 `not_coalesced`。

### I2B 同块读出错和恢复（8 分）

从同样母盘冷启动，给相同扇区同时设置通知延时和一次读错误。至少两个独立文件游标的调用均正常退出、在无成功前缀时各返回 -1。虚拟盘一次真实读提交、一条有效失败状态、两个等待者唤醒，全部描述符归还。故障消费后以新 FD 再发读，设备真正重读目标并返回完整原始内容。输出 `io_stage2.i2b failed_readers=2 errors=1 retry_ok=1`，默认判因 `read_error_fanout`。兼容脚本仍保留 `ch5b_fs_fault` 对查找路径的原检查。

### I2C 写后读（9 分）

用 `ch5b_fs_read_after_write` 的两线程顺序及可信锁外门控复现 `79ea433`。写者准备覆盖但暂不提交，此时用至少 24 个独立数据块挤出 16 槽文件系统缓存。旧读取得目标的 512 字节值 17 并暂缓领取。放行写者，等待写 34 和 flush 返回，再用清洗流挤掉目标的缓存，并以新 FD 读取。逐字节要求新值 34，可信轨迹要有旧读实际完成、写实际提交、刷新后读重新发布。最后回收旧读者。旧读本身可按文件系统快照重试到新版。输出 `io_stage2.i2c observed=34 expected=34`。错误记 `stale_after_write`。热缓存命中和旧读已被消费的运行不构成该竞态证据。

## 7 第 3 关（27 分）

### I3A 批量写入、通知与刷盘边界（10 分）

`ch5b_io_stage3.rs` 在相同预分配镜像独立测量 32 KiB 或 64 KiB 跨块覆写。比较官方 Mode A 预编译内核与受测默认内核。每次 4096 B 写，全部数据新内容按种子计算。比较物理写发布数、实际 flush 数及轨迹中日志槽→提交头→原位数据→清头的 flush 顺序。要求物理写量、事务及 flush 数与 A 相同，通知数较 A 至少减少 25%，且 `virtio_max_batch_per_notify>=4`。结束后全部描述符归还并重启逐字节读取。输出 `io_stage3.i3a`，逐项通知判 `notify_not_batched`，flush 错误单独判。

### I3B 批内失败后回收（9 分）

从干净预分配镜像触发一个至少 8 块的第一阶段日志批。设第 2 项完成返回设备错误。记录真实下发项及唯一失败结果。错误被驱动看到时已发布的任务全部回收，未发布的同批任务停止下发，且回收后相关上层写报告 -1，描述符恢复到 16。验证新请求仍可正常读写、重启读回可用。第一阶段失败尚未提交日志，因此该观察不依赖恢复不确定状态后的写入。输出 `io_stage3.i3b injected=1 free_desc_end=16 abort_ok=1 followup_ok=1`。继续发表取消的请求或未耗尽真实完成项判 `batch_cleanup`。

### I3C 混合持久化（8 分）

以独立打开文件协调两条重叠的冷读和另一条多块 WAL 写。使用实际硬件队列而非串行模拟。验证冷读合并的目标扇区、混合窗口设备队列、WAL 保留 flush 及全部线程返回。关机后挂载同盘，原只读文件和改写大文件分别逐字节比对，校验 EOF。输出 `io_stage3.i3c phase=write|restart_read`。缺少合并或批量设备证据、重启失败单独记原因。



## 8 性能附加题（+10 分，封顶 100）与报告（5 分）

运行 `ch5b_lab4_perf.rs`，与第 3 关共享批量写窗口，与第 2 关共享同块读窗口。每个样本记录配置、核绑定、种子或扇区、镜像与内核哈希、退出、校验状态和墙钟环境。计数使用整数。可计算 `avg_batch_x100=100*published/notifies`、`irq_pct_x100=10000*ext_irq_ticks/window_ticks`，分母为零时标记不可用。

| 场景 | 执行方式 | 原始字段和图 |
| --- | --- | --- |
| A 写入 | Mode A 逐块等待、B 多项在途逐项通知、C 多项在途合并通知。从同一预分配母盘覆盖 32 或 64 KiB，完成后重启读回 | 发布和完成数、flush、门铃、最大在途、平均每次通知请求数、中断计数、总微秒与 MiB/s 定点值，`fig1_io_modes.png` |
| B 同块读取 | K=1、2、4，用独立 FD 同时读同一冷文件块。保留首读、末个读者进入、通知与回收的证据。基线来自官方起点，参考关闭合并的等负载变体用于团队对照 | 热点逻辑读数、物理目标读发布数、K、全量数据、耗时，`fig2_read_coalesce.png` |
| C 混合负载 | 受测 I/O 工作与后台计算线程同时执行，计算线程在 I/O 时间窗内报告进展。与相同数据及工作量的 A/B/C 对照 | 读写数据、计算进展次数、最大在途、描述符背压、IRQ ticks 占窗口 ticks 的百分比，`fig3_mixed_io.png` |

| 项 | 通过条件 |
| --- | --- |
| P0 | A 写/重启、K 三档和 C 的有效状态及适用计数齐全。完整读写的数据正确，输出唯一主键，无缺字段或混用单位 |
| P1 | A 的物理工作量、flush、重启一致，默认内核通知数不超过官方 A 的 75%，并有合并门铃 |
| P2 | 同一 A 窗口最大在途至少 4，发布/回收配平且结束空位 16 |
| P3 | K=4 的同块冷读保持正确，目标扇区物理发布数比无合并基线减少至少 50% |
| P4 | C 的读写逐字节验证和工作线程退出通过，后台计算在 I/O 窗内确实推进，IRQ 时钟比例与端点计数可核验 |

输出 `[METRIC] case=lab4_perf.a mode=C bytes=32768 virtio_max_batch_per_notify=5 ...` 等结构化字段。报告 `reports/lab4.md` 或 `.pdf` 占 5 分，要求三图及复现配置 2 分，`79ea433` 写后读时序 1 分，思考题 1 分，代码统计和诚信声明 1 分。

## 9 官方基线、团队消融和评分出口

`build_baselines_lab4.py` 仅从官方学生起点加共同基座预编 `baseline_lab4_mode_a.bin`。同核采 A 和 B 负载的可用基线，记录安全的源码提交、镜像哈希、环境签名、样本字段和基线二进制哈希。学生评分只比对冻结的基线。`grade_lab4.py --oj --baseline-json PATH` 以学生默认配置运行，答题模式不取自提交环境变量。

`bench_lab4.py --all --plot --reps 3` 以 A/B/C 寄存组态各做三轮，于相同 raw 母盘运行，保存原始 CSV、汇总 CSV/JSON、运行清单和三张图。原表主键含场景、配置、线程数及轮次。汇总记录有效数量、中位数和 IQR，区分失败与不适用。耗时波动用于报告。`--from-raw` 读取原表重算和重绘，无需重新编译或启动 QEMU。

`grade.json` 至少包含 `auto_score`、`auto_max=95`（必做机评）、`perf_bonus_score`、`perf_bonus_max=10`（性能附加题 5×2，加分后封顶 100）、`report_score=null`、`report_max=5`、`items`、`env`、`baseline_id` 与提交标识。每项含 `id,status,score,max_score,reason,metrics`。对除 `grade_json_sha256` 外以键排序、无空白分隔的 UTF-8 JSON 求 SHA-256。设施失效时保留独立结果并标记无法形成完整总分。

## 10 消融负例与发布门禁

| 变体 | 改动 | 首要失败 |
| --- | --- | --- |
| N1 | 退回 Mode A 逐块等待 | I1B `descriptor_depth` |
| N2 | 退回 Mode B 逐项通知 | I3A `notify_not_batched` |
| N3 | 取消同块读共享完成状态 | I2A `not_coalesced` |
| N4 | 回退 `79ea433` 的读登记生命周期 | I2C `stale_after_write` |
| N5 | 批内失败仍下发同组未发布项，或提前返回且尚未收完在途项 | I3B `batch_cleanup` |

`negative_checks_lab4.py` 为变体保存隔离的改动和轨迹。观察从未经修改参考对照开始，逐项检查上述具体机制失败。编译异常或挂死不能代替定向命中。同套件未受影响子项照常运行。

`check_no_leak_lab4.py` 核对两分支 `os/src/eval/` 及各只读层逐字节一致、起点生产驱动无参考排队和同块合并实现、受保护文件无法通过白名单覆盖。起点 A 构建成功，`UTCORE_IO_MODE=B|C` 命中明确的 `compile_error!`。参考 A/B/C 都可构建，`user/` 干净。

兼容入口 `test_io.py --legacy-only` 保留 A/B/C 与旧写盘、同块读、错误唤醒及写后读四个检查。`test_io.py --stage 1|2|3` 单独汇总对应关卡分数（分别为 26/27/27 分）。发布镜像 `oj-grader-lab4:8.2.2` 继承 `oj-toolchain:8.2.2`，四个 crate 在构建期按锁文件预取，包含 RustSBI 与可信预编基线。发布检查还包括参考 95/95、起点实际出分、三轮消融与重绘、报告/成绩/图表归档。

来源：[Lab 4 实验指导书](../../指导书代码块/Lab4-块设备IO实验指导书.md) · [源码与测试参考快照](参考资料/Lab4源码参考（lab4_vs_lab4_answer）.md) · [Lab 3 OJ 实机报告](../Lab3-文件系统/Lab3-OJ评测工程改动设计方案.md) · [实机环境简报](../通用参考/OJ-GRADER-ENV-BRIEF.md)

