> **V3 双轨 100 分体系同步说明（2026-12-21）**：本实验现顺延为 **Lab 4 · 文件系统（`lab4`/`lab4_answer`，新版入口 `UTtests/grade_lab4.py`，转发兼容 `grade_lab3.py`）**。必做机评 `100` 分（`R1~R3 15` + `D1A 8/D1B 7/D1C 7/D1D 6` + `L2A 10/L2B 9/L2C 8` + `J3A 10/J3B 7/J3C 7/J3D 6`），选做 `E1~E3 +8/+6/+6` 封顶 `100`；性能独立 `100` 分线性榜（5×20），报告由平台一键生成下载。
> 下文历史版本正文与实跑记录保持原样归档，最新权威权重以平台 `labs/*.json` 及各指导书第五节为准。


# AhaCore Lab 3 测试用例与性能指标规范（第一版）

_多级目录、LRU 块缓存与 WAL 重做日志｜必做 100 分（机评 95 + 报告 5），性能附加 10 分 + 选做附加 20 分（加分封顶 100）_

本文定义主机机制用例、RISC-V 64 QEMU 持久化用例和 OJ 计分。历史基线为 `lab3@539dd4ca` 和 `lab3_answer@968b6213`。新增观测、脚本和判据用于评测部署。[Lab 3 指导书](../../指导书/Lab-3/Lab3.md) · [源码与测试快照](./参考资料/Lab3源码参考（lab3_vs_lab3_answer）.md) · [通俗易读版](./（第一版）Lab3测试用例说明（通俗易读版）.md)

## 一、测试范围与分值

| 套件 | 得分项 | 分值 | 运行侧 |
| --- | --- | ---: | --- |
| `LAB3_REG` | R1 5、R2 5、R3 5 | 15 | QEMU |
| `FS_STAGE1` | D1A 7、D1B 7、D1C 7、D1D 6 | 27 | QEMU + 主机 |
| `FS_STAGE2` | L2A 10、L2B 8、L2C 7 | 25 | 主机 + QEMU |
| `FS_STAGE3` | J3A 10、J3B 7、J3C 6、J3D 5 | 28 | 主机 + QEMU |
| 实验报告 | 图表、轨迹、思考题、代码统计与诚信 | 5 | 人工 |
| **必做总分** | `15 + 27 + 25 + 28 + 5` | **100** | 必做机评满分 95，人工满分 5 |
| `LAB3_PERF`（附加题） | P0 2、P1 2、P2 2、P3 2、P4 2 | **+10** | QEMU + 主机（不占总分，加分封顶 100） |
| `EXT4`（选做附加题） | E1 8、E2 6、E3 6 | **+20** | 选做，不占总分，加分封顶 100 |

机评子项按机制断言全得或零分。硬证据来自盘块事件、数据校验和重挂载结果。延迟、吞吐及合法的 CSR 读数用于同机相对比较及 `performance_board`。

### 1.1 数据格式与业务调用

题目已有根目录读写、FIFO 缓存、直写提交、同步 VirtIO、`BlockIo`、`SleepRwLock` 和 PCB 工作目录字段。fork 继承 cwd。easy-fs 盘块为 512 B，目录项 32 B（28 B NUL 结尾名称域和 4 B inode 号），名称最多 27 字节。inode 为 128 B，含 28 个直接指针、一级和二级间接指针。根 inode 为 0。缓存容量 16 块，日志从 `layout.end` 开始，一个头块加 24 个槽。[指导书代码](../../指导书代码块/Lab3-文件系统实验指导书.md) · [内核改动 §三](../通用参考/内核改动.md)

| 号 | 入口 | RV64 参数及结果 |
| ---: | --- | --- |
| 34 | `mkdirat` | 路径为 `a1`。参考分发只读路径，兼容旧程序的 `a0=usize::MAX`，官方封装可传 `AT_FDCWD`。成功 0、失败 -1 |
| 49 | `chdir` | 路径为 `a0`。成功 0 更新当前进程 cwd，失败 -1 |
| 56 | `openat` | `a1` 为路径、`a2` 为 flags。只读 0、只写 1、读写 2、`CREATE=1<<9`。成功返回 FD，失败 -1 |
| 35 | `unlinkat`（选做） | `(AT_FDCWD,path,0)` |
| 36 | `symlinkat`（选做） | `(target,AT_FDCWD,path)` |
| 37 | `linkat`（选做） | `(AT_FDCWD,old_path,AT_FDCWD,new_path,0)` |
| 24 / 57 / 59 / 63 / 64 | `dup` / `close` / `pipe` / `read` / `write` | 继承 Lab 2 |
| 93 / 101 / 124 / 169 / 172 / 178 | `exit` / `sleep` / `yield` / `get_time` / `getpid` / `gettid` | 101 单位 ms，169 取 `TimeVal` 后换算微秒 |
| 214 / 215 / 220 / 221 / 222 / 260 | `sbrk` / `munmap` / `fork` / `exec` / `mmap` / `waitpid` | 沿用前序 ABI |
| 460 / 462 / 480 | `thread_create` / `waittid` / `shm_map` | 沿用 Lab 2 |
| 410–413 / 414 / 415–429 | 前序 eval / Lab 3 盘块观测 / 保留 | 本文新增 414，415–429 留给 Lab 4 |

`AT_FDCWD=-100isize` 以 RV64 字长传入。路径为 NUL 结尾，官方读取上界继承 256 B。35/36/37 固定检查表中参数，成功 0、失败 -1。陷阱入口取 `a0..a4` 和 `a7`，从 `a0` 按 `isize` 返回。固定基座预设 4 页内核栈。[源码快照 §3、§5、§9、§11](./参考资料/Lab3源码参考（lab3_vs_lab3_answer）.md)

## 二、运行与串口规程

### 2.1 双引擎与镜像边界

| 引擎 | 数据与隔离 | 验收 |
| --- | --- | --- |
| 主机 | `cargo test --offline --manifest-path easy-fs/Cargo.toml`，单项用 `--test <target>` / `--lib <filter>`。各夹具从空镜像或固定母本副本起步。模拟 BlockIo 分离易失和持久状态，按第几次 flush 及本次是否已持久化注入断电 | 记录设备事件、错误类型和持久盘状态。L2A、J3C 私有状态由官方 host-only 子模块取证。仅在临时工作副本附加测试模块和配置测试容量 |
| 客机 | Intel i3-8350K x86_64、独占单核 Docker、QEMU 8.2 TCG，`-accel tcg,thread=single -smp 1`。每条用例用 tmpfs 的独立 `fs.img`，双启动两阶段保留原镜像 | 确认写程序成功退出，停止 QEMU 并等待进程退出。新 QEMU 使用原镜像和同一内核二次挂载，逐字节校验。客机验证跨实例持久性，易失写缓存丢失边界由主机夹具验证 |

官方 `easy-fs-fuse` 和镜像生成器准备母本及盘块清单，记录镜像摘要、日志起点与测试文件的物理块映射。基线与学生从同一母本分别复制。固定镜像大小、设备和 QEMU 参数。以 raw VirtIO-Blk 挂载工作副本，使用可传递真实 flush 的配置，例如 `cache=writeback`。禁止 `cache=unsafe`、`-snapshot` 和阶段间重打包。挂载、恢复、预热、测量与结束验证分窗。

### 2.2 测例选择与机器协议

宿主以可信启动器选择 `app` 与子项或子阶段，复用内核映像。沿用 Lab 2 的入口隔离与单字节 `[INPUT]` 应答。主机按实际测试名、执行数及退出状态归一化为同格式事件。旧无前缀 PASS 行单独匹配。

```text
^\[PASS\] (?P<suite>[A-Z0-9_]+)(?:\.(?P<sub>[A-Z0-9_]+))?(?: (?P<kv>.*))?$
^\[FAIL\] (?P<suite>[A-Z0-9_]+)(?:\.(?P<sub>[A-Z0-9_]+))? reason=(?P<reason>\S+)(?: (?P<kv>.*))?$
^\[METRIC\] case=(?P<case>[a-z0-9_.]+)(?P<kv>(?: [a-z0-9_]+=[^\s]+)+)$
^\[TRACE\] (?P<kv>.*)$
^\[SKIP\] (?P<suite>[A-Z0-9_]+)(?:\.(?P<sub>[A-Z0-9_]+))? reason=(?P<reason>\S+)(?: (?P<kv>.*))?$
^\[RETRY\] (?P<suite>[A-Z0-9_]+)\.(?P<sub>[A-Z0-9_]+) reason=(?P<reason>\S+)(?: (?P<kv>.*))?$
^\[INPUT\] (?P<tag>[A-Z0-9_]+) key=(?P<key>\S)$
```

- 每项有唯一终结结果。同套件可恢复失败打印 `[FAIL] <SUITE>.<SUB> reason=...`，清理后继续，`suite_finish()` 全过退出 0，有失败退出 1。panic、挂死或主机进程崩溃隔离至当前轮，未执行项用新镜像或进程补跑。侦测 `panicked at`，核对实际执行的主机测试数。
- 指标主键匹配预期运行和窗口，拒绝重复、矛盾及截断证据。计数用非负十进制整数，错误码可带符号，时间和速率为有限非负数。不可用的展示值用 `na`，JSON 用 `null` 并标注原因。收到 `[INPUT]` 只回写指定单字节。
- 看门狗按单项覆盖、`AHA_QEMU_TIMEOUT`、缺省 20 s 的优先级读取。OJ 建议常规 90 s、两段式或并发每阶段 120 s、性能批 300 s。R1 仅在可信轨迹表明提升打断受测前缀时重试，最多 3 次。基线、环境或镜像生成异常按 `infra_error`。
- 选做项由提交元数据选定。未选择项输出 `[SKIP] EXT4.E<n> reason=not_selected`。`test_fs.py --extensions` 选择全部。所选子项经可信预检确认所有入口仍为原始占位或整个扩展未接入时，输出 `reason=not_implemented` 的 SKIP。部分接入后的编译失败、返回异常、超时或缺证据判 FAIL。SKIP 和 FAIL 的附加分均为 0。只编译已选择且接入的扩展所需主机目标。

[Lab 2 机读版 §二、§九](../Lab2-进程通信/（第一版）Lab2测试用例与性能指标规范%20详细机读版.md) · [Lab 1 OJ 工程记录](../Lab1-进程管理/Lab1-OJ评测工程改动设计方案.md)

## 三、跨实验 ABI 与可信观测

### 3.1 414 参数和布局

保留 Lab 1/2 的 410–413 号、结构体、命令及线程账本。新号 `SYSCALL_FS_METRICS=414` 使用 `a7`，`a0=cmd`、`a1=out_ptr`、`a2..a4=0`。按 RV64 小端、8 B 自然对齐写回。用户缓冲预触达，通过既有跨页与 COW 写回入口。

| cmd | 命令 | a1 | 成功返回 |
| ---: | --- | --- | --- |
| 0 | `READ` | `*mut FsDiskMetrics` | 0，写回同一时刻的全局快照 |
| 1 | `RESET` | 0 | 0，清窗口计数，开始新窗口 |

错误命令、保留参数非零、用户范围或权限无效、写回失败返回 -1。RESET 保留模式值，不主动挂载、不清任何盘缓存、不刷盘。READ 不重置计数。差值必须在同一窗口内取，测前按夹具预热或从冷镜像开始。

```rust
#[repr(C)]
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
} // 120 B
```

- 盘块读写按成功完成的 512 B 操作计。每个成功非空 `BlockIo::write_blocks` 计一个 batch。`Disk::write_blocks` 仍按顺序逐块调用，单块完成才增加块计数。失败批次保留已完成块数。成功 flush 计一次，失败尝试留轨迹。batch 次数描述调用粒度。
- 固定基座从盘块 0 超级块偏移 4 读取小端 `layout.end=J`，核对母本清单和区域。头块为 J，日志槽 `J+1..=J+24`，原位区 `0..J` 含元数据。成功写入有效非空提交头累加 `journal_header_writes`，全零清头计入 `dev_write_blocks` 并记录 `header=clear`。设备 ACK 证明传输完成，持久性由随后成功 flush 或主机持久状态判定。
- 六个 `fs_*_cnt` 来自固定 syscall 旁路的成功结果。open 以非负 FD 为成功，其余以 0 为成功。访问失败、主机直接调用及 close 内部的回收不增加六项计数。
- `cache_mode` 为 0 FIFO、1 LRU，`wal_mode` 为 0 直写、1 WAL。学生默认标为目标 `lru/on`。是否达标由真实事件和数据决定。

