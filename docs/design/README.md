# AhaCore 实验设计

[文档目录](../README.md) · [主要工作与上游来源](../reference/sources.md) · [实验测试](../testing/README.md)

**AhaCore 内核设计手册**　[在线阅读](manual.md) · [PDF 版](AhaCore.pdf)

AhaCore 从 LearningOS 的 ch5 内核出发，依次扩展调度、内存管理、进程通信、文件系统与块设备 I/O。表中版本差异比较同一关的题目与参考实现。上一阶段到本阶段题目之间的差异，可用于查阅团队预先完成的移植与适配。

| 实验 | 题目已提供 | 核心机制 | 版本差异 |
| --- | --- | --- | --- |
| [Lab 1 · 进程管理](lab1.md) | 单核时钟、Stride 调度与运行计时 | 三级 MLFQ、配额结算、抢占、周期性提升 | [题目 → 参考实现](https://github.com/Snowed-night/AhaCore/compare/2d24e9b..5d809c2) |
| [Lab 2 · 内存管理](lab2.md) | 立即复制、匿名映射、独立交换盘 | 惰性分配、写时复制、共享零页、Clock 页面置换 | [题目 → 参考实现](https://github.com/Snowed-night/AhaCore/compare/7e60557..e8cf593) |
| [Lab 3 · 进程通信](lab3.md) | 多线程、同步原语、文件描述符与轮询管道 | 事件等待、原子短写、批量复制、匿名共享内存 | [题目 → 参考实现](https://github.com/Snowed-night/AhaCore/compare/35f6e52..cf94243) |
| [Lab 4 · 文件系统](lab4.md) | 单层目录、同步磁盘、镜像工具与刷盘接口 | 多级目录、LRU、物理重做日志与崩溃恢复 | [题目 → 参考实现](https://github.com/Snowed-night/AhaCore/compare/2f4136b..87d5c90) |
| [Lab 5 · 块设备 I/O](lab5.md) | 外部中断、阻塞式单块读写与设备请求缓冲区 | 请求排队、同块读合并、批量提交与通知合并 | [题目 → 参考实现](https://github.com/Snowed-night/AhaCore/compare/487d7de..a65837e) |

## 基线设计记录

- **程序替换与用户堆**。新 ELF 替换地址空间时重新初始化堆边界，并用不同堆起点的程序验证 `sbrk()`。[堆边界修复](../reference/exec-heap-fix.md)
- **直接创建进程**。立即执行新程序时，`spawn()` 直接从 ELF 创建进程，省去复制父进程地址空间的步骤。[实现记录](https://github.com/Snowed-night/AhaCore/commit/8e30285)
- **调度与映射起点**。修正 QEMU virt 的计时频率并检查跨页写回，以 Stride 调度和匿名映射作为两项实验的起点。[时间查询](https://github.com/Snowed-night/AhaCore/pull/1) · [Stride 与匿名映射](https://github.com/Snowed-night/AhaCore/pull/4)

## 实验编号沿革

早期版本包含四个实验，写时复制最初与调度同属 Lab 1。加入独立内存实验后，写时复制归入 Lab 2，原来的进程通信、文件系统和设备 I/O 分别顺延为 Lab 3、4 和 5。部分历史提交信息与测试脚本保留原编号。运行自测与评测时，以当前的[五份指导书](../guides/README.md)为准。[早期设计与开发记录](https://github.com/Snowed-night/AhaCore/blob/46aec8e/docs/east/design.md)
