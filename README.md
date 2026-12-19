# AhaCore

```text
    _    _            ____
   / \  | |__   __ _ / ___|___  _ __ ___
  / _ \ | '_ \ / _` | |   / _ \| '__/ _ \
 / ___ \| | | | (_| | |__| (_) | | |  __/
/_/   \_\_| |_|\__,_|\____\___/|_|  \___|
```

**AhaCore** 是一个基于 Rust 和 64 位 RISC-V 的教学型操作系统内核，也是一套以操作系统性能优化为主线的递进实验。名字取为 **Aha!**，是希望学生在读懂上下文切换、写缺页处理或日志恢复时，获得恍然大悟的瞬间。

项目从 LearningOS 的 `ch5` 内核起步。学生依次实现进程管理、内存管理、进程通信、文件系统与设备 I/O，再用对照测试观察每项机制改变了哪些行为。[rCore-Tutorial-Guide](https://learningos.cn/rCore-Tutorial-Guide/)

## 华东区域赛 · OS 原理赛道

[设计与开发过程](docs/east/design.md) · [参照版本与增量贡献](docs/east/sources.md) · [实测数据与复现](docs/east/testing.md) · [跨内核性能对比](docs/east/benchmarks/README.md) · [AI 辅助记录](docs/east/sources.md#ai) · [完整教学内核](https://github.com/Snowed-night/AhaCore/tree/lab5_answer)

本仓库按完整实验设计组织。**`main` 保存基线内核与五份指导书，`lab5_answer` 包含完成全部实验后的内核。** 每个实验都有可启动的题目分支和独立参考实现。团队预先接入上游基础设施，学生实现核心算法并通过对照测试解释结果。

| 实验负载 | 教学分支实测 |
| --- | --- |
| 主动让出、配额耗尽与高优先级抢占 | 同级轮转、累计用时与降级、抢占与提升三阶段检查均通过 |
| 申请 1,024 页、读 512 页、写 1 页 | 私有驻留数据页从 0 变为 1，读阶段只共享零页 |
| 64 页驻留阈值下重复访问热点页 | 指定序列中，FIFO 额外换入 1 次，Clock 为 0 次 |
| 多线程、多进程分别写入 63 和 64 字节的管道记录 | 每组 64 条，4 组均未发现交错记录 |
| 修改两个目标块并模拟断电 | 日志模式需要 6 次块写、4 次刷盘。恢复后保留完整旧版或新版 |
| 同一批量写负载，共 257 个设备请求 | 合并通知后从 257 次降到 145 次，减少 43.58% |

上述结果来自单核 QEMU 和文件系统主机测试。[RV64 国赛兼容性评测](docs/east/testing.md)另列增强分支的本地复算、运行条件与未通过范围。

跨内核对比覆盖 rCore ch5、rCore ch9、xv6-riscv、Linux RV64 和 CosmOS。AhaCore 教学版和 rCore ch9 在同为 512 B 管道、用 4 KiB 请求传输 256 KiB 的条件下，吞吐量分别为 **44.55 和 28.61 MiB/s**。报告包含五个实验的算法对照、分组配置与原始日志。

## 实验内容

| 实验 | 核心内容 | 实验指导 | 实验代码 | 参考实现 |
| --- | --- | --- | --- | --- |
| Lab 1 进程管理 | 抢占式多级反馈队列（MLFQ） | [指导书](docs/east/lab1.md) | [题目](https://github.com/Snowed-night/AhaCore/tree/lab1) | [答案](https://github.com/Snowed-night/AhaCore/tree/lab1_answer) |
| Lab 2 内存管理 | 惰性分配、写时复制（COW）、共享零页、Clock 页面置换 | [指导书](docs/east/lab2.md) | [题目](https://github.com/Snowed-night/AhaCore/tree/lab2) | [答案](https://github.com/Snowed-night/AhaCore/tree/lab2_answer) |
| Lab 3 进程通信 | 事件驱动等待、阻塞式管道、批量传输、匿名共享内存 | [指导书](docs/east/lab3.md) | [题目](https://github.com/Snowed-night/AhaCore/tree/lab3) | [答案](https://github.com/Snowed-night/AhaCore/tree/lab3_answer) |
| Lab 4 文件系统 | 多级目录、混合索引、LRU、日志恢复、链接与预读 | [指导书](docs/east/lab4.md) | [题目](https://github.com/Snowed-night/AhaCore/tree/lab4) | [答案](https://github.com/Snowed-night/AhaCore/tree/lab4_answer) |
| Lab 5 设备 I/O | 请求排队、同块读取合并、批量提交与通知合并 | [指导书](docs/east/lab5.md) | [题目](https://github.com/Snowed-night/AhaCore/tree/lab5) | [答案](https://github.com/Snowed-night/AhaCore/tree/lab5_answer) |

每个实验的题目分支以前一实验的参考实现为基础。最终参考内核位于 `lab5_answer`，支持单核上的抢占式多线程调度、进程通信、同步互斥、事务文件系统及中断驱动 I/O。

指导书中的 Rust 代码块采用简化签名和步骤式伪代码。切换分支前可在浏览器中打开指导书。若希望复核某一实验的增量，参阅[题目与答案差异表](docs/east/design.md)。

## 代码树

以下为 `lab5_answer` 的主要目录。各题目分支随实验进度逐步引入相应模块。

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

## 实验环境

| 项目 | 配置 |
| --- | --- |
| 架构与语言 | RISC-V 64、Rust |
| 平台与固件 | 单核 QEMU virt、RustSBI |
| 工具链 | `nightly-2024-05-02`、`cargo-binutils 0.4.0` |

在 Linux 或 WSL Ubuntu 中安装 Git、Make、Python 3、Rustup 和 QEMU RISC-V。Rust 组件和编译目标由 [rust-toolchain.toml](rust-toolchain.toml) 指定。

## 构建与运行

```bash
git clone https://github.com/Snowed-night/AhaCore.git
cd AhaCore
git switch lab1
git submodule update --init --recursive
cargo +nightly-2024-05-02 install cargo-binutils --version 0.4.0 --locked
make build
make run
```

进入 QEMU 后可在 `>>` 提示符中运行 `ch5b_usertest`。按 `Ctrl+A`，再按 `X` 退出。Lab2 的换页测试单独挂载临时交换盘。Lab4、Lab5 的磁盘测试由脚本构建并挂载临时镜像。

## 实验评测

在对应分支的仓库根目录执行。`UTtests/` 是评测入口，`UTtests/user/` 存放自有用户态测例。

| 实验 | 分支 | 命令 |
| --- | --- | --- |
| 基线内核 | `main` | `python3 UTtests/test_baseline.py` |
| Lab 1 MLFQ | `lab1_answer` | `python3 UTtests/test_lab1.py --stage 3` |
| Lab 2 内存管理 | `lab2_answer` | `python3 UTtests/test_cow.py`、`python3 UTtests/test_vm.py`、`python3 UTtests/test_vm.py --fifo` |
| Lab 3 进程通信 | `lab3_answer` | `python3 UTtests/test_ipc.py` |
| Lab 4 题目基线 | `lab4` | `python3 UTtests/test_flat_fs.py` |
| Lab 4 文件系统 | `lab4_answer` | `python3 UTtests/test_fs.py --extensions` |
| Lab 5 设备 I/O | `lab5_answer` | `python3 UTtests/test_io.py` |

Lab4 的主机端测试通过 `cargo test --manifest-path easy-fs/Cargo.toml` 运行。各关的验收条件和选做测试见上表对应的实验指导书。

## 分支说明

| 分支 | 用途 |
| --- | --- |
| `main` | 基线内核，提供 Stride 调度、`spawn`、匿名映射和时间查询 |
| `develop` | 内核功能集成与回归验证 |
| `lab1` 至 `lab5` | 各实验的起始代码 |
| `lab1_answer` 至 `lab5_answer` | 各实验的参考实现 |
| `oscomp-rv64-lab5`、`oscomp-rv64-enhanced` | 独立的 Linux 兼容性评测版本，不参与学生实验 |

## 相关资源

- [rCore-Tutorial-Guide](https://learningos.cn/rCore-Tutorial-Guide/)
- [rCore-Tutorial-Book-v3](https://rcore-os.github.io/rCore-Tutorial-Book-v3/)
- [Operating Systems: Three Easy Pieces（OSTEP）](https://pages.cs.wisc.edu/~remzi/OSTEP/)
- [MIT 6.1810: Operating System Engineering](https://pdos.csail.mit.edu/6.1810/)
- [VirtIO Drivers](https://github.com/rcore-os/virtio-drivers)

## 致谢与许可

感谢 rCore、LearningOS 和相关开源项目的开发者。内核和构建代码基于 LearningOS 的训练营 `ch5`，用户程序作为子模块引入。[基线提交](https://github.com/Snowed-night/AhaCore/tree/1480adce36ca2c85e2d1b20d2d6f5c2458203c2c) · [上游用户程序与测例](https://github.com/LearningOS/rCore-Tutorial-Test)

- 内核源码采用 [GNU GPL v3](LICENSE)。
- AhaCore 原创实验文档采用 [CC BY-SA 4.0](https://github.com/Snowed-night/AhaCore/blob/main/LICENSE-DOCS.md)。
- 第三方组件及引用材料遵循各自的许可。RustSBI 的版本和构建参数见 [固件来源记录](bootloader/rustsbi-qemu.toml)。