### 3.2 旁路轨迹

固定 `os/src/disk.rs` 在真实 I/O 完成点记录。命中率的分母按主机夹具的已知缓存访问次数计算，分子为该次数减去 MockDisk 实际设备读数。QEMU 的全盘读块数包含数据、元数据及可选预读，可用母本清单核对某个热点是否回读，也可比较同负载的设备成本。

可信控制器在选定窗口用有界内存缓冲记录事件，窗后批量输出。`pid,tid,call` 由固定分发给出，跨线程共享盘事件使用同一序号。成功写头记录头类型和目标块列表。J3D 留存日志槽及对应原位写的 512 B 内容，可输出十六进制 `image` 或可信逐字节比较结果。溢出显式报错。挂载、恢复与结束校验属于独立窗口。

```text
[TRACE] case=fs_stage3.j3d event=write seq=3 pid=8 tid=0 call=17 block=2048 region=header header=commit count=1 ok=1 targets=1050,205
[TRACE] case=fs_stage3.j3d event=flush seq=4 pid=8 tid=0 call=17 block=na region=na header=na count=1 ok=1
```

`event=read|write|batch|flush`，`region=home|header|journal|other|na`，`header=commit|clear|other|na`。批量事件是逻辑汇总，回放顺序使用单块事件和 flush。D1D 可从固定 `SleepRwLock` 和调度位置记录锁 ID、持有方式、线程和入睡/唤醒。需要门控时，在内部短临界区退出、外部读写许可仍持有的位置挂起指定持锁者。

## 四、前向回归（15 分）

三个回归项分别计分。宿主按程序窗口精确匹配旧标记，并检查程序正常退出。旧程序的输出由宿主映射到对应的 `LAB3_REG` 子项。每个子项有独立的判定和日志，异常中止后用新 QEMU 启动补跑其余未执行项。410～413 沿用 Lab 1/2 已定义的 ABI，由 Lab 3 可信评测底座移植并预检；`lab3_answer@968b6213` 快照的分发表内未接入这些观测调用。预检缺失按评测设施错误处理，保留已完成的独立结果。下文两种终结行分别示例。

### `LAB3_REG.R1`

| 字段 | 约定 |
| --- | --- |
| 文件 | `UTtests/user/ch5b_cow_probe.rs`、`ch5b_mlfq_probe.rs` 原样运行。新增 `UTtests/user/ch5b_lab3_reg.rs` 的 R1 专项和 `UTtests/user/eval_abi.rs` 的继承封装。 |
| 指导书 | [Lab 1 指导书](../../指导书/Lab1-进程管理/Lab1.md) 第四章第 1～4 关及 §5.1，[内核改动](../通用参考/内核改动.md) 第三节 Lab 1、Lab 2。 |
| 分值 | 5 分。两项旧探针以及 COW、MLFQ 专项机制断言全部通过。 |
| 前置 | 单 hart，专项独立启动。412 提供 Lab 1 版 `MemCowStat`，411 提供 Lab 2 继承的 `SELF` 与 `TRACE_CTL`。按可信配置启用 COW 和 MLFQ，Q0/Q1/Q2 配额为 10/20/40 ms。COW 页大小 4096 B，私有匿名区从 `0x4000_0000` 开始，共 1024 页，可用页帧至少 2048。 |

1. 分别启动 `ch5b_cow_probe`、`ch5b_mlfq_probe`。按完整行匹配 `COW_TEST PASS` 和 `MLFQ_TEST PASS`，各程序的退出码均为 0。
2. COW 专项映射 1024 页并写入每页首尾各 8 B 的种子哨兵。预备控制管道和采样缓冲。父进程在 `fork()` 前采样 412。子进程只读核对所有哨兵，经管道通知父进程后等待指令。父进程在子进程存活且目标页还未被写入时再采样，要求 `Δtotal_alloc_frames <= 64`。
3. 子进程预触达采样和控制路径，夹住对第 `seed % 1024` 页第一个字节的一次易失写入取两次快照。要求 `Δcow_fault_cnt=1`、`Δcow_copy_cnt=1`、`Δcow_reuse_cnt=0`、`Δtotal_alloc_frames=1`，子进程读回新值。父进程用 `waitpid(260)` 回收，验证子 PID 和退出码 `17`，重新核对自身全部哨兵后以 `munmap(215)` 清理。
4. MLFQ 专项创建同一进程的两个工作线程，主线程阻塞回收。以 411 `SELF.total_run_us` 驱动每个工作线程累计至少 `35_000 µs` CPU 时间，约每 `3_000 µs` 的实际 CPU 时间主动让出。只读调度路径按 `(pid,tid)` 记录初始入队、扣账、让出回队与降级。要求两个 TID 分别从 Q0 经 Q1 到 Q2，且各自的 `0→1`、`1→2` 均由本级余额耗尽触发。有效前缀内每次有余额的主动让出保留余额并回原级队尾。以真实扣账值校验 `after=max(before-charged,0)`，两个线程均正常退出。只有轨迹证明全局提升打断了目标前缀才允许按公共规程重试。

**判据与耗时**　两项旧标记、页帧与 COW 计数、父子隔离、两个线程的有序降级和扣账关系为硬判据。记录各运行窗口的 `elapsed_us`，按公共宿主超时判挂死，耗时用于诊断。

**击穿点**　立即复制会超过页帧阈值。误把私有页当共享页会污染父端。每次 `yield` 重置配额、把线程按 PID 合并记账或退回队首轮转，都会破坏 TID 级降级证据。

```text
[METRIC] case=lab3_reg.r1 cow_legacy_ok=1 mlfq_legacy_ok=1 fork_alloc_delta=12 cow_fault_delta=1 cow_copy_delta=1 child_alloc_delta=1 mlfq_tids_ok=2 elapsed_us=108000
[PASS] LAB3_REG.R1
[FAIL] LAB3_REG.R1 reason=mlfq_demotion tid=2 from=1 to=2
[RETRY] LAB3_REG.R1 reason=unexpected_boost
```

### `LAB3_REG.R2`

| 字段 | 约定 |
| --- | --- |
| 文件 | `UTtests/user/ch5b_ipc_probe.rs` 原样运行。`UTtests/user/ch5b_lab3_reg.rs` 的 R2 专项记录空读等待窗口。 |
| 指导书 | [Lab 2 指导书](../../指导书/Lab-2/Lab2.md) 第四章第 1、3 关及 §5.1。 |
| 分值 | 5 分。原 IPC 探针和受控等待窗口均通过。 |
| 前置 | 480 `shm_map(start,len)`、继承的 413 `READ_THREAD_STAT` 可用。两个运行窗口互相独立。受控窗口用单 hart、预触达缓冲区和实际阻塞采样。 |

1. 运行原 `ch5b_ipc_probe`。原程序以 480 映射共享页，使用双管道顺序通知。确认父写 `25` 后子可见，子写 `33` 后父可见，私有页子端写 `99` 后父端仍为 `11`。原用例还检查端点关闭后的 EOF、进程退出引起的端点释放、回收退出码 `17` 及 `munmap` 返回 0。收集完整行 `IPC_TEST PASS` 和退出码 0。
2. R2 专项单独建立管道并 `fork()`。子进程关写端后对空管道读 1 B。父进程关读端。可信调度轨迹定位该 PID 的主线程 `tid=0` 在这次 `read(63)` 中实际阻塞。取阻塞后样本 `S0`，父进程保持写端打开并通过原生 sleep（调用号 101）等待 20 ms，写前取 `S1`。相对调用前基线，`S0` 的 `block_cnt` 增量至少 1。`S1-S0` 的 `dispatch_cnt`、`yield_cnt`、`wakeup_cnt` 增量均为 0。
3. 父进程写入 1 B `0xA5`。子端本次调用返回 1 并读到 `0xA5`，父进程正常 `waitpid` 回收退出码 0 的子进程。回收前后核对该线程实际发生 `wake→dispatch`，没有重复进入本次读调用。通过 413 在 TID 复用前保留统计。

**判据与耗时**　以旧探针数据校验及返回、实际阻塞、无进展区间增量和唤醒顺序判定。20 ms 用于构造窗口。记录 `elapsed_us`，挂死由宿主超时裁决。

**击穿点**　私有页误共享、共享页被复制、最后一个端点关闭后不唤醒，都可在旧探针中暴露。读空时 `yield` 轮询无法提供实际阻塞与静默等待的联合证据。

```text
[METRIC] case=lab3_reg.r2 legacy_ok=1 block_delta=1 idle_dispatch_delta=0 idle_yield_delta=0 idle_wake_delta=0 wake_delta=1 elapsed_us=28400
[PASS] LAB3_REG.R2
[FAIL] LAB3_REG.R2 reason=pipe_not_blocked
```

### `LAB3_REG.R3`

| 字段 | 约定 |
| --- | --- |
| 文件 | 保留 `UTtests/test_flat_fs.py` 和 `UTtests/user/ch5b_flat_fs_probe.rs`。`UTtests/user/ch5b_lab3_reg.rs` 增加 R3 写入、读回两个启动模式，由 `UTtests/grade_lab3.py` 汇总。 |
| 指导书 | [Lab 3 指导书](../../指导书/Lab-3/Lab3.md) 第三章及 §5.1 题目环境检查，[源码快照](参考资料/Lab3源码参考（lab3_vs_lab3_answer）.md) §10。 |
| 分值 | 5 分。原平面探针和独立的根目录双启动均通过。 |
| 前置 | 由可信 `easy-fs-fuse` 镜像工具创建两份空白 `fs.img`，分别分配给原探针和 R3 重启对。工作目录在 tmpfs 上。使用 `open/read/write/close` 原接口。 |

1. 运行 `python3 UTtests/test_flat_fs.py`。确认 `ch5b_flat_fs_probe` 窗口包含完整行 `FLAT_FS PASS`，程序正常退出。原脚本只启动一次 QEMU。
2. 在第二份空白镜像的写入启动中，用根目录单分量 `r3_root` 和 `CREATE|WRONLY` 创建文件。写入 777 B，字节 `i` 取 `(seed % 251 + 131*i + 17*(i/512)) % 251`，除法向下取整。要求 `write=777`、`close=0`、程序退出码 0。保存串口，等待写入 QEMU 进程退出。
3. 用同一份 `fs.img`、同一测例配置和种子启动新的 QEMU 进程。以 `RDONLY` 打开 `r3_root`，分别读取 512 B 和 265 B，逐字节核对。再读 1 B 确认 EOF 返回 0，`close=0`，程序退出码 0。

**判据与耗时**　根目录的读写返回长度、逐字节校验、EOF、旧标记及两个启动边界完整时计分。记录 `write_us`、`read_us`，每次启动独立使用公共宿主超时。

**击穿点**　固定字符串、只保留内存副本、重启时重建镜像，以及保留旧标记却破坏根目录访问，都会在联合判定中失败。

```text
[METRIC] case=lab3_reg.r3 legacy_ok=1 boots=2 bytes_written=777 bytes_verified=777 eof=1 write_us=854 read_us=491
[PASS] LAB3_REG.R3
[FAIL] LAB3_REG.R3 reason=root_reboot_mismatch offset=530
```

## 五、第 1 关　多级目录（27 分）

内核专项用 `UTtests/user/ch5b_fs_stage1.rs`，主机专项用 `easy-fs/tests/stage1_directory.rs`。在仓库根目录运行 `cargo test --offline --manifest-path easy-fs/Cargo.toml --test stage1_directory`，在团队环境也可运行全部 easy-fs 测试。主机夹具用受控内存设备实现 `BlockDevice`、`BlockIo`，由 `EasyFileSystem::create` 初始化镜像并为日志预留 25 块。每个主机子项使用新镜像。QEMU 子项分别启动并准备独立 tmpfs 镜像，D1C 的两次重启使用各自配对镜像。主机结果由宿主映射回相同子项，QEMU 与主机证据齐备后才产生最终得分。

`mkdirat(34)` 的路径指针在 `a1`，`chdir(49)` 的路径指针在 `a0`，两者成功返回 `0`、失败返回 `-1`。新程序使用零结尾的 UTF-8 路径，`mkdirat` 传 `AT_FDCWD=-100` 和 `mode=0`。快照的 `mkdirat` 分发只消费 `a1`。原 `ch5b_fs_write` 仍传 `a0=usize::MAX`，评测底座保持这条旧调用有效。`openat(56)` 的路径和标志分别在 `a1`、`a2`。目录尾斜杠以下列查找、切换和普通文件拒绝用例判定，`mkdir` 按快照的 `parent_name` 拆分父路径与叶名。

