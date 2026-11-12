# UTcore

UTcore 是基于 LearningOS rCore 训练营第五章的 RISC-V 教学内核，用于操作系统设计赛原理赛道的模块实验。当前版本提供可构建、可启动、可运行第五章基础测例的起点。

## 基线来源

| 组件 | 来源 |
| --- | --- |
| 内核 | [LearningOS 训练营仓库](https://github.com/LearningOS/2026a-rcore-Alayfolk64) 的 `ch5`，提交 `1480adce36ca2c85e2d1b20d2d6f5c2458203c2c` |
| 用户程序和基础测例 | [LearningOS/rCore-Tutorial-Test](https://github.com/LearningOS/rCore-Tutorial-Test) 的提交 `a0593662ad55d670ba8c27ce1763347cd0dd552f`，作为 `user/` 子模块 |
| 启动固件 | 上游自带 RustSBI 0.4.1，版本、校验值和许可见 [bootloader](bootloader/) |

Git 历史保留上游内核的原始提交。UTcore 第一版固定测试子模块和内核依赖，提供独立的构建、运行入口。上游许可证保留在 [LICENSE](LICENSE)，课程用法见 [上游课程说明](docs/learningos-course.md)。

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

## 内核范围

- 已有 Sv39 用户地址空间、物理页帧分配、`sbrk` 堆增长和基础控制台 I/O。
- 已有 `fork`、`exec`、`waitpid` 和进程退出。应用在构建时嵌入内核，`fork` 会立即复制用户页面。
- 当前调度器是 FIFO 就绪队列加时钟抢占。相关代码位于 `os/src/task/` 和 `os/src/trap/`。
- Stride、`spawn`、`mmap/munmap` 和课程时间查询仍是上游实验任务。信号量与阻塞唤醒可作为后续扩展。

基础测例用于验证运行环境和现有内核功能。课程完整评测另有实验要求，见 [第五章练习](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)。

## 基线验证

在 WSL Ubuntu 上使用 `make run` 启动 QEMU，运行 `ch5b_usertest`。11 个用例均运行完成，串口输出 `Basic usertests passed!`。其中 10 个用例退出码为 0，`ch4b_sbrk` 在故意写入已释放页面时按预期触发缺页，退出码为 -2。
