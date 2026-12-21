# AhaCore

```text
    _    _            ____
   / \  | |__   __ _ / ___|___  _ __ ___
  / _ \ | '_ \ / _` | |   / _ \| '__/ _ \
 / ___ \| | | | (_| | |__| (_) | | |  __/
/_/   \_\_| |_|\__,_|\____\___/|_|  \___|
```

**AhaCore** 是一个基于 Rust 和 64 位 RISC-V 的教学型操作系统内核，也是一套以操作系统性能优化为主线的递进实验。名字取为 **Aha!**，是希望学生在实现内核时，获得恍然大悟的瞬间。

项目基于 LearningOS 的 [rCore-Tutorial](https://learningos.cn/rCore-Tutorial-Guide/) 第五章内核扩展。五个实验依次覆盖进程管理、内存管理、进程通信、文件系统和设备 I/O。

## 实验内容

| 实验 | 核心内容 | 实验指导 | 实验代码 | 参考实现 |
| --- | --- | --- | --- | --- |
| Lab 1 进程管理 | 抢占式多级反馈队列（MLFQ） | [指导书](docs/guides/lab1.md) | [题目](https://github.com/Snowed-night/AhaCore/tree/lab1) | [答案](https://github.com/Snowed-night/AhaCore/tree/lab1_answer) |
| Lab 2 内存管理 | 惰性分配、写时复制（COW）、共享零页、Clock 页面置换 | [指导书](docs/guides/lab2.md) | [题目](https://github.com/Snowed-night/AhaCore/tree/lab2) | [答案](https://github.com/Snowed-night/AhaCore/tree/lab2_answer) |
| Lab 3 进程通信 | 事件驱动等待、阻塞式管道、批量传输、匿名共享内存 | [指导书](docs/guides/lab3.md) | [题目](https://github.com/Snowed-night/AhaCore/tree/lab3) | [答案](https://github.com/Snowed-night/AhaCore/tree/lab3_answer) |
| Lab 4 文件系统 | 多级目录、混合索引、LRU、日志恢复、链接与预读 | [指导书](docs/guides/lab4.md) | [题目](https://github.com/Snowed-night/AhaCore/tree/lab4) | [答案](https://github.com/Snowed-night/AhaCore/tree/lab4_answer) |
| Lab 5 设备 I/O | 请求排队、同块读取合并、批量提交与通知合并 | [指导书](docs/guides/lab5.md) | [题目](https://github.com/Snowed-night/AhaCore/tree/lab5) | [答案](https://github.com/Snowed-night/AhaCore/tree/lab5_answer) |

各实验在上一实验参考实现的基础上逐步扩展。完整教学内核位于 [lab5_answer](https://github.com/Snowed-night/AhaCore/tree/lab5_answer)。

[内核设计](docs/design/README.md) · [增量贡献](docs/reference/sources.md) · [测试结果](docs/testing/README.md) · [跨内核性能对比](docs/testing/benchmarks/README.md)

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

从 [AhaCore 评测平台](https://seclog.91666.icu:60000/?lab=proc) 或下表下载**完整评测包**，解压到独立目录，按[本地评测指南](docs/testing/local-judge-commands.md)准备构建依赖。以下命令在解压后的根目录执行。包名沿用旧编号，请按实验名称选择。

| 评测平台 | 完整评测包 | 第 1 关测试 | 平台提交文件 |
| --- | --- | --- | --- |
| [Lab 1 进程管理](https://seclog.91666.icu:60000/?lab=proc) | [lab1-judge.zip](tools/local-judge/starters/lab1-judge.zip) | `make judge JUDGE_ARGS="--only MLFQ_STAGE1"` | `submit_proc.zip` |
| [Lab 2 内存管理](https://seclog.91666.icu:60000/?lab=mm) | [mm-judge.zip](tools/local-judge/starters/mm-judge.zip) | `make judge JUDGE_ARGS="--only MM_STAGE1"` | `submit_mm.zip` |
| [Lab 3 进程通信](https://seclog.91666.icu:60000/?lab=ipc) | [lab2-judge.zip](tools/local-judge/starters/lab2-judge.zip) | `make judge JUDGE_ARGS="--only IPC_STAGE1"` | `submit_ipc.zip` |
| [Lab 4 文件系统](https://seclog.91666.icu:60000/?lab=fs) | [lab3-judge.zip](tools/local-judge/starters/lab3-judge.zip) | `make judge JUDGE_ARGS="--only FS_STAGE1"` | `submit_fs.zip` |
| [Lab 5 块设备 I/O](https://seclog.91666.icu:60000/?lab=io) | [lab4-judge.zip](tools/local-judge/starters/lab4-judge.zip) | `make judge JUDGE_ARGS="--only IO_STAGE1"` | `submit_io.zip` |

```bash
make judge          # 完整评测，结果写入 local_grade.json
make judge-watch    # 保存源码后自动测试，按 q 退出
make pack           # 重新完整评测并生成提交包
```

直接使用 Git 分支开发时，按[分支回归测试](docs/testing/README.md#分支回归测试)运行 `UTtests/` 下的脚本。[各实验测试报告](docs/testing/reports/00-总览与测试结果速查.md)收录功能验证和性能对照数据。

## 分支说明

| 分支 | 用途 |
| --- | --- |
| `main` | 基线内核，提供 Stride 调度、`spawn`、匿名映射和时间查询 |
| `develop` | 内核功能集成与回归验证 |
| `lab1` 至 `lab5` | 各实验的起始代码 |
| `lab1_answer` 至 `lab5_answer` | 各实验的参考实现 |
| [`oscomp-rv64-lab5`](https://github.com/Snowed-night/AhaCore/tree/oscomp-rv64-lab5) | 基于 Lab 5 的 RV64 国赛适配内核，支持 Linux 兼容性评测 |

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