### `FS_STAGE1.D1A`

| 字段 | 约定 |
| --- | --- |
| 文件 | `UTtests/user/ch5b_fs_stage1.rs`、`easy-fs/tests/stage1_directory.rs`。对应实现为 `easy-fs/src/durable.rs` 和其目录子模块、`os/src/fs/durable.rs`，系统调用分发由只读底座提供。 |
| 指导书 | [Lab 3 指导书](../../指导书/Lab-3/Lab3.md) 第二章逐级查找、第四章第 1 关 1.1～1.2，[代码块](../../指导书代码块/Lab3-文件系统实验指导书.md) 第一章已完成适配。 |
| 分值 | 7 分。主机路径和内核路径、`cwd` 继承与隔离全部通过。 |
| 前置 | 新镜像，进程初始 `cwd=0`。父子同步用控制管道与 `waitpid`，数据文件检查包括返回长度及字节值。 |

1. 主机用 `create(0,"d1a",true)` 建目录并逐级建立 `alpha/deep`。把各次返回的 inode 记为 `d1a`、`alpha`、`deep`。检查 `lookup(deep,".")==deep`、`lookup(deep,"..")==alpha`、`lookup(deep,"/../../")==0`、`lookup(alpha,"./deep/../deep//")==deep`，并确认三个非根目录 inode 互不相同且均为目录。
2. 内核在根目录以 `mkdirat` 建 `/d1a`、`/d1a/alpha`，再 `chdir("/d1a/alpha")` 后用 `mkdirat("deep")` 建子目录。在 `/probe` 写入 `0x11`，在 `./deep/probe` 写入 `0x22`。分别通过 `./deep/../deep/probe` 和 `/d1a//alpha/deep/./probe` 读回 `0x22`。
3. `chdir("./deep/")` 成功，`open("./probe",RDONLY)` 读回 `0x22`。`chdir("..")` 后，`open("deep/probe",RDONLY)` 仍读回 `0x22`。`chdir("/../../")` 后，`open("probe",RDONLY)` 读回 `0x11`。随后切回 `/d1a/alpha/deep/`。
4. 父进程在 `deep` 下 `fork()`。子进程先立即按相对路径读 `probe` 得 `0x22`，再 `chdir("/..")` 并按相对路径读 `probe` 得 `0x11`。子进程报告完成并正常退出。父进程收到通知后按相对路径读 `probe` 仍得 `0x22`，并按 PID 回收子进程，确认退出码 0。

**判据与耗时**　路径解析与 `cwd` 的先后状态须全部匹配，各字节与返回码精确相等。记录 `elapsed_us`，挂死按公共宿主超时裁决。

**击穿点**　把相对路径一律从根查找、把根 `..` 解析到无效 inode、忽略目录中间分量、让子变更父 `cwd` 均会读错不同目录下的同名哨兵。

```text
[METRIC] case=fs_stage1.d1a host_ok=1 path_ok=1 root_parent_ok=1 fork_cwd_ok=1 elapsed_us=14860
[PASS] FS_STAGE1.D1A
[FAIL] FS_STAGE1.D1A reason=cwd_not_inherited expected=34 actual=17
```

### `FS_STAGE1.D1B`

| 字段 | 约定 |
| --- | --- |
| 文件 | `UTtests/user/ch5b_fs_stage1.rs`、`easy-fs/tests/stage1_directory.rs`。核对 `DurableFs::lookup/create` 和 `os/src/fs/durable.rs` 的错误出口。 |
| 指导书 | [Lab 3 指导书](../../指导书/Lab-3/Lab3.md) 第二章核心规则、第四章第 1 关 1.1～1.2。 |
| 分值 | 7 分。错误矩阵、名称边界和错误后的内容及 `cwd` 全部通过。 |
| 前置 | `/d1b` 是目录且为进程 `cwd`，其中 `dupe` 是已存在的子目录，`plain` 是含单字节 `0x6D` 的普通文件，`missing` 不存在。 |

1. 在两端接受 `界` 连续 9 次的目录名（27 B）。用 `海` 连续 9 次后接 `x` 构造 28 B 名称，并确认其 27 B 前缀原先不存在。创建后重新查找并进入 27 B 的边界目录。创建 28 B 名称应失败，随即查找 27 B 前缀也应失败。
2. 主机对 `create(parent,leaf,true)` 检查空、保留名称 `.` 和 `..`、包含 `/`、包含嵌入 NUL、重名均返回 `Err`。对普通文件 inode 执行 `create(file_id,"leaf",true)` 返回 `Err`。对 `lookup` 检查空路径、缺失分量、`plain/leaf`、`plain/.`、`plain/..` 和 `plain/` 均返回 `Err`。
3. 内核执行 `mkdirat("")`、`mkdirat(".")`、`mkdirat("..")`、`mkdirat("dupe")`、`mkdirat("plain")`、`mkdirat("plain/leaf")`、`mkdirat("missing/leaf")`，均返回 `-1`。`open("plain/leaf",CREATE|WRONLY)` 及 `open("plain/",RDONLY)` 均返回 `-1`。分量内 `/` 和嵌入 NUL 由主机接口覆盖，QEMU 路径的 `/` 是分隔符，NUL 是终止符。
4. 对 `chdir` 依次传 `""`、`"plain"`、`"plain/"`、`"plain/."`、`"plain/.."`、`"missing"`，每次都返回 `-1`，之后都立即以相对路径读 `plain` 并验证 1 B `0x6D`。最后确认 `chdir("dupe/")=0` 且可用 `chdir("..")` 返回 `/d1b`。主机重挂载后解析 `/d1b` 的现用目录项，逐项比对 `.`、`..`、`dupe`、`plain` 和 27 B 边界名称的 inode 号，并复核 `plain` 的内容。

**判据与耗时**　主机按 `Ok/Err` 判断，QEMU 精确匹配 `0/-1`、字节和长度。所有失败后仍按原 `cwd` 可读，记录 `elapsed_us` 供诊断，挂死按公共宿主超时裁决。

**击穿点**　按字符数误算 28 B、先截断再写入、跳过普通文件上的 `.`/`..` 校验、允许文件带尾斜杠，或 `chdir` 失败后仍改写 `cwd`，均有对应反例。

```text
[METRIC] case=fs_stage1.d1b host_ok=1 max_name_bytes=27 overlong_rejected=1 file_slash_rejected=1 cwd_preserved=1 elapsed_us=7970
[PASS] FS_STAGE1.D1B
[FAIL] FS_STAGE1.D1B reason=chdir_file_accepted rc=0
```

### `FS_STAGE1.D1C`

| 字段 | 约定 |
| --- | --- |
| 文件 | 新 `UTtests/user/ch5b_fs_stage1.rs` 的 D1C 写、读模式，`easy-fs/tests/stage1_directory.rs`。兼容 `UTtests/test_fs.py` 的原 `UTtests/user/ch5b_fs_write.rs` 和 `ch5b_fs_read.rs`。 |
| 指导书 | [Lab 3 指导书](../../指导书/Lab-3/Lab3.md) 第二章磁盘索引节点、§4.1.1、§5.1，[源码快照](参考资料/Lab3源码参考（lab3_vs_lab3_answer）.md) §9～11。 |
| 分值 | 7 分。主机盘面与重新挂载、原双启动测试、新双启动测试全部通过。 |
| 前置 | `BLOCK_SZ=512`，28 个直接指针，目录项 32 B。两个 QEMU 重启对各自只格式化一次镜像。以同一核二进制、配置和种子启动写、读两个不同的 QEMU 进程，中间保存同一 tmpfs `fs.img`。RAW 盘面快照在写端退出后只读采集。 |

1. 原脚本按 `run_tests(write_cases,disk=…)`、`run_tests(read_cases,disk=…,rebuild=False)` 启动两次。分别匹配完整行 `FS_WRITE PASS`、`FS_READ PASS`，并确认正常退出。原程序写 `/data/nested/record` 的 2048 B，以 `i % 251` 读回校验并验证 EOF。2048 B 覆盖 4 个直接数据块。
2. 新专项在另一空白镜像建立 `/d1c/a/b/c`，最后一级目录依次创建 `f01`～`f18`，再切进 `/d1c/a/b/c`，以 `./record` 创建文件。向 `record` 顺序写入 `14_351=28*512+15` B。按 `4096`、`4096`、`4096`、`2063` B 分四次调用，要求每次完整返回，最后 `close=0`。第 `i` 个字节取 `(seed % 251 + 131*i + 17*(i/512)) % 251`，除法向下取整。写端程序正常退出后，等待本次 QEMU 关机且进程退出。
3. 在同一镜像启动新 QEMU，按绝对路径 `/d1c/a/b/c/record` 和包含 `..` 的相对路径分别打开独立的只读描述符。每个描述符按 1024 B 缓冲区循环读回恰好 14 351 B 并逐字节核对，最后另读 1 B 返回 0，再关闭描述符并正常退出。两个路径都必须由可信运行器给出的同一轮种子生成预期字节。
4. 主机端复刻目录及数据布局，按上述四段长度在连续偏移调用 `write_at`，销毁原 `DurableFs` 并用同一设备新挂载。按路径重新查找保存的数据、核对长度、整段内容和 EOF。依据 easy-fs 磁盘布局只读比对主机稳定盘面和新专项写完后的 QEMU 镜像。分别检查 `record` 的目录项位于逻辑目录块 `>=1`、目录项 inode 号与目标一致、目标 inode 长度为 14 351 B、一级间接指针及其第一个数据指针有效，且该数据块的前 15 B 匹配文件偏移 `14_336` 起的预期内容。

**判据与耗时**　精确判断每次返回长度、两个读取路径的数据和 EOF、第二启动边界及实际间接索引内容。报告 `write_us`、`read_us`，宿主每次启动独立设置公共超时。正常关机读回验证持久化，第 3 关另行验证断电原子性。

**击穿点**　只实现前几个直接块、目录查找只扫首块、跨块重置写入偏移、依赖旧进程缓存或读取另一个镜像，均会触发长度、盘面或数据错误。

```text
[METRIC] case=fs_stage1.d1c host_ok=1 legacy_ok=1 boots=2 bytes_written=14351 bytes_verified_per_open=14351 directory_block_index=1 single_indirect_ok=1 eof_ok=1 write_us=137083 read_us=9790
[PASS] FS_STAGE1.D1C
[FAIL] FS_STAGE1.D1C reason=reboot_mismatch offset=14336
```

### `FS_STAGE1.D1D`

| 字段 | 约定 |
| --- | --- |
| 文件 | `UTtests/user/ch5b_fs_stage1.rs`、`os/src/fs/durable.rs` 的全局文件系统锁。可信底座在现有 `SleepRwLock`、调度层及系统调用分发旁路观察并控制窗口。 |
| 指导书 | [Lab 3 指导书](../../指导书/Lab-3/Lab3.md) 第一章前置、第四章第 1 关 1.2，[代码块](../../指导书代码块/Lab3-文件系统实验指导书.md) 已完成适配与目录操作。 |
| 分值 | 6 分。实际读锁并存、写互斥、竞争期间睡眠、释放后推进及目录内容一致性全部通过。 |
| 前置 | 单 hart，目录 `/d1d/base` 和其普通文件 `stamp` 已准备，内容为 1 B `0x57`。用不同子进程和控制管道协调，均关闭无用端点。跟踪键为受测进程与本次系统调用，按同一锁实例的临时标识关联事件。已登记到期 watchdog。 |

