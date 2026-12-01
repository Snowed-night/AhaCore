## 
```text
 _   _ _____
| | | |_   _|___ ___  _ __ ___
| | | | | |/ __/ _ \| '__/ _ \
| |_| | | | (_| (_) | | |  __/
 \___/  |_|\___\___/|_|  \___|

```

UTcore 是一套以 [LearningOS rCore](https://learningos.cn/rCore-Tutorial-Guide/index.html) 的 `ch5` 为上游的操作系统内核实验。

实验指导：[第五章练习](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)  
用户程序和基础测例：[LearningOS/rCore-Tutorial-Test](https://github.com/LearningOS/rCore-Tutorial-Test)

## 上游内核已有内容

| 模块 | 已实现内容 | 主要代码位置 |
| --- | --- | --- |
| 启动与初始化 | RustSBI 引导，进入内核，初始化内存、异常处理和首个进程 | `entry.asm`、`main.rs` |
| 异常与系统调用 | 保存和恢复用户现场，分发系统调用，处理时钟中断及用户程序异常 | `trap/`、`syscall/` |
| 虚拟内存 | Sv39 三级页表，独立用户地址空间，读、写、执行和用户访问权限 | `mm/page_table.rs`、`mm/memory_set.rs` |
| 物理内存 | 物理页帧分配、清零和回收，通过 `FrameTracker` 管理页面生命周期 | `mm/frame_allocator.rs` |
| 内核堆 | 为内核中的动态容器和对象提供内存分配 | `mm/heap_allocator.rs` |
| 用户堆 | `sbrk` 调整堆边界，增长时分配页面，收缩时解除映射并回收页面 | `task/task.rs`、`mm/memory_set.rs` |
| 进程管理 | PID 分配、独立内核栈、父子关系；`fork` 立即复制用户页面，`exec` 替换程序，`exit/waitpid` 完成退出和回收 | `task/`、`syscall/process.rs` |
| 进程调度 | FIFO 就绪队列与时钟抢占组成时间片轮转；支持 `yield` 主动让出 CPU | `task/manager.rs`、`task/processor.rs`、`trap/mod.rs` |
| 程序加载 | 用户程序在构建时嵌入内核，运行时按名称查找 ELF 并建立地址空间 | `loader.rs`、`mm/memory_set.rs` |
| 控制台 I/O | 通过 SBI 读写控制台，提供标准输入 `read` 和标准输出 `write` | `sbi.rs`、`syscall/fs.rs` |

代码路径均相对于 `os/src/`。

## 基线内核

在训练营 `ch5` 上补齐匿名映射、Stride 调度、进程创建和时间查询，作为后续扩展实验的对照。内存映射和调度实现沿用 [PR #4](https://github.com/Snowed-night/UTcore/pull/4) 的 `ec61284`，本分支集成 `spawn`、补充注释和统一验收入口。

| 模块 | 已完成内容 | 验证方法 |
| --- | --- | --- |
| 进程调度 | `set_priority` 和 Stride 调度；默认权重 16，最小为 2；累计步长回绕后仍可排序 | `ch5_stride` 六个进程运行量与权重大致成正比 |
| 进程管理 | `spawn` 直接加载内置程序；`spawn/exec` 校验路径指针和长度 | 创建、退出、回收和无效路径测试 |
| 内存管理 | 匿名 `mmap/munmap`，校验地址、长度、权限和重叠；支持局部解除映射、fork 复制和页帧回收 | 课程内存测例和 `ch5b_mmap_regression` |
| 时间查询 | 按 QEMU virt 的 10 MHz 计数换算，支持 `TimeVal` 跨页写回 | `ch5b_gettime_crosspage` |

### 基线验证

在 WSL 终端执行一次完整验收，脚本会构建内核并检查各子程序退出码及 Stride 份额。

```sh
cd ~/code/oscomp/UTcore
python3 UTtests/test_baseline.py
```

QEMU 8.2.2 下，课程基础套件、第五章实验套件和自有回归均通过。六个调度进程的归一化运行量最大／最小为 `1.043`，满足 `< 1.5`。以下记录各项的验证入口。

| 验收内容 | 使用测例 | 预期结果 |
| --- | --- | --- |
| 启动与交互 | QEMU RISC-V、`ch5b_user_shell` | 内核正常启动，用户 shell 能接收命令、运行程序并返回提示符。 |
| 已有功能回归 | `ch5b_usertest`、训练营基础检查器 | 控制台输出、主动让出 CPU、`fork/exec`、进程退出与回收、`sbrk` 堆增长和收缩符合预期。访问已释放页面时触发预期缺页。 |
| 新增功能 | `ch5_usertest`、训练营实验检查器 | `spawn` 创建的子进程可运行并回收；匿名映射按权限访问，重复映射被拒绝，解除映射后访问触发缺页；时间查询返回有效的秒和微秒，读数随时间推进。 |
| Stride 调度 | `ch5_stride` | 六个进程均能完成。各进程的运行次数除以优先级后，最大值与最小值之比小于 `1.5`。 |

手动验证方式，在 WSL 终端执行 `make run BASE=2 UT_TESTS=1`。在 QEMU 的 `>>` 提示符中输入 `ch5_usertest` 运行第五章套件，或输入 `ch5b_mmap_regression` 查看匿名映射回归。

## 构建与运行

在 Linux 或 WSL Ubuntu 中打开项目。需要 Git、Make、Python 3、QEMU RISC-V 和 Rustup。已验证的环境使用 QEMU 8.2.2、`nightly-2024-05-02`、`cargo-binutils 0.4.0`。Rust 组件和目标由 [rust-toolchain.toml](rust-toolchain.toml) 指定。

```sh
git submodule update --init
make build
make run
```

首次配置 Rust 环境时，先安装缺少的构建工具。在仓库根目录执行以下命令安装 cargo-binutils。首次构建需要下载缺失的依赖。

```sh
cargo +nightly-2024-05-02 install cargo-binutils --version 0.4.0 --locked
```

进入用户 shell 后输入 `ch5b_usertest`，通过时串口输出 `Basic usertests passed!`。退出 QEMU 时按 `Ctrl+A`，再按 `X`。

内核 ELF 位于 `os/target/riscv64gc-unknown-none-elf/release/os`。根目录构建入口默认选择第五章基础测例（`BASE=1`）。

## UTcore 自有回归测试

测试脚本放在 [UTtests/](UTtests/)，用户态 Rust 测例放在 `UTtests/user/`。现有第五章基础测例沿用 `ch5b_*.rs` 命名，由构建流程一并嵌入内核。

```sh
python3 UTtests/test_exec_heap.py
python3 UTtests/test_get_time.py
python3 UTtests/test_spawn_ptr.py
python3 UTtests/test_baseline.py
```

手动运行时，在 WSL 终端执行 `make run UT_TESTS=1`，启动后在 QEMU 的 `>>` 提示符输入 `ch5b_exec_heap_probe`。如果还要加载课程作业测例，启动时加上 `BASE=2`。问题原因和预期结果见 [exec 堆边界修复](docs/exec-heap-fix.md)。

## 开源许可与来源

- **源码**采用 [GNU GPL v3](LICENSE)，沿用上游内核许可。
- **UTcore 原创文档**采用 [CC BY-SA 4.0](LICENSE-DOCS.md)。第三方内容按各自的许可发布。

| 组件 | 来源与改动 |
| --- | --- |
| 内核与构建代码 | 源于 [LearningOS 训练营 ch5（`1480adc`）](https://github.com/LearningOS/2026a-rcore-Alayfolk64/tree/1480adce36ca2c85e2d1b20d2d6f5c2458203c2c)。UTcore 自 2026-11-12 起在此基础上开发，基线改动见上文「基线内核」和 Git 提交记录。 |
| 用户程序与课程测例 | [LearningOS/rCore-Tutorial-Test](https://github.com/LearningOS/rCore-Tutorial-Test) 作为 `user/` 子模块引入，复用时遵循其上游条款。UTcore 自有测例位于 `UTtests/`。 |
| RustSBI 0.4.1 | 固件随上游内核分发，采用 [MIT 许可](bootloader/LICENSE-RustSBI)。源码版本和构建参数见 [固件来源记录](bootloader/rustsbi-qemu.toml)。 |
| 上游课程说明 | [课程说明副本](docs/learningos-course.md) 保留上游授权。 |

