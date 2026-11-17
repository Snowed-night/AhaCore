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

## 待完成的基线内核

在现有 `ch5` 内核上补齐进程调度、进程创建、内存映射和时间查询。完成后运行课程测例，固定通过验证的版本，作为后续扩展实验的对照。

| 模块 | 待完善内容 | 验证方法 |
| --- | --- | --- |
| 进程调度 | 实现进程优先级设置和 Stride 调度 | 让不同优先级的进程持续计算，检查 CPU 时间份额是否大致与优先级成正比 |
| 进程管理 | 实现 `spawn`，直接加载指定程序并创建子进程 | 检查子进程能否运行、退出，父进程能否通过 `waitpid` 回收 |
| 内存管理 | 实现匿名 `mmap` 和 `munmap`，检查地址范围和访问权限 | 验证映射后可读写、重复映射会被拒绝、解除映射后访问会触发缺页 |
| 时间查询 | 实现 `sys_get_time`，将秒和微秒写入用户空间 | 连续查询时间，检查返回值及时间格式，并验证结果随时间推进 |


### 预定基线内核验收

| 验收内容 | 使用测例 | 预期结果 |
| --- | --- | --- |
| 启动与交互 | QEMU RISC-V、`ch5b_user_shell` | 内核正常启动，用户 shell 能接收命令、运行程序并返回提示符。 |
| 已有功能回归 | `ch5b_usertest`、训练营基础检查器 | 控制台输出、主动让出 CPU、`fork/exec`、进程退出与回收、`sbrk` 堆增长和收缩符合预期。访问已释放页面时触发预期缺页。 |
| 新增功能 | `ch5_usertest`、训练营实验检查器 | `spawn` 创建的子进程可运行并回收；匿名映射按权限访问，重复映射被拒绝，解除映射后访问触发缺页；时间查询返回有效的秒和微秒，读数随时间推进。 |
| Stride 调度 | `ch5_stride` | 六个进程均能完成。各进程的运行次数除以优先级后，最大值与最小值之比小于 `1.5`。 |
| 国赛基础功能补充 | 国赛 `basic` 的 `getpid`、`fork`、`yield` 源码适配版 | 返回正确的进程标识；父子进程分别执行，子进程退出后可被回收；多个进程主动让出 CPU 后均能继续运行并完成。 |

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
```

手动运行时，在 WSL 终端执行 `make run UT_TESTS=1`，启动后在 QEMU 的 `>>` 提示符输入 `ch5b_exec_heap_probe`。如果还要加载课程作业测例，启动时加上 `BASE=2`。问题原因和预期结果见 [exec 堆边界修复](docs/exec-heap-fix.md)。