1. 只读基座记录相同锁实例的 `acquire`、实际 `block`、`wake` 和 `release`，附 `(pid,tid)`、syscall、锁模式、单调 `seq`。按本轮可信计划单次暂停指定调用的持锁者。暂停点在锁的内部状态短临界区退出后、业务闭包执行前，保留逻辑读或写守卫。测试计划在可信启动配置内注册。
2. 让 R1、R2 分别调用 `chdir("/d1d/base")` 和 `chdir("/d1d/base/")`。依次等待 R1、R2 成功持有同一把锁的读守卫再暂停，确认两个读守卫实际重叠。随后让写者 W 执行 `mkdirat("/d1d/base/new")`。确认 W 在同一锁真实进入阻塞，未获得写守卫。释放 R1 后仍保持 R2，核对 W 在 R2 释放前无写守卫。释放 R2，要求 W 被唤醒并获得写守卫，在该点暂停 W。
3. 启动 R3，调用 `chdir("/d1d/base/new/")`。确认 R3 在 W 持有写守卫时真实阻塞，未获得读守卫。释放 W 后，W 完成目录插入并返回 0，R3 被唤醒、取读守卫并成功进入 `new`。两次阻塞后，分别保持持锁状态至少经过一次正常调度时钟检查。只读轨迹核对从各自阻塞到其首个冲突持锁者开始释放的区间内 `Δdispatch_cnt=0`、`Δyield_cnt=0`，并核对允许通过后存在唤醒和最终返回。
4. R1、R2 用各自的相对路径 `stamp` 读回 `0x57`。R3 从 `new` 用 `../stamp` 读回 `0x57`。再同时释放两个新写者尝试 `mkdirat("/d1d/base/race")`，检查结果集合恰为 `{0,-1}`，可成功进入 `race` 且 `stamp` 保持原值。关闭控制描述符并回收所有子进程，核对退出码。

**判据与耗时**　同锁读守卫最大并发数至少 2，写守卫与任何其他守卫重叠次数为 0，`writer_block>=1`、`reader_block>=1`，写读争用者均被唤醒，等待区间无轮询或重复切入。目录读用 `chdir`，答案快照的 `open` 查找并登记文件句柄时可以取写锁。记录 `elapsed_us`，挂死按公共宿主超时裁决。正式成绩要求锁事件完整，负载测试用例不借串口输出改变临界区时序。

**击穿点**　把所有路径都串为写锁会缺少两个读者的重叠。省略写锁、持锁期间读侧闯入、忙等轮询、漏唤醒，以及把重名检查与创建分开，都有独立的轨迹或返回值反例。

```text
[TRACE] case=fs_stage1.d1d seq=8 event=block pid=9 tid=0 lock_id=1 syscall=34 mode=write
[METRIC] case=fs_stage1.d1d max_readers=2 write_overlap=0 writer_block=1 reader_block=1 idle_dispatch_delta=0 idle_yield_delta=0 race_winners=1 elapsed_us=23680
[PASS] FS_STAGE1.D1D
[FAIL] FS_STAGE1.D1D reason=write_overlap lock_id=1
```

## 六、第 2 关　LRU 块缓存（25 分）

### `FS_STAGE2.L2A` · 确定性淘汰与 16 槽热点保活（10 分）

**文件与前置**　`easy-fs/src/durable.rs`，只读主机夹具 `easy-fs/tests/support/{lab3_mock_disk.rs,lab3_durable_private.rs}`。对应《Lab3.md》§二例 1、§四 2.1、§五 5.1。每个子场景用新 `MockDisk` 和新挂载，块大小 512 B。官方在一次性主机测试源码副本中将只读夹具作为 `durable` 的 `#[cfg(test)]` 子模块编译。容量 3 的测试目标仅将原缓存容量参数改为 3，另一个目标使用原始容量 16。测例调用同一个 `read_block()` 和空 `changes`，进入测量前清空缓存并清除夹具 I/O 账本。测试块来自已格式化内存镜像的有效块号范围，每块填入可区分的完整图案。

1. 在容量 3 的目标中依次读取 `10,11,12,10,13`。逐次校验全部 512 B。实际设备读轨迹须为 `10,11,12,13`。分别在四次独立重放后单独探测 `10,11,12,13`，四次探测的设备读增量依次为 `0,1,0,0`。
2. 在原始 16 槽目标中顺序读取 `10..=25`，再读 `10,26`。实际设备读轨迹须为 `10..=26`。在四次独立重放后单独探测 `10,11,25,26`，设备读增量依次为 `0,1,0,0`。独立重放让每次探测都从同一缓存状态开始。

**判据与击穿点**　两种容量的完整数据、设备读轨迹和探测结果均须符合预期。容量 3 的请求命中数为 `1/5`，容量 16 为 `1/18`，分母仅含主轨迹请求。FIFO 会淘汰刚访问过的 `10`，只缓存固定块或预设淘汰结果会在对照块探测中失败。耗时用于诊断，超时沿用公共看门狗。

```text
[METRIC] case=fs_stage2.l2a requests3=5 dev_reads3=4 evicted3=11 requests16=18 dev_reads16=17 evicted16=11 data_ok=1
[PASS] FS_STAGE2.L2A
[FAIL] FS_STAGE2.L2A reason=lru_wrong_victim
```

### `FS_STAGE2.L2B` · QEMU 热点与顺序冷块交替（8 分）

**文件与前置**　`UTtests/user/ch5b_fs_stage2.rs`，与性能场景 A 共用工作负载。对应《Lab3.md》§四 2.1、§五 5.2。单 hart 独立启动，文件系统中缓存容量为 16。官方 FIFO 内核 `baseline_lab3_fifo.bin` 保留题目分支的淘汰顺序并接入同版只读盘 I/O 观测。两组从同一份 `tmpfs` 原始镜像分别复制，使用同一程序、配置和访问顺序。

1. 用可信镜像工具在根目录依次预置 3 个空文件作为 inode 垫位、8 个 512 B 热文件 `H00..H07`、64 个 512 B 冷文件 `C00..C63`、一个 16×512 B 的 `primer`。按每块 4 个 inode 排列，热文件独占 2 个 inode 块，冷文件独占相邻的 16 个 inode 块且按每组 4 个文件读取。`primer` 的 inode 块与两组均不同。镜像清单记录每个文件的 inode 块号和数据块号，并核对这些数据块互异。`H_i[o]=(0x31+13*i+17*o)&255`，`C_i[o]=(0x92+7*i+19*o)&255`。
2. 以只读方式打开所有描述符并预触达缓冲区。读取完整 `primer`，使 16 个首次访问的数据块挤出打开路径留在缓存中的元数据。接着按编号各读热文件的第 1 字节作为预热。在此之后取 414 起点快照并开启只读盘轨迹。
3. 对 `i=0..63`，先从 `C_i` 读 1 B，再按编号各从 `H00..H07` 读 1 B。以真实文件偏移逐字节校验 576 B，每次 `read` 均返回 1。热文件各消费含预热在内的 65 B，冷文件各读首字节一次，测量窗里没有单文件跨块读取。最后取 414 终点快照，在窗外关闭描述符并输出结果。用镜像清单将可信盘读分别归到热数据、冷数据和 inode 块，并核对总数与快照差一致。

**判据与击穿点**　令 `B`、`R` 分别为同配置 FIFO、受测内核的 `Δdev_read_blocks`。两组都须读全、读对，窗内写块和刷盘增量为 0，64 个冷数据块各实际读取一次。原 FIFO 每组 16 个全新冷数据块至少让 8 个热数据块各回读一次。结合 64 个冷数据块和 16 个冷 inode 块的首次读取，基线 `B≥112`，基线不足应排查夹具。LRU 须满足热数据读为 0、`R≤80`、`5R≤4B`。最近访问的热文件覆盖 8 个数据块和 2 个 inode 块，余量足以在每轮保留热工作集及正在读取的冷文件元数据。FIFO 会出现热数据的实际设备回读。414 统计设备读次数，应用层还访问 inode 等元数据，故 `1−R/576` 不作为缓存命中率。采集窗内耗时和降幅 `(B−R)/B`，耗时仅展示，超时沿用公共看门狗。

```text
[METRIC] case=fs_stage2.l2b bytes=576 fifo_dev_read_blocks=180 dev_read_blocks=80 fifo_hot_reads=80 hot_reads=0 cold_reads=64 data_ok=1
[PASS] FS_STAGE2.L2B
[FAIL] FS_STAGE2.L2B reason=hot_blocks_reread
```

### `FS_STAGE2.L2C` · 暂存块与提交后缓存一致性（7 分）

**文件与前置**　`easy-fs/tests/lab3_cache.rs`，复用只读 `MockDisk`。对应《Lab3.md》§四 2.1、3.2。使用带根目录和 512 B 文件 `keep` 的正式格式镜像。根 inode 和下一个可分配子 inode 位于同一物理 inode 块。预热 `keep` 的数据与 inode，确认重复读取无设备读。以三种不同 512 B 图案表示旧值 A、失败写入 B、成功写入 C。

1. 以 `write_at(keep,0,B)` 覆盖现有内容，让事务第 1 次 `flush()` 在持久化前返回 `IoError::Device`，确认调用返回原错误，持久层中的目标仍为 A，同一挂载立即 `read_at` 也读出完整 A 且设备读增量为 0。注入器仅按这一次边界报错。
2. 在同一挂载重试合法操作 `write_at(keep,0,C)`。要求成功返回 512，持久层和紧接着的 `read_at` 均逐字节为 C，读窗口的设备读增量为 0。
3. 用独立镜像分支预热根 inode 和目录块，执行一笔 `create(0,"txn",true)`。从持久层新建内存盘并重新挂载，确认 `txn/.` 指向新目录，`txn/..` 指向根，`txn/../keep` 仍指向原文件且内容为 A。此夹具在同一事务内复用已暂存的目录块和 inode 块，重挂载同时检查新增目录 inode、根 inode 与目录项均已持久化。

**判据与击穿点**　失败后返回旧值，重试成功后当次返回新值，两次均须由缓存提供。成功提交前就更新共享缓存、提交成功后保留旧缓存、后续事务读取覆盖同一物理块上较早暂存的改动，都会在上述窗口暴露。耗时用于诊断，超时沿用公共看门狗。

```text
[METRIC] case=fs_stage2.l2c before_commit_old_ok=1 read_after_failure_dev_reads=0 committed_new_ok=1 read_after_commit_dev_reads=0 staged_updates_ok=1
[PASS] FS_STAGE2.L2C
[FAIL] FS_STAGE2.L2C reason=cache_contaminated
```

## 七、第 3 关　物理重做日志与崩溃恢复（28 分）

### `FS_STAGE3.J3A` · 四阶段八个持久化边界（10 分）

**文件与前置**　扩展 `easy-fs/tests/journal_recovery.rs`，复用 `easy-fs/tests/support/lab3_mock_disk.rs`。对应《Lab3.md》§二例 2、§四 3.1、§六第 1 题。使用 `Journal::new(40)` 与独立的 65 块内存盘，旧目标块 `1,2` 分别填满字节 `11,12`，新值为 `21,22`，提交头初始全零。每个测试从同一持久层副本开始。

1. `MockDisk` 将写入保存在易失层，读优先检查易失层。正常 `flush` 把易失内容并入持久层。注入第 `n` 次 `flush` 时，两种模式都返回 `IoError::Device`。`persisted=0` 在持久化前报错，`persisted=1` 在持久化完成后报错。记录每次调用顺序及注入是否触发。
2. 对 `n=1..4` 分别执行两个模式，提交目标列表 `[(1,[21;512]),(2,[22;512])]`。写与刷盘账本依次为 `写 41、42 → F1 → 写有效头 40 → F2 → 写 1、2 → F3 → 写全零头 40 → F4`，本格的事件在失败的 `Fn` 截止。模拟断电只保留持久层并新建 `MockDisk`，先检查持久层的提交头及两块，再调用 `recover()`。活跃头应有魔数 `0x3154_5557`、块数 2、目标 `[1,2]`。除 F1 持久化前报错的场景外，日志槽 `41,42` 均含完整新版。
3. 逐格断言下表。恢复后目标块各 512 B 全量比较，提交头全零，日志区外的哨兵块保持原图案。八格各自生成结果，汇总计分。

| 注入边界 | `persisted` | `Journal::commit()` 返回 | 断电后头状态 | 恢复前目标值 | `recover()` 返回 | 恢复后目标值 |
| --- | ---: | --- | --- | --- | --- | --- |
| F1 写日志槽 | 0 | `BeforeCommit(Device)` | 零 | 旧 | `Ok(false)` | 旧 |
| F1 写日志槽 | 1 | `BeforeCommit(Device)` | 零 | 旧 | `Ok(false)` | 旧 |
| F2 写提交头 | 0 | `NeedsRecovery(Device)` | 零 | 旧 | `Ok(false)` | 旧 |
| F2 写提交头 | 1 | `NeedsRecovery(Device)` | 活跃 | 旧 | `Ok(true)` | 新 |
| F3 写目标块 | 0 | `NeedsRecovery(Device)` | 活跃 | 旧 | `Ok(true)` | 新 |
| F3 写目标块 | 1 | `NeedsRecovery(Device)` | 活跃 | 新 | `Ok(true)` | 新 |
| F4 清提交头 | 0 | `NeedsRecovery(Device)` | 活跃 | 新 | `Ok(true)` | 新 |
| F4 清提交头 | 1 | `NeedsRecovery(Device)` | 零 | 新 | `Ok(false)` | 新 |

