# AhaCore

杭州电子科技大学 · 愚人众先遣队　｜　2026 年操作系统设计赛华东区域赛 · OS 原理赛道 · 完整实验设计方向

**[答辩 PPT](PPT/AhaCore.pptx)　[实验教学与评测平台](https://seclog.91666.icu:60000/?lab=proc)　[完整内核源码](https://github.com/Snowed-night/AhaCore/tree/lab5_answer)　[设计文档 PDF](docs/设计文档/AhaCore-设计文档.pdf)　[实验指导书](docs/实验指导书/README.md)　[测试报告](docs/内核测试/reports/00-总览与测试结果速查.md)**

[项目概述](#项目概述) · [主要工作](#主要工作) · [性能测试](#性能测试) · [项目结构](#项目结构) · [环境与运行](#环境与运行) · [项目文档](#项目文档)

## 项目概述

**AhaCore 是一个基于 rCore 扩展与改进、以性能优化为主线的教学型操作系统内核。** 本项目从 rCore-Tutorial 第五章内核出发，将内核的设计、实现与优化过程组织为五套递进式实验，并配套开发了支持公网访问的实验教学与测评平台。

**内核方面**，我们围绕操作系统五大核心模块开展增量开发。

- **进程管理**：实现stride，抢占式多级反馈队列，并可切换调度方法。
- **内存管理**：实现惰性分配、写时复制、共享零页与 Clock 页面置换，减少冗余内存分配与数据复制。
- **进程通信**：引入事件驱动的阻塞唤醒机制，结合管道原子短写、批量传输与共享内存，提高通信效率。
- **文件系统**：扩展多级目录与文件链接机制，引入 LRU 块缓存、顺序预读及事务日志，兼顾访问性能与崩溃一致性。
- **设备 I/O**：在中断驱动基础上实现请求排队、同块并发读取合并及批量提交通知，减少重复设备访问与交互开销。

此外，内核内置运行数据采集机制，配套多种算法的性能对照测试，支持对内核优化效果进行量化分析。

**平台方面**，我们集成了在线实验指导、本地自测、自动评测、性能排行、学情画像与智能助教，支持从原理学习、代码实现、功能验证到性能分析与自主优化的全过程教学。

![AhaCore 系统架构](docs/设计文档/assets/00_系统架构.png)

## 主要工作

### 教学内核与实验设计

AhaCore 使用 Rust 开发，运行于 QEMU virt 单核 RV64 平台。团队沿用 rCore 第五章的启动、分页和进程管理框架，修复了用户堆边界问题，补充了直接创建进程（`spawn`）、时间查询、Stride 调度和匿名内存映射，形成 [AhaCore 基线内核](https://github.com/Snowed-night/AhaCore/tree/main)。

后续实验依次继承上一实验的参考实现。团队在实验之间完成多线程、同步原语、文件系统和设备驱动的移植与适配，将各阶段的核心算法作为实验任务。五个实验共设 **16 个必做关卡**，既可连续开展，也可独立使用。

| 实验 | 实现要点 | 实验材料 |
| --- | --- | --- |
| [Lab 1 · 进程管理](https://seclog.91666.icu:60000/?lab=proc) | 三级就绪队列按实际 CPU 用时扣减配额。主动让出保留余额，被抢占后回到原队列队首，每约 200 ms 提升低层就绪任务。 | [指导书](docs/实验指导书/lab1.md) · [题目](https://github.com/Snowed-night/AhaCore/tree/lab1) · [答案](https://github.com/Snowed-night/AhaCore/tree/lab1_answer) |
| [Lab 2 · 内存管理](https://seclog.91666.icu:60000/?lab=mm) | 匿名页首次读取时共享零页，写入时分配私有页帧。用户缺页与内核写回共用权限检查，换出页按需从交换盘读回。 | [指导书](docs/实验指导书/lab2.md) · [题目](https://github.com/Snowed-night/AhaCore/tree/lab2) · [答案](https://github.com/Snowed-night/AhaCore/tree/lab2_answer) |
| [Lab 3 · 进程通信](https://seclog.91666.icu:60000/?lab=ipc) | 单次不超过 64 字节的管道写入保证不与其他写者交错。父子进程通过共享页传输数据，以两条管道分别通知数据就绪和读取完成。 | [指导书](docs/实验指导书/lab3.md) · [题目](https://github.com/Snowed-night/AhaCore/tree/lab3) · [答案](https://github.com/Snowed-night/AhaCore/tree/lab3_answer) |
| [Lab 4 · 文件系统](https://seclog.91666.icu:60000/?lab=fs) | 通过目录项和混合索引定位文件数据。LRU 管理已提交块，重做日志保障多块更新。挂载时重放已提交但尚未写完的事务。 | [指导书](docs/实验指导书/lab4.md) · [题目](https://github.com/Snowed-night/AhaCore/tree/lab4) · [答案](https://github.com/Snowed-night/AhaCore/tree/lab4_answer) |
| [Lab 5 · 设备 I/O](https://seclog.91666.icu:60000/?lab=io) | 同块读请求共用完成结果，读失败时唤醒全部等待者。同一事务阶段的写请求按可用描述符分批发布，每批通知设备一次。 | [指导书](docs/实验指导书/lab5.md) · [题目](https://github.com/Snowed-night/AhaCore/tree/lab5) · [答案](https://github.com/Snowed-night/AhaCore/tree/lab5_answer) |

五个实验共用一套内核接口。内存管理实验区分私有映射和共享映射，进程通信实验在此基础上实现共享内存。文件系统按事务阶段组织块写入，设备驱动在同一阶段内合并通知，保留日志提交与恢复所需的刷盘顺序。

[实验设计记录](docs/实验设计记录/README.md) · [核心工作与上游来源](docs/核心工作与上游来源/README.md) · [内核开发记录](https://github.com/Snowed-night/AhaCore/commits/lab5_answer/)

### 实验教学与评测平台

[实验工作台](https://seclog.91666.icu:60000/?lab=proc)将实验资料、源码提交和评测结果集中在同一页面。学生从在线指导书进入实验，在本地按关卡验证代码，再由服务器在统一环境下复评。平台分别保存功能与性能的最佳有效提交，支持从学情画像回溯到具体测试项和源码版本。

[![AhaCore 实验工作台，展示实验目录、课程进度、实验资料与成绩](docs/设计文档/assets/portal.png)](https://seclog.91666.icu:60000/?lab=proc)

| 功能 | 实现内容 |
| --- | --- |
| 在线实验指导 | 将实验原理、机制图示、代码修改位置、分关任务和验收标准整合到各实验的在线指导书中。 |
| 本地自测 | 提供完整实验环境包，支持按关卡或用例测试、保存源码后自动重测，以及三级调试提示。 |
| 自动评测 | 接收源码或本地打包结果，在统一的 QEMU 环境中复评，记录用例结果、失败原因和性能数据。 |
| 性能排行 | 功能分与性能分独立计算。必做功能满分且性能数据有效的实现可参与性能排名，五项实验共设 25 个性能指标，每个指标最高 20 分。 |
| 学情画像 | 根据五项实验的已核验结果展示各模块的掌握情况，关联未通过的测试项、性能薄弱项与对应提交。 |
| 智能助教 | 支持在指导书中划词提问。助教「阿哈」结合当前章节、评测结果和学生本人的源码改动提供排查建议。 |
| 实验报告 | 根据评测记录生成包含功能明细、性能图表和指标分析的报告，支持 Word、Markdown 和 HTML 导出。 |

[实验工作台](https://seclog.91666.icu:60000/?lab=proc) · [在线指导书](https://seclog.91666.icu:60000/guides/lab2/guide.html) · [评测规则](docs/实验评测机/README.md) · [本地评测机源码](tools/local-judge/)

<details>
<summary><strong>平台展示 · 学情画像、性能排行与智能助教</strong></summary>

#### 学情画像

画像按照五个内核模块汇总已核验成绩。学生可以从各维度进入复盘列表，查看未通过的功能项和得分偏低的性能指标。画像用于分析学习情况，不参与课程总分计算。

![五维学情画像及复盘入口](docs/设计文档/assets/portrait.png)

#### 性能排行

排行榜同时展示每项指标的实测值与折算得分，便于比较不同实现的响应时间、调度开销和吞吐量。

![进程管理实验性能榜及五项指标](docs/设计文档/assets/scores.png)

#### 智能助教

<img src="docs/设计文档/assets/aha.png" alt="阿哈实验助手" width="92" align="right">

实验助手「阿哈」支持在指导书中划词提问，也可根据提交详情中的失败用例和本人源码差异给出逐级提示。助教提供原理解释和排查建议，评测程序独立判分。

[平台设计与实现](docs/设计文档/README.md#第-7-章-实验教学与评测平台) · [在线实验指导书](https://seclog.91666.icu:60000/guides/lab2/guide.html)

</details>

### 内核运行数据采集与性能对照

内核内置[运行数据采集模块](https://github.com/Snowed-night/AhaCore/tree/lab5_answer/os/src/eval)，记录进程调度、缺页处理、页帧分配、管道复制、缓存访问与设备请求等事件。测试程序固定工作负载，切换调度策略、页面置换算法、缓存淘汰策略或设备提交方式，同时统计内核事件和应用层耗时。

## 性能测试

五项实验的参考实现均通过全部 **72 项必做功能测试**，功能分各为 **100/100**。Lab 4 的文件链接、顺序预读和批量事务提交三项选做测试也全部通过。[功能测试与评分记录](docs/内核测试/reports/00-总览与测试结果速查.md)

### 内核优化效果

测试环境为 AMD Ryzen 9 7945HX、WSL2 Ubuntu、QEMU 8.2.2 TCG 和单核 RV64。每组配置运行 10 轮，以下列出各轮测量结果的中位数。

| 实验 | 固定负载与指标 | 对照结果 |
| --- | --- | --- |
| 进程管理 | 长短任务混合运行，短任务首次获得 CPU 的平均等待时间 | RR 38.33 ms，Stride 8.74 ms，MLFQ **8.59 ms** |
| 内存管理 | 父进程预写 1,024 页，子进程执行新程序，统计创建到回收的耗时 | 立即复制 7.64 ms，COW **2.57 ms**，直接 `spawn()` **0.70 ms** |
| 内存管理 | 驻留阈值 64 页，连续 16 批交替访问热点页与新页 | 热点页累计换入次数由 FIFO 的 16 次降至 Clock 的 **8 次** |
| 进程通信 | 每次传输 4 KiB，共传输 256 KiB，接收方校验后确认 | 管道 25.81 MiB/s，共享内存 **50.32 MiB/s**，约为原来的 **1.95 倍** |
| 文件系统 | 相同的 576 次读取，统计实际从设备读取的块数 | FIFO 180 块，LRU **80 块**，减少 **55.6%** |
| 设备 I/O | 写入 32 KiB，统计驱动通知设备的次数 | 逐项通知 257 次，合并通知 **145 次**，减少 **43.6%** |
| 设备 I/O | 4 个线程同时读取同一未缓存盘块 | 合并前发出 4 次设备读请求，合并后仅需 **1 次** |

[测试条件与版本](docs/内核测试/lab-benchmarks/README.md) · [逐轮数据](docs/内核测试/lab-benchmarks/measurements.csv) · [设备事件记录](docs/内核测试/lab-benchmarks/device-events.csv)

### 跨内核性能对比

AhaCore 教学版与 rCore、xv6 采用相同的负载逻辑，每个配置独立冷启动 10 次。进程测试覆盖不同地址空间大小和子进程写入比例，管道测试同时保留原容量和等容量两组对照。

| 测试条件 | AhaCore | rCore ch5 | rCore ch9 | xv6-riscv |
| --- | ---: | ---: | ---: | ---: |
| 父进程预写 4 MiB，子进程不改写，创建至回收 | **1.087 ms** | 3.933 ms | 4.323 ms | 19.467 ms |
| 父进程预写 1 MiB，子进程改写一半页面，创建至回收 | 1.995 ms | **0.810 ms** | 0.941 ms | 5.400 ms |
| 管道单次请求 4 KiB，共传输 256 KiB | **44.55 MiB/s** | 未参测 | 9.53 MiB/s | 1.06 MiB/s |

将 rCore ch9 的管道容量从 32 B 扩大至与 AhaCore 相同的 512 B 后，其吞吐量为 28.61 MiB/s。等容量下，AhaCore 的管道吞吐量为 rCore ch9 的 **1.56 倍**。

[跨内核测试报告](docs/内核测试/benchmarks/README.md) · [逐次数据](docs/内核测试/benchmarks/raw.csv) · [复现脚本](docs/内核测试/benchmarks/reproduce/README.md)

<details>
<summary><strong>RV64 国赛测例兼容性测试（独立适配版）</strong></summary>

项目另设 [Linux ABI 适配分支](https://github.com/Snowed-night/AhaCore/tree/oscomp-rv64-lab5)。本地候选版按公开规则分批复算，原始入口得到 **1,101.06 分**，为 Basic 脚本补执行权限后得到 **1,285.06 分**。部分分项复用已有记录，未提交国赛评测平台，不能作为官方比赛成绩或排名。[复算条件和分项数据](docs/内核测试/README.md#2-国赛-rv64-兼容性评测)

</details>

## 项目结构

`main` 保存基线内核、[项目文档](docs/README.md)、[演示文稿](PPT/)和[本地评测机](tools/local-judge/)，`lab1`～`lab5` 为实验题目分支，`lab1_answer`～`lab5_answer` 为参考实现分支。完整教学内核位于 [`lab5_answer`](https://github.com/Snowed-night/AhaCore/tree/lab5_answer)，`develop` 用于内核集成和回归验证。

<details>
<summary><strong>完整教学内核代码树</strong></summary>

```text
AhaCore/
├── os/
│   └── src/
│       ├── main.rs          # 内核入口
│       ├── banner.txt       # 启动横幅
│       ├── mm/              # 页表、页帧与地址空间
│       ├── task/            # 进程、线程、调度与等待队列
│       ├── trap/            # 异常、中断与上下文切换
│       ├── syscall/         # 系统调用分发
│       ├── eval/            # 调度、内存、通信与 I/O 事件采集
│       ├── sync/            # 锁、信号量与条件变量
│       ├── fs/              # 文件描述符、管道与文件系统接口
│       └── disk.rs          # VirtIO 块设备驱动
├── easy-fs/                 # 文件系统与主机端机制测试
├── easy-fs-fuse/            # 文件系统镜像构建工具
├── third_party/             # 随仓库提供的 VirtIO 驱动源码
├── bootloader/              # RustSBI 固件及来源记录
├── user/                    # 上游用户程序子模块
├── UTtests/                 # AhaCore 的 QEMU 测试与用户态测例
└── docs/                    # 实验指导与上游课程说明
```

</details>

## 环境与运行

### 内核构建

以下以 Lab 1 参考实现为例。开发环境为 Linux 或 WSL Ubuntu，依赖 Git、Make、Python 3、Rustup 和 QEMU RISC-V。Rust 组件和编译目标由 [rust-toolchain.toml](rust-toolchain.toml) 指定。

```bash
git clone https://github.com/Snowed-night/AhaCore.git
cd AhaCore
git switch lab1_answer
git submodule update --init --recursive
cargo +nightly-2024-05-02 install cargo-binutils --version 0.4.0 --locked
make build
make run
```

进入 QEMU 后可在 `>>` 提示符中运行 `ch5b_usertest`。按 `Ctrl+A`，再按 `X` 退出。Lab 2 的换页测试单独挂载临时交换盘。Lab 4 和 Lab 5 的磁盘测试由脚本构建并挂载临时镜像。

在 `main` 分支使用 Docker 时，运行 `make build_docker` 构建开发镜像，运行 `make docker` 进入容器。容器配置见 [`.devcontainer/`](.devcontainer/)。

在 `lab1_answer` 上，编译时可用 `SCHED_ALGO=rr`、`SCHED_ALGO=stride`、`SCHED_ALGO=mlfq` 选择调度器。

### 本地评测

[实验教学与评测平台](https://seclog.91666.icu:60000/?lab=proc)提供五个实验的完整评测包。以下以内存管理实验为例，命令在解压目录内执行，首次运行前需按[本地评测指南](docs/实验评测机/local-judge-commands.md)准备依赖。

```bash
unzip lab2-judge.zip -d ahacore-lab2
cd ahacore-lab2
make judge JUDGE_ARGS="--only MM_STAGE2"    # 写时复制测试
make judge                                  # 全量评测
make pack                                   # 重新评测并生成 submit_mm.zip
```

[五个实验的下载包与提交文件](docs/实验指导书/README.md) · [分关测试命令](docs/实验评测机/README.md#本地评测与提交) · [原生回归测试](docs/内核测试/README.md#分支回归测试)

## 项目文档

[项目答辩 PPT](PPT/AhaCore.pptx) · [系统架构与实验介绍 PPT](PPT/AhaCore-系统架构与实验介绍.pptx)

| 目录 | 内容 |
| --- | --- |
| [设计文档](docs/设计文档/README.md) | 内核架构、关键机制、评测平台与性能分析，[设计文档 PDF](docs/设计文档/AhaCore-设计文档.pdf) |
| [实验设计记录](docs/实验设计记录/README.md) | 五项实验的设计依据、算法选择和版本差异 |
| [实验指导书](docs/实验指导书/README.md) | 实验原理、任务说明、代码指导与验收标准 |
| [实验评测机](docs/实验评测机/README.md) | 评测环境、测试用例、评分规范和提交方法 |
| [内核测试](docs/内核测试/README.md) | 功能回归、算法对照、跨内核测试和 RV64 兼容性验证 |
| [核心工作与上游来源](docs/核心工作与上游来源/README.md) | 基线版本、团队增量、开发记录与上游许可 |

## 致谢与许可

感谢 rCore、LearningOS 和相关开源项目的开发者。AhaCore 以 LearningOS 训练营 `ch5` 为开发起点，用户程序作为子模块引入。[基线提交](https://github.com/Snowed-night/AhaCore/tree/1480adce36ca2c85e2d1b20d2d6f5c2458203c2c) · [上游用户程序与测例](https://github.com/LearningOS/rCore-Tutorial-Test)

- 内核源码采用 [GNU GPL v3](LICENSE)。
- AhaCore 原创实验文档采用 [CC BY-SA 4.0](LICENSE-DOCS.md)。
- 第三方组件及引用材料遵循各自的许可。RustSBI 的版本和构建参数见 [固件来源记录](bootloader/rustsbi-qemu.toml)。