**判据与击穿点**　8/8 同时满足错误类、阶段、副作用和完整版本。F2 两格对调用者均为 `NeedsRecovery`，持久结果以重挂载时的头状态为准。把 F2 统一记成 `BeforeCommit`、提前写目标块、提前清提交头都会触发对应断言。参考快照 §12 的原生用例只断言 `is_err()` 及恢复后的数据，本项额外判定精确错误类、恢复前状态、重放标志及刷盘阶段。耗时用于诊断，超时沿用公共看门狗。

```text
[TRACE] case=fs_stage3.j3a event=crash boundary=2 persisted=1 error=needs_recovery head=commit before=old replay=1 after=new
[METRIC] case=fs_stage3.j3a cells=8 matched=8 mixed_versions=0
[PASS] FS_STAGE3.J3A
[FAIL] FS_STAGE3.J3A reason=commit_error_class
```

### `FS_STAGE3.J3B` · 重放幂等、再断电与日志边界校验（7 分）

**文件与前置**　`easy-fs/tests/journal_recovery.rs`，复用 J3A 的 `MockDisk`、日志位置与块图案。对应《Lab3.md》§四 3.1。下列边界用例由测试框架在本地内存盘直接构造，每组独立。

1. 以 J3A 的 F2、`persisted=1` 状态为种子。完整恢复须返回 `Ok(true)`，写全两个目标块并刷盘后清头，再刷盘。用新的 `Journal` 对同一镜像再次恢复须返回 `Ok(false)`，且新增写和刷盘均为 0，完整数据保持新版。
2. 用同一种子再造四份镜像。让恢复期间的第 1 次（目标块）和第 2 次（清头）`flush` 各在持久化前、后报错。每次返回 `Err(Device)` 后丢弃易失层，再恢复。只有第 2 次刷盘已落盘的场景返回 `Ok(false)`，其余均返回 `Ok(true)`。四组都须恢复到完整新版且头全零，之后再次恢复均为无写、无刷盘的 `Ok(false)`。
3. 同一规范下检查提交边界。`[]` 返回 `Ok(())` 且无写、无刷盘。`1..=24` 各有不同图案，必须成功提交并逐块验证。`1..=25` 返回 `BeforeCommit(NoSpace)`。分别提交含 `0`、`40`、`41` 或重复目标 `1` 的二项列表，首项均为合法目标 `1`，返回 `BeforeCommit(Invalid)`。所有拒绝项均无写、无刷盘，持久层和易失层保持输入状态。
4. 按偏移 0、4、8 起每 4 B 的小端字段直接生成测试头，日志槽填确定的不同图案。分别测试魔数差 1 位、非零头的块数为 0、块数 25、目标 `[1,0]`、`[1,40]`、`[1,41]`、`[1,1]`。除当前变化外，其余头字段设置成合法值。所有拒绝项均返回 `Err(Invalid)` 且无写、无刷盘，提交头和目标块逐字节保留。另用 24 个合法槽测试恢复上限，要求 `Ok(true)`、24 块各自完整且提交头归零。

**判据与击穿点**　全部正常、故障和输入边界断言通过。仅检查最后返回值会漏掉错误输入已修改前缀块，设备写账本和镜像比较覆盖该情况。恢复时清头早于目标块持久化，会在再次断电的夹具中丢失新版。耗时用于诊断，超时沿用公共看门狗。

```text
[METRIC] case=fs_stage3.j3b restart_cells=4 restart_ok=4 valid_capacity=24 rejected_commit=5 rejected_recover=7 second_replay_writes=0 second_replay_flushes=0
[PASS] FS_STAGE3.J3B
[FAIL] FS_STAGE3.J3B reason=invalid_log_accepted
```

### `FS_STAGE3.J3C` · 旧挂载的读写栅栏与缓存清空（6 分）

**文件与前置**　`easy-fs/tests/support/lab3_durable_private.rs` 主机单测，`easy-fs/src/durable.rs` 或其事务子模块为受测实现。对应《Lab3.md》§四 3.2、§六第 1 题。采用 L2A 的只读单测子模块接法和 L2C 的卷内缓存账本。内存镜像含普通文件 A、B，均已分配一个数据块。预先读取 A、B，可信单测记录旧挂载缓存已包含对应数据块，再重复读取确认无设备读。两轮独立冷挂载，分别注入提交头 F2 持久化前、后报错。

1. 对 A 发起一次 512 B 覆盖。要求返回 `Err(RecoveryRequired)`，注入命中后立即检查旧挂载缓存中的有效条目数为 0。主机单测在缓存锁下读取实际条目数。QEMU 内核使用原始产品构建。
2. 在同一个旧挂载中，对已预热的 A、B 分别发起非空读取，对 B 另发起一次非空写，并尝试创建尚不存在的普通文件。每项都须返回 `Err(RecoveryRequired)`，各调用期间 `MockDisk` 的读、写、批写、`flush` 增量均为 0。读缓冲保留预置图案，缓存继续为空。
3. 丢弃易失层并放弃旧挂载，对同一持久层重新 `mount()`。F2 持久化前报错的 A 应是旧版，F2 持久化后报错的 A 应是完整新版。B 保留原版，未成功创建的名字仍缺失。重新挂载后应能合法覆盖 B 并读回新图案。

**判据与击穿点**　两轮均须观察到非空缓存变为空、旧实例所有受测读写零 I/O 且被栅栏拦住、重新挂载恢复并可继续正常读写。仅靠新挂载读对数据无法证实旧缓存已清空。只栅栏写入时旧实例仍可能从缓存返回旧值，只有清空缓存时仍可能继续读盘或写盘。参考快照 §15 已检查合批失败后的读错误，本项另外检查下一次实际写入、创建、零 I/O 和旧缓存内容。耗时用于诊断，超时沿用公共看门狗。

```text
[METRIC] case=fs_stage3.j3c cells=2 cached_before=3 cached_after=0 blocked_reads=4 blocked_mutations=4 blocked_io=0 remount_ok=2
[PASS] FS_STAGE3.J3C
[FAIL] FS_STAGE3.J3C reason=recovery_fence_missing
```

### `FS_STAGE3.J3D` · 单事务实际设备四阶段（5 分）

**文件与前置**　`UTtests/user/ch5b_fs_stage3.rs`，只读 `os/src/disk.rs` 的 VirtIO 事件和 414 快照。对应《Lab3.md》§四 3.1–3.2、§五 5.1。可信镜像预置恰为 512 B 的普通文件 `/wal_one`。清单给出日志起点 `J=layout.end`、唯一数据块 `D`、inode 块 `I`，初始头全零，无待回收 inode。单 hart、单写者。仅以读写模式打开现有文件，偏移为 0，预触达缓冲与快照区。`old[o]=(0x23+19*o)&255`，`new[o]=(0x51+37*o)&255`。用独立只读 FD 在窗外预检旧内容，关闭后保留偏移仍为 0 的写 FD。

1. 在起始 414 快照和可信轨迹启用之后，仅调用一次 `write(fd,buf,512)`，检查返回 512，立即取终点快照并结束轨迹。已分配且同长覆盖，写入小于参考内核 4096 B 的单块用户缓冲切分阈值。无新分配、打开创建、目录修改、待回收操作或其他写者，故窗口对应一笔事务。准备、串口打印、关闭文件与重启读回都在窗口外。
2. 按只读 `Disk` 记录的成功事件序号核对写块及 `flush` 子序列。将批写的真实单块子事件按各自序号处理。设提交头记录了 `k` 个不同目标，允许集合为 `{D}` 或 `{D,I}`。按下表核对头目标顺序与日志槽的对应关系，并检查每个日志槽写入的 512 B 与对应目标块写入逐字节相同，`D` 为完整 `new`。头内容及写入块镜像在只读 `Disk` 中随事件采样，退出窗口后输出。只读轨迹的 `seq` 缺口、覆写和失败事件须报告，轨迹失效时本项不可判定。

| 事件区间 | 实际写入 | 区间末尾 |
| --- | --- | --- |
| 开窗至 F1 | 连续槽 `J+1..J+k` 各一次 | `flush` F1 成功 |
| F1 至 F2 | `J` 一次，有效提交头含魔数、`k`、目标块列表 | `flush` F2 成功 |
| F2 至 F3 | 集合中的目标块各一次 | `flush` F3 成功 |
| F3 至关窗 | `J` 一次，内容整块全零 | `flush` F4 成功 |

3. 核对 414 差分。要求 `Δdev_flushes=4`、`Δjournal_header_writes=1`、`Δjournal_data_writes=k`、`Δdata_area_writes=k`、`Δdev_write_blocks=2k+2`。物理提交头块另有一次清零写，由只读轨迹中的 `header=clear` 证明。记录 `Δdev_write_batches` 用于诊断。正常退出后关机，使用同一 `tmpfs` 镜像再次启动，重新打开 `/wal_one` 验证 512 B 全量和 EOF。

**判据与击穿点**　四阶段序列、头与载荷对应、盘计数和重启读回全部满足。只直写目标块可以通过旧 `test_fs.py` 的读回检查，会缺少真实日志写入与这四个持久化边界。只累计四次刷盘或额外写空日志也无法通过按事件序号和内容核对的阶段判据。记录单次 `write` 耗时，设备机制为得分条件，超时沿用公共看门狗。

下例为 `k=1`、`J=2048`、`D=1028` 的轨迹节选，完整证据须包含槽、头、目标、清头四段的内容及序号。

```text
[TRACE] case=fs_stage3.j3d event=write seq=3 block=2048 region=header header=commit count=1 ok=1 targets=1028
[TRACE] case=fs_stage3.j3d event=flush seq=4 block=na region=na header=na count=1 ok=1
[TRACE] case=fs_stage3.j3d event=write seq=7 block=2048 region=header header=clear count=1 ok=1
[TRACE] case=fs_stage3.j3d event=flush seq=8 block=na region=na header=na count=1 ok=1
[METRIC] case=fs_stage3.j3d bytes=512 changed_blocks=1 dev_write_blocks=4 dev_flushes=4 journal_data_writes=1 journal_header_writes=1 data_area_writes=1 reboot_data_ok=1
[PASS] FS_STAGE3.J3D
[FAIL] FS_STAGE3.J3D reason=wal_disk_order
```

## 八、第 4 关　文件系统功能扩展（独立附加 20 分）

`EXT4.E1`、`EXT4.E2`、`EXT4.E3` 分别为 8、6、6 分。各项独立选做和裁决，计入 `bonus_score / 20`。宿主评分器按各项的选做状态启动探针和主机测试，OJ 未选择的子项由评分器输出 `[SKIP] EXT4.<子项> reason=not_selected`，得 0 分。选择状态在运行前固定。完整未实现按公共规程 SKIP。已接入子项的编译失败、部分实现、回退错误、缺少证据或超时均按 FAIL 裁决。可选接口的编译与评分按子项隔离，E1/E3 共用的原生 `test_fs.py --extensions` 保留为整套兼容验收，不能把两项绑定计分。

本节 QEMU 使用各用例自己的 `tmpfs` 镜像及只读评分程序，离线构建。主机通过 `cargo test --offline --manifest-path easy-fs/Cargo.toml --test <目标>` 单独运行。串口中的 `[METRIC]` 由受信任程序和只读观测汇总，主机证据由评分器归并。各代码块为同一子项在不同运行结果下的格式示例，每次只输出一个终结行。

### `EXT4.E1` · 硬链接、符号链接与延迟回收（+8 分）

**对应指导书与文件**　`Lab3.md` 第四章 4.1、第五章 5.1。主机 `easy-fs/tests/links.rs`。客机沿用 `UTtests/user/ch5b_fs_extensions.rs` 和 `ch5b_fs_extensions_read.rs` 的链接与重启场景，在评分入口单独运行 E1。实现涉及 `easy-fs/src/durable/links.rs`、`easy-fs/src/{durable,layout}.rs`、`os/src/fs/{durable,mod}.rs` 及 `os/src/syscall/fs.rs`。5 参数 trap 与分发由只读基座提供。

**前置条件**　以镜像工具生成的旧格式普通文件 `legacy` 为主机样本，读取原始 inode 与数据位图及索引映射。客机各次启动使用同一份 E1 测试镜像，第一轮自行准备 `/data`，使用 NUL 结尾的用户路径。`AT_FDCWD=-100`。调用 35 为 `unlinkat(AT_FDCWD,path,0)`，36 为 `symlinkat(target,AT_FDCWD,path)`，37 为 `linkat(AT_FDCWD,source,AT_FDCWD,destination,0)`。正常创建和删除返回 `0`，非法操作返回 `-1`。

1. **名称与解析。** 主机对 `legacy` 建硬链接 `/data/alias`，要求 inode 编号一致，两个名字各可读取同一份写入内容。检查旧格式 inode 的链接计数为 1，创建别名后为 2。测试指向 `alias` 的 `/data/relative`、指向 `/data/relative` 的绝对目标、以及以符号链接作为中间目录的路径，从根开始打开也须正确解析。硬链接到目录、重复目的名以及普通文件路径附尾斜杠均失败。为末级符号链接建硬链接后删除符号链接旧名字，剩余别名仍保持符号链接本身的行为。
2. **悬空与解析深度。** 删除符号链接所引用的名字，保留硬链接或符号链接自身的目录项，分别核对相应名字的可达性。对悬空路径普通 `lookup` 失败，`open_or_create` 在其目标的父目录创建普通文件。使用两个节点互指测试 `lookup` 与 `open_or_create` 均失败。另建链 `s1→alias`、`s2→s1` 至 `s17→s16`，要求 `s16` 解析到目标、`s17` 失败。删除符号链接自身以后，目标普通文件仍存在。
3. **已打开描述符。** QEMU 建 `/data/source`、硬链接 `/data/alias` 和相对符号链接 `/data/by-name→source`。保留 `source` 和 `by-name` 两个独立打开的可读写描述符，另通过 `alias` 写入 `shared` 并关闭写者，删除 `source`，确认新打开 `by-name` 返回 `-1`。删除 `by-name` 和 `alias` 后，从原 `by-name` 描述符读取 6 B，紧接写入 `!`，再用偏移仍为 0 的原 `source` 描述符读回 7 B `shared!`。两个描述符分别关闭，检查返回值。
4. **位图与重启。** 主机用空的 `legacy` 记录位图，再按块写入 157 个 512 B 的数据块，每块填其逻辑编号。该文件经 28 个直接指针、一级间接索引和首个二级间接数据块。用 `pin_file` 持有两份打开引用，删去最后名字。核对原 inode 及其数据和索引块仍占用，新建 `other` 不能复用原 inode，新旧样本互不覆盖。释放一份引用并调用 `reap_closed()`，占用保持。分两轮分别验证释放最后引用后 `reap_closed()`、模拟重启后 `DurableFs::mount()` 均归还全部原数据与索引位，数据位图回到初值。新建 `reused` 复用原 inode，读取为 EOF。QEMU 另留硬链接 `/data/kept` 及相对符号链接 `/data/relative→kept`，移除最初名字，正常关机后用读回程序从同一镜像验证二者的完整载荷及 EOF。整套兼容运行保留原生 `FS_EXTENSIONS PASS` 和 `FS_EXTENSIONS_READ PASS`。

**断言与击穿点**　名称、持久化和回收断言全过得分。原 inode 与被占用盘块的生命周期以原始位图、索引和重挂载结果为据。记录最后一次关闭到位图核对完成的耗时，计分仅使用正确性和公共看门狗。`N5` 的提前回收变体应在引用仍活跃时被 `pinned_inode_reclaimed` 击穿，漏回收变体由最后关闭或重挂载后的位图差异击穿。路径相对 `cwd` 错解、漏查第 17 跳分别由步骤 1、2 检出。

```text
[METRIC] case=ext4.e1 hard_shared=1 symlink_limit=16 live_fd_bytes=7 reclaimed_data_blocks=157 reopened=1
[PASS] EXT4.E1
[FAIL] EXT4.E1 reason=pinned_inode_reclaimed
[SKIP] EXT4.E1 reason=not_selected
```

### `EXT4.E2` · 按逻辑块顺序预读（+6 分）

**对应指导书与文件**　`Lab3.md` 第四章 4.2、第五章 5.2。主机 `easy-fs/tests/read_ahead.rs` 调用 `ReadAhead::read_at`，用 `TraceDisk` 记录真实 `BlockIo::read_block` 的块号及结果。实现涉及 `easy-fs/src/{read_ahead,lib}.rs` 与 `os/src/fs/durable.rs` 的 `OpenFile`、`FileCursor`。QEMU 在场景 D 的预读评分入口调用 `open/read/close`，由 414 和只读 `Disk` 轨迹定位设备访问。

**前置条件**　镜像工具交替向 `record`、`other` 写数据制造物理间隔，`record` 每块填逻辑编号。主机 `record` 含完整逻辑块 `0..29`、块 `30` 的 7 B 尾部。评分器在镜像侧解析 inode 的直接指针及一级间接块，或在独立冷挂载用 `DurableFs::read_at` 单字节定位映射，生成 `p[i]`。固定 `abs(p[28]-p[27])>1`。参与测试的物理地址、间隔块和间接索引块分别标注。每种对照使用新挂载和新 `ReadAhead`，测前清轨迹，不共享缓存或预读状态。

1. **同块与跨块。** 主机用同一 `ReadAhead` 读取 `(26×512,32)`、`(26×512+32,480)`，两次返回长度和内容均正确，合并设备轨迹无 `p[27]`。清轨迹后读取 `(27×512,512)`，要求 `p[27]` 的需求读取完成后、调用返回前出现一次 `p[28]` 成功读取，且无对相邻间隔数据块的推测读取。清轨迹后以普通 `fs.read_at(inode,28×512,...)` 读满块，核对数据且设备轨迹中 `p[28]` 为 0 次。独立冷挂载另跑一次单调用读满跨块样例 `(27×512+480,64)`，依次消费块 27、28 各 32 B 并预取 `p[29]`。
2. **跳读与打开文件状态。** 新挂载用游标 A 依次读 `(4×512,512)`、`(27×512,512)`，两次均在各自单个块内。第二次无 `p[28]` 预读。游标 B 首读 `(28×512,512)` 时无 `p[29]` 预读。A 再从 `(28×512,512)` 连续读时应预取 `p[29]`，表明跳读后从新末尾重新建立顺序。
3. **错误与 EOF。** 新挂载让 `TraceDisk` 仅对 `p[30]` 返回 `IoError::Device`。顺序读块 28、29，要求块 29 返回 512 B 正确数据，轨迹中 `p[30]` 记录一次失败。保持故障，对块 30 发实际读取，要求再次访问 `p[30]` 并返回 `Err(IoError::Device)`。解除故障，重读块 30 返回 7 B，之后从 `30×512+7` 返回 0，两个窗口合计仅实际读取 `p[30]` 一次且无额外数据块读取。另用块对齐长度的镜像验证最后一个读满的块也不会发起越过 EOF 的设备数据读。
4. **实际 QEMU 接线。** 冷挂载一个预制的 3 整块 `record`，确认 `abs(p[2]-p[1])>1`。一次 `open` 后连续 3 次各 `read(fd,512)`，再补一次 EOF。按只读轨迹中的调用边界核对 `p[0]`、`p[1]`、`p[2]` 的读取分别落在第 1、第 2、第 2 个窗口，第 3 和 EOF 窗口不读数据块。各窗口用 414 差分核账，按镜像映射区分索引元数据读取，逐字节核对三次返回。

**断言与击穿点**　按物理块号和时序证明预取下一逻辑块进入 LRU，且下一次需求读命中。记录每段 `dev_read_blocks`、整段读总数和耗时。预读会把设备读取移到较早的调用，整段统计未必下降，读操作耗时无绝对门槛。关闭预读、取当前物理号 `+1`、所有读调用一律预读、把推测错误返回给应用，分别由上述窗口或错误用例击穿。

```text
[METRIC] case=ext4.e2 prefetched_next=1 next_demand_reads=0 jump_prefetch=0 eof_data_reads=0 prefetch_failed=1 demand_retried=1
[PASS] EXT4.E2
[FAIL] EXT4.E2 reason=next_logical_not_prefetched
[SKIP] EXT4.E2 reason=not_selected
```

### `EXT4.E3` · 批量事务提交与同批恢复（+6 分）

**对应指导书与文件**　`Lab3.md` 第四章 4.3、第五章 5.1 和 5.2。主机 `easy-fs/tests/group_commit.rs`，以 `mount_with_yield` 控制并发。实现涉及 `easy-fs/src/durable/transactions.rs`、`easy-fs/src/durable.rs`、`os/src/fs/durable.rs` 及已有 `Journal`。QEMU 复用 `ch5b_fs_extensions` 父子写入、`ch5b_fs_extensions_read` 重启读回的入口形态，E3 评分单独写两个已创建的独立普通文件，不调用链接接口。场景 D 的并发写对照复用这组载荷。

**前置条件**　每轮主机从新镜像开始，共享一个挂载实例。`MockDisk` 分开记录易失写和稳定盘面，记录每次成功写的真实块号、提交头内容、每次 `flush` 和持久化结果。只有含 `0x3154_5557` 的 `journal_start` 块写为 `commit`，写入全零为 `clear`。日志条目从偏移 8 解码，每批要求 `1 ≤ count ≤ 24`、目标块号有效且无重复。初始化、创建文件、预触达、重启恢复均在计数窗之外。首个线程进入 `mount_with_yield` 提供的回调后只停一次，以通道通知控制方，控制方启动第二个真实写调用，取到第二写者结果后释放首线程，再等待首写者返回。回调与通道由主机测例提供，基座和学生文件系统无需增加评测钩子。通道每步等待上限 5 s，使用独立看门狗收尾。同步用事件，耗时不决定是否并发。

1. **成批提交与读隔离。** 在空文件 `a` 从偏移 0 追加 `a`，首线程按前置条件暂停。此刻日志无提交头，普通读仍返回 0 B。第二线程从偏移 1 追加 `b`，返回与首线程均为 `Ok(1)`。两笔共用一次 `commit`、一次 `clear` 与四次刷盘。用记录核实两笔数据都写入同一批日志，且成功返回时清头已刷盘。重挂载读出 `ab`。另用两个写者在第一次读取同一冷数据位图块完成后各停一次，双到达后释放，要求写入 `A`、`B` 各成功，断电前后用原始索引核对两个文件分配的数据块不同且内容正确。
2. **24 块及切批。** 预置 `a`、`b` 为不同 inode 表块上的普通文件，数据块物理集合互斥，全部位于直接指针范围。两份镜像分别给两文件预分配 `(11,11)` 和 `(11,12)` 个块，各文件原长度为 `k×512-1`。从镜像直接解析并验证映射，预先计算每笔写满 `k×512` 的目标集为 `k` 个既有数据块加其 inode 表块。写入填充值与旧盘内容不同，末字节扩展使 inode 长度确实变化。两笔目标集合并分别为 24、25 个不同块。以同一闸门顺序发写，24 块用一个 `commit` 且头中块号全集与预置图相同，25 块要先提交已有批次再提交剩余笔。头中目标块集合分别等于两笔的预期，所有成功写合计分别 4、8 次刷盘。两轮重挂载逐字节核对文件和 EOF。再单独对预分配 24 块且同样差 1 B 的文件发单笔写满，因目标集有 25 块须返回 `NoSpace`，无提交头且旧长度和旧数据保持。
3. **整批断电一致性。** 两线程对 `a`、`b` 各写 1 B，按 `4×2` 组合在第 1 至第 4 次刷盘处注入已持久化或未持久化的 `IoError::Device`。每轮两写者收到相同结果。第 1 次故障均为 `IoError::Device`，旧内容可读。第 2 至第 4 次故障均为 `IoError::RecoveryRequired`，该挂载后续读写受恢复栅栏约束。丢弃未刷盘写后重挂载，两文件须同时为旧或同时为新。第 1 次刷盘失败和第 2 次未落盘恢复旧值，第 2 次已落盘及第 3、4 次失败恢复新值。每轮同批只允许一个非空提交头写入尝试。
4. **实际 QEMU 合批。** 固定取 4 个有效轮。每轮 `fork` 后父子分别打开预置小文件，保留不同的打开文件对象。子进程发就绪消息后在放行管道等候，父进程收到就绪消息并确认子进程已进入管道等待。父进程预备好自己的描述符和载荷后，发一个放行字节并立即执行自己的写入。可信启动器让这两个任务独占写入窗口，基座在第一名写者于 64 内实际主动让出时给另一名已就绪写者一个真实运行机会。若另一名写者已在等待锁，则立即恢复首写者，由后续头块证据判断是否合批。门控不替代主动让出，不修改事务或文件系统锁。各写者在偏移 0 仅发一次小于 512 B 的非空 `write`，写入互异模式，不跨内核 4096 B 分段边界。用预置盘图核对每组有两个不同目标数据块。每轮用相同的镜像副本和载荷另做一份串行对照，前一笔返回后才发后一笔。两种路径均逐笔验返回及重启读回。测试启动、打开、就绪通知、关闭与回读在磁盘写计量窗口之外。窗口从放行前的 414 起始快照到两个 `write` 返回后的快照。

**断言与击穿点**　以 `N` 表示所有完整写入的事务数，`C` 表示只读 `Disk` 轨迹中的 `commit` 次数。有效窗口满足 `Δjournal_header_writes=C`、`clear=C`、`Δdev_flushes=4C`，物理头块的写入次数为 `2C`。串行对照必须 `C=N`，实际写头块 `2N` 次。每轮由闸门确认两个写者就绪，以只读调度/系统调用轨迹确认放行、调用入口及返回，以非空头中的块号确认同批覆盖两个目标文件。四个有效并发轮合计 `N=8`，要求 `C≤6`，即 `4C ≤ 3N`（物理头写相对成对串行对照至少降 25%），且存在双文件同批盘面证据。写者未就绪或采集丢失按公共规程记环境失败并补跑。就绪后全局独占锁使另一个写者无法加入，或每笔单独提交，触发 `no_group_commit` 或 `header_ratio`，这类结果不能以调度重试跳过。记录相同有效载荷下的总耗时和写吞吐，耗时无绝对门槛。参考实现的两笔合批在 414 上计一次提交，对应两次物理头写，与两笔串行的四次物理头写相比减半。`N5` 的强制单笔提交变体须在真实头写次数上失败。只有团队消融使用禁用合批的专用变体，OJ 的串行对照通过测试程序安排。

```text
[METRIC] case=ext4.e3 writes=8 journal_header_writes=4 physical_header_writes=8 serial_physical_header_writes=16 dev_flushes=16 max_host_group_blocks=24 crash_cases=8
[PASS] EXT4.E3
[FAIL] EXT4.E3 reason=no_group_commit
[SKIP] EXT4.E3 reason=not_selected
```

## 九、性能评测（附加题 +10 分）、团队消融与报告

### 9.1 测量口径

`UTtests/user/ch5b_lab3_perf.rs` 是客机程序，`easy-fs/tests/lab3_perf.rs` 是受保护的主机微基准。计时窗排除镜像制作、客机启动、挂载恢复和串口输出。用 syscall 169 或宿主单调时钟测时，标记来源。有效带宽为 `payload_bytes*1_000_000/(elapsed_us*1_048_576)` MiB/s，计时为 0 时用 `mib_s=na time_status=coarse_clock`。

预编译基线与团队消融每组各 5 轮冷启动，独立预热轮不计，各配对轮用相同镜像母本和种子。学生 OJ 每窗 1 个有效样本。重复数据汇总给出中位数、IQR 和样本 CV，`CV>0.20` 标记 `unstable`。可选 CSR 由隔离子进程探测。默认关闭 icount，QEMU 8.2 TCG 读数沿用 Lab 1 的 `tcg_host_ticks` 口径，不可比或不支持记 `na`，不影响分数。[Lab 1 OJ 工程记录 §1、§5、§9.1](../Lab1-进程管理/Lab1-OJ评测工程改动设计方案.md)

### `LAB3_PERF.P0` · 数据完整性（+2 分）

**文件、指导书与前置**　`UTtests/user/ch5b_lab3_perf.rs`、`easy-fs/tests/lab3_perf.rs`、`UTtests/grade_lab3.py`，指导书 §5.2。锁定计量环境、用例版本和适用场景表。

1. 客机收 A、B、C 路径查找及 C 大文件记录。C 查找 3 个深度，C 大文件含写/重启读。主机收 A 缓存和 B WAL 记录。每轮学生必做主键共 9 个。
2. 用 `case,engine,path,depth` 的适用字段和宿主 `rep` 唯一匹配。验证实际结束状态、输入长度、计数类型、时间单位和结果字段。团队消融与选做 D 单独归档。

**断言与击穿**　9 个主键完整，各恰好一次。拒绝静态结果、跨轮拼接及整套零测试。只核验时间记录的类型，耗时数值仅作观测。

```text
[METRIC] case=perf.p0 required=9 observed=9
[PASS] LAB3_PERF.P0
[FAIL] LAB3_PERF.P0 reason=metric_missing
```

### `LAB3_PERF.P1` · A，LRU 与 FIFO（+2 分）

**文件、指导书与前置**　`UTtests/user/ch5b_lab3_perf.rs`、`easy-fs/tests/lab3_perf.rs`，指导书 §4 第 2 关、§5.2。沿用 L2B 的固定母本、8 个热 FD、64 个冷 FD 和 primer 配置，基线来自 `baseline_lab3_fifo.bin`。

1. 客机完成预热并取起点。执行 64 轮，每轮读一个新冷文件 1 B，再各读 H00～H07 1 B，总计 576 个请求。校验每个返回值和字节。取 414 差值，按可信轨迹区分冷热数据与元数据。
2. 主机用原容量 16 重放 L2A 的热块保活序列，在已知逻辑缓存访问分母下计算 `hit_rate=(requests-dev_reads)/requests`。用同序列的官方 FIFO 对照记录机制差异。
3. 比较学生 R 和同镜像官方 FIFO 的 B，报告 `(B-R)/B`、热点回读次数和耗时比。

**断言与击穿**　客机热数据回读为 0、冷数据 64 次、`R<=80` 且 `5*R<=4*B`。主机满容重读后保留热块，真实计数支持命中率。模式位与时长不作为 LRU 证据，时间仅作观测。

```text
[METRIC] case=perf.a engine=qemu requests=576 dev_read_blocks=80 fifo_reads=180 hot_data_reads=0 cold_data_reads=64 elapsed_us=13000 data_ok=1
[METRIC] case=perf.a engine=host requests=18 dev_read_blocks=17 hits=1 hit_rate=0.055556 elapsed_us=0 data_ok=1
[PASS] LAB3_PERF.P1
[FAIL] LAB3_PERF.P1 reason=lru_no_device_saving
```

### `LAB3_PERF.P2` · B，直写与 WAL 写放大（+2 分）

**文件、指导书与前置**　`UTtests/user/ch5b_lab3_perf.rs`、`easy-fs/tests/lab3_perf.rs`，指导书 §4 第 3 关、§5.2。用 J3D 的预分配根目录文件，提前挂载与打开，窗内无创建、其他写入与回收。

1. 客机一次覆写 512 B，返回 512 后取结束快照。随后窗外重开检查数据。令 `m` 为有效提交头列出的不同原位目标数，包含实际数据块，核对日志槽与目标块数据。预编译直写基线跑相同操作，冻结 `off_write_blocks,off_flushes`。
2. 主机固定两个预分配的不同数据块，调用实际 `Journal::commit`，核验设备事件和最终镜像。直写对照由官方测试模型写两个原位块并 flush 一次。团队在同缓存策略下运行 `FS_WAL=off|on`。
3. 报告写块与刷盘差值、实际原位块数、写放大 `dev_write_blocks/off_write_blocks`、提交耗时与比值。

**断言与击穿**　客机 1 个非空头、1 次清头、`m` 个日志槽和 `m` 个原位目标，`dev_write_blocks=2*m+2`、`dev_flushes=4`，顺序同 J3D。主机两块用例 6 块写、4 次 flush，回读准确。通过实际写入轨迹排除直写和空刷盘，时间仅作同机对照。

```text
[METRIC] case=perf.b engine=qemu dirty=2 dev_write_blocks=6 dev_flushes=4 journal_header_writes=1 header_clears=1 off_write_blocks=2 off_flushes=1 elapsed_us=650 data_ok=1
[METRIC] case=perf.b engine=host dirty=2 dev_write_blocks=6 dev_flushes=4 journal_header_writes=1 off_write_blocks=2 off_flushes=1 elapsed_us=20 data_ok=1
[PASS] LAB3_PERF.P2
[FAIL] LAB3_PERF.P2 reason=wal_write_accounting
```

### `LAB3_PERF.P3` · C，深路径查找（+2 分）

**文件、指导书与前置**　`UTtests/user/ch5b_lab3_perf.rs`，指导书 §4 第 1 关、§5.2。可信母本预置 1、4、8 个目录分量的三条路径，末级同名文件分别保存不同的 1 B 标记。

1. 每个深度运行独立窗口。打开 32 次，绝对路径和相对路径各 16 次，分组前用 `chdir` 定位。每次校验 1 B 标记并关闭 FD。
2. 按深度输出 `opens,dev_read_blocks,elapsed_us,data_ok`，报告设备读数和每次路径访问耗时。

**断言与击穿**　每深度 `Δfs_open_cnt=32`，所有读长、标记及关闭结果正确。同名异值可击穿只看末段文件名的实现。时间仅作观测。

```text
[METRIC] case=perf.c_lookup engine=qemu depth=8 opens=32 dev_read_blocks=12 elapsed_us=900 data_ok=1
[PASS] LAB3_PERF.P3
[FAIL] LAB3_PERF.P3 reason=lookup_depth_mismatch
```

### `LAB3_PERF.P4` · C，跨块传输（+2 分）

**文件、指导书与前置**　`UTtests/user/ch5b_lab3_perf.rs`，指导书 §4 第 1、3 关和 §5.2。母本预分配 128 个数据块的 64 KiB 文件，清单记录直接、间接数据块号。两阶段共享同一 tmpfs 镜像。

1. 写程序预先打开文件，测量 16 次原始 4096 B write，每次返回 4096。字节 `i` 取 `(seed+131*i+17*(i/512))&255`，除法向下取整。窗外关闭并确认其正常结束。
2. 新 QEMU 挂载原镜像。读程序打开后独立记录 16 次 4096 B read，校验完整内容，窗外检查 EOF。统计实际 `dev_read_blocks`、`dev_write_blocks`、`dev_flushes`。用只读轨迹验证读和写两个窗口各覆盖 128 个已知数据块。
3. 按 65536 B 算带宽，报告 28 个直接块和 100 个一级间接数据块的覆盖。预读如果发生在窗内，将提早读取的块计入本窗。

**断言与击穿**　调用数、数据长度、EOF、盘块覆盖和逐字节校验均正确。只写头尾或在同一客机实例读回无法提供所需证据，时间仅展示。

```text
[METRIC] case=perf.c_bulk engine=qemu path=restart_read bytes=65536 calls=16 data_blocks=128 dev_read_blocks=131 dev_write_blocks=0 dev_flushes=0 elapsed_us=10000 mib_s=6.25 data_ok=1
[PASS] LAB3_PERF.P4
[FAIL] LAB3_PERF.P4 reason=bulk_payload_mismatch
```

### 9.2 D，选做性能数据

选中 E2/E3 时自动附加对应性能记录及图组。D 的观察不改变 P0～P4，也不另计附加分。

| 路径 | 对照及窗口 | 记录与解释 |
| --- | --- | --- |
| 预读 | 固定缓存和 WAL，复用 E2 非相邻物理块的文件。相同镜像下连续读三个 512 B 块，分窗口记录读 2 的末尾和读 3 需求阶段。团队分别禁用、启用预读，每种路径至少 5 轮 | 给出各次目标块读、需求窗口读数、总 `dev_read_blocks`、读取耗时和吞吐。同步预读可能把读请求提前，总读数可以保持相同 |
| 合批 | 固定 LRU/WAL，复用 E3 的预分配文件和固定父子写总量。强制串行和受控并发从相同母本分别起步，记录整个批次、正常返回和重启校验。串行提交数为写入笔数 N | 记录 N、有效非空头 C、全零清头、总写块、刷盘及吞吐。正常窗口 `dev_flushes=4*C`，物理头块写为 `2*C`。仅凭时间变短或写入笔数变少无法证明合批 |

```text
[METRIC] case=perf.d_ra path=readahead read2_next_data=1 read3_demand=0 dev_read_blocks=4 elapsed_us=850 data_ok=1
[METRIC] case=perf.d_group path=group writes=8 commits=4 journal_header_writes=4 header_clears=4 dev_flushes=16 elapsed_us=2400 data_ok=1
```

### 9.3 双轨运行与绘图

| 轨道 | 构建及运行 |
| --- | --- |
| 学生 OJ | `python3 UTtests/grade_lab3.py --oj --baseline-json /opt/oj/baselines/baseline_lab3_fifo.json`。仅编一次学生默认客机，主机执行对应默认实现的官方测试和规定测试夹具。A、B 读取同机的只读基线统计。起点的扁平文件系统可跑 A 和 B，C 的目录部分记 `not_applicable`。学生代码不得用于编译 FIFO 或直写对照 |
| 团队消融 | `python3 UTtests/bench_lab3.py --all --plot`，在 `lab3_answer` 编译 `FS_CACHE=fifo|lru` × `FS_WAL=off|on`。A 固定 WAL，B 固定缓存，C 按场景记录，D 仅在指定对照启用。团队在单独的选做复现或同一内核的串行/并发控制中对照预读、合批。旧算法消融组使用自己的适用判据 |
| 重绘 | `python3 UTtests/bench_lab3.py --from-raw reports/bench/lab3_raw.csv --plot`，从原始表与运行清单重新聚合，不重新构建或启动 QEMU |

基线二进制为 `baseline_lab3_fifo.bin`，来自 `lab3@539dd4ca` 与同版只读基座和程序，固定 FIFO + 直写。不混入答案文件。记录源码提交、评测版本、二进制和母本 SHA-256、设备参数、镜像版本、核绑定、种子及每轮原始读数。同机对标需要相同环境签名。缺失或不匹配时记基线设施错误。

`reports/bench/` 至少产出 `lab3_raw.csv`、`lab3_summary.csv`、`lab3_summary.json`、运行清单、原始日志和三张核心图。原始表主键含配置、引擎、场景、路径、深度与轮次。统计保留有效数量、失败、未适用、有数据但不稳定和不可用等状态。核心图为 FIFO/LRU 的命中率与设备读对照、直写/WAL 写块与 flush 对照，以及路径深度和跨块吞吐。D 适用时附加预读 I/O 迁移或合批提交次数与吞吐图。

### 9.4 实验报告（人工 5 分）

提交 `reports/lab3.md` 或 `reports/lab3.pdf`，记录环境、用例种子、命令与原始数据位置。

| 评分项 | 分值 | 验收证据 |
| --- | ---: | --- |
| 核心性能图 | 2 | 三张核心图、单位、计数窗口、同机对照配置和样本数。已实施选做时附相应 D 指标 |
| 机制分析 | 1 | 指导书例 1 给出路径逐段查找与淘汰轨迹。例 2 给出日志四阶段、提交头落盘前后和八种断电结果，标出真实实验观测 |
| 第六章三题 | 1 | 解释第二次 flush 报错为何要停止继续写、删除最后一个名字后为何保留已打开文件、Lab4 请求排队和同块读合并思路 |
| 代码与诚信 | 1 | 附 `git diff --stat`、核心改动和代码/数据来源、协作情况与诚信声明 |

选做分由扩展用例单列。未选做扩展时，完成三张核心图和三道思考题即可覆盖报告要求。

## 十、评测工程、覆盖与发布闸门

### 10.1 文件归属

OJ 从受保护官方源树建立临时工作目录，仅导入白名单的普通文件。使用固定副本覆盖下表，路径其余部分采用官方树。只读基座编译测试程序、观测、设备和脚本。学生实现通过 `BlockIo` 和正常系统调用入口被观测。

| 类别 | 路径与处理 |
| --- | --- |
| 学生白名单 | `easy-fs/src/durable.rs`、`easy-fs/src/durable/*`、`easy-fs/src/journal.rs`、`easy-fs/src/read_ahead.rs`、`easy-fs/src/layout.rs`、`easy-fs/src/lib.rs`、`os/src/fs/durable.rs`、`os/src/fs/mod.rs`、`os/src/syscall/fs.rs` |
| 强制覆写 · 内核 | `os/src/syscall/mod.rs`、`os/src/trap/mod.rs`、`os/src/disk.rs`、`os/src/config.rs`、`os/src/eval/`，以及官方同步、前序任务与内存观测入口 |
| 强制覆写 · 设备 API 和测试 | `easy-fs/src/block_io.rs`、`easy-fs/tests/`、`UTtests/`、`easy-fs-fuse/`、`user/`、`bootloader/`、各级 `Makefile`、Cargo manifests 与固定构建脚本 |
| 预接接口 | 两分支同步固定 5 参数分发和 414、4 页内核栈。在 `os/src/fs/durable.rs` 给 mkdir、chdir、unlink、add_link 提供返回 -1 的起点 stub。35/36/37 的 ABI 参数检查留在受保护分发层 |

官方测试构建使用 `CHAPTER=8 UT_TESTS=1` 与对应 Lab 3 官方构建默认值。共享 `UTtests/user/eval_abi.rs` 注入临时构建树的 `user/src/`，自研二进制源 `ch5b_*.rs` 注入 `user/src/bin/`。原上游 Git 子模块保持原状态。编译保留 `#![deny(missing_docs)]`、`#![deny(warnings)]`。Cargo 依赖、组件、目标和工具链预装入镜像。主机测试、镜像制作和内核构建均用离线依赖与官方预热缓存；选项以锁定清单记录。创建每个 `fs.img` 的临时根目录必须指向 tmpfs。多级及碎片化母本由课程发布的可信格式化夹具生成，支持使用已校验的固定镜像及其清单。

### 10.2 命令与兼容标记

| 命令 | 执行内容 |
| --- | --- |
| `python3 UTtests/test_flat_fs.py` | 起点环境检查，保留 `ch5b_flat_fs_probe` 与 `FLAT_FS PASS` |
| `python3 UTtests/test_fs.py` | 先运行原目录重启对，再运行必做专项，不启用选做 |
| `python3 UTtests/test_fs.py --legacy-only` | 原 `ch5b_fs_write` / `ch5b_fs_read` 双启动，保留 `FS_WRITE PASS` / `FS_READ PASS` |
| `python3 UTtests/test_fs.py --extensions` | 基础验收后附选做。保留 `ch5b_fs_extensions` / `ch5b_fs_extensions_read` 和 `FS_EXTENSIONS PASS` / `FS_EXTENSIONS_READ PASS`。和 `--legacy-only` 同用时只跑四个原程序 |
| `python3 UTtests/test_fs.py --stage <1|2|3>` | 只跑对应关的必做主机、客机用例。与 `--legacy-only` 互斥 |
| `cargo test --offline --manifest-path easy-fs/Cargo.toml --test journal_recovery` | 主机日志故障矩阵。不含扩展依赖。开发者在实现全部扩展后可运行整个 Cargo 测试集 |
| `python3 UTtests/grade_lab3.py --oj --baseline-json /opt/oj/baselines/baseline_lab3_fifo.json` | 运行 19 个必做子项及选中的扩展。保留 `team` 的四组消融给 `bench_lab3.py` |
| `python3 UTtests/check_no_leak_lab3.py` | 校验发布基座、题目默认编译和非法开关 |
| `python3 UTtests/negative_checks_lab3.py` | 在团队隔离副本验证 N1～N5 |

兼容模式保留脚本原有的 `<app>: PASS` 汇总。构建失败、测试未运行和已运行失败分别记录。各子项固定宿主选择器、用例版本、种子及镜像摘要，复用同一内核。若接受同一 QEMU 的多个独立用例，崩溃后以新镜像补跑未执行项。

### 10.3 零答案泄漏

1. 比较两分支 `os/src/eval/` 文件集合和每个文件字节，固定保护的 trap、disk、块设备 API 和测试文件与发布清单一致。源码扫描限题目生产代码，识别 LRU 命中提尾、有效 WAL 提交/恢复、目录解析和选做实体是否提前进入题目。允许原 FIFO、直写、预留日志区域、分发 stub、观测以及独立主机测试。
2. 从 `lab3` 构建预编译 FIFO/直写基线和学生默认发布环境。显式在起点编译 `FS_CACHE=lru`、`FS_WAL=on` 各一轮，应命中可识别的 `compile_error!`。禁止以依赖错误或语法错误冒充门禁。团队参考分支四组编译均须成功。`Makefile` 与官方 `build.rs` 传递并声明环境变量变更，校验合法值范围。
3. OJ 评测构建剥离提交者提供的 `FS_CACHE`、`FS_WAL` 以及可改变可信根的参数，只用正式默认值。容器只读挂载代码输入与基线，禁网，固定单核和资源限额。禁止将团队旧算法编译作为学生的对照来源。

### 10.4 五项定向错误注入

`UTtests/negative_checks_lab3.py` 对同一版参考实现逐项应用一个局部变体。运行前验证正向目标通过。核验目标子项出现预期机制失败，确认同套件的其余可执行项仍被运行及记录。结束使用工作副本还原变体，保留原始轨迹。构建失败、全局 panic、通用超时、非目标错误和追踪缺失都不能替代验收。

| 编号 | 定向变体 | 目标和预期失败 |
| --- | --- | --- |
| N1 | 缓存命中保持队列原位置，保留容量和读盘 | `FS_STAGE2.L2A reason=lru_wrong_victim`，3 槽模型将 10 而非 11 淘汰。客机 L2B 可补充检查热块回读 |
| N2 | 提交跳过日志槽与提交头，直接写原位后 flush | `FS_STAGE3.J3D reason=wal_disk_order`。读回即使正确，可信四阶段轨迹缺失 |
| N3 | 仍按 WAL 返回错误并清缓存，关闭进入恢复态后的访问栅栏 | `FS_STAGE3.J3C reason=recovery_fence_missing`。一次不确定提交后，新的 read、write 或 create 未按约定立即拒绝 |
| N4 | 去掉 chdir 对目标是否为目录的检查，保持正常 lookup | `FS_STAGE1.D1B reason=chdir_file_accepted`。普通文件可 lookup，调用 chdir 必须失败，原 cwd 必须可继续访问原哨兵。宿主归一化此首个错误原因 |
| N5 | 将合批实现改为每次单独提交，保留 WAL 阶段 | `EXT4.E3 reason=no_group_commit`。主机确定性重叠窗口产生两个非空提交头，有受控证据判负。负向命令显式选择 E3 |

### 10.5 成绩单

`reports/grade.json` 以 JSON 写入。使用 `items` 记录每项的 `id,name,score,max_score,status,reason,duration_s,engine,metrics`。其余字段如下。

| 字段 | 口径 |
| --- | --- |
| `auto_score` / `auto_max` | 必做功能与回归机评条目，满分 95 |
| `perf_bonus_score` / `perf_bonus_max` | 性能附加题 P0～P4（各 2 分），满分 10，不占总分 |
| `report_score` / `report_max` | 人工报告，满分 5，未评阅用 `null` |
| `bonus_score` / `bonus_max` | 三项独立选做附加，满分 20。未选或失败均得 0，状态分别为 skip 或 fail |
| `total_score` | 最终总分 `min(100, auto_score + report_score + perf_bonus_score + bonus_score)`，报告未评阅时用 `null` |
| `mechanism_metrics`、`time_metrics`、`performance_board` | 保存实际事件、判据、测时和同机可比数据，附配置、基线、样本数和来源 |
| `git_commit`、`baseline_id`、`env` | 提交版本、基线标识和环境清单指纹 |
| `grade_json_sha256` | 删除此字段后，用 UTF-8 JSON、递归键排序、`separators=(",",":")`、`ensure_ascii=False`、`allow_nan=False` 且无结尾换行求 SHA-256，再写入小写十六进制 |

基础设施中断将受影响项标为 `infra_error`、相应总分置 `null`，保留已完成的证据。人工报告或更正入库后重算摘要。发布前须取得参考必做 95 分、三个扩展共 20 分、原脚本标记、主机注入、QEMU 同镜像重启、N1～N5 和零泄漏门禁的实际证据。历史快照提供原行为和用例源码，本版规范中的阈值仍需随发布运行验证。
