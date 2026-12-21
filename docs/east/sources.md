# 参照版本与增量贡献

[项目首页](../../README.md) · [设计过程](design.md) · [实测与复现](testing.md)

## 基础版本和复用范围

AhaCore 从 LearningOS 训练营 rCore-Tutorial 的 ch5 开始开发。项目早期使用 UTcore 名称，提交历史、`UTtests/` 目录和部分环境变量仍保留旧称。以下版本用于区分上游已有实现、移植适配和本项目新增内容。

| 来源 | 用途与范围 | 版本与授权 |
| --- | --- | --- |
| [LearningOS ch5 原始快照](https://github.com/Snowed-night/AhaCore/tree/1480adce36ca2c85e2d1b20d2d6f5c2458203c2c) | RISC-V 启动、陷阱处理、Sv39 页表、基本进程管理、轮转调度和系统调用 | `1480adc`，[GPL-3.0](../../LICENSE) |
| [LearningOS 课程代码](https://github.com/LearningOS/2026s-oscamp-professional-2026s-rcore-rCore-Tutorial-Code)与 [rCore 教程](https://rcore-os.github.io/rCore-Tutorial-Book-v3/) | 参考文件接口、管道、进程与线程拆分、同步原语和设备中断模型。easy-fs 和镜像工具由 ch6 移入 | ch6 `0d0c8f1`，[导入记录](https://github.com/Snowed-night/AhaCore/commit/c9eb095)。课程代码遵循上游 GPL-3.0，其他章节的参考范围按模块列出 |
| [rCore-Tutorial-Test](https://github.com/LearningOS/rCore-Tutorial-Test/tree/a0593662ad55d670ba8c27ce1763347cd0dd552f) | 用户库及上游用户程序，作为独立子模块获取。项目自有测例在 `UTtests/user/` | `a059366`，保留上游权利声明，未将子模块纳入本项目原创许可 |
| [VirtIO 驱动](https://github.com/rcore-os/virtio-drivers/tree/4ee80e5) | 设备探测、描述符队列与块设备协议。项目调整请求存储、发布、通知和刷盘接口 | `4ee80e5`，[MIT 许可与来源](https://github.com/Snowed-night/AhaCore/tree/lab5_answer/third_party/virtio-drivers) |
| [RustSBI Prototyper](../../bootloader/rustsbi-qemu.toml) | QEMU 启动固件，保留构建参数、版本和校验值 | v0.4.1，[MIT](../../bootloader/LICENSE-RustSBI) |
| [国赛测试集](https://github.com/oscomp/testsuits-for-oskernel/releases/tag/pre-20250615)与[判分器](https://github.com/oscomp/autotest-for-oskernel/tree/d1bb3a3c4b27274e196a2648518525c1a304e339/kernel) | 单独运行兼容性评测，仓库提供结果和计算方法 | 镜像 `pre-20250615`，判分器 `d1bb3a3`。未打包测试镜像和判分器 |

本项目内核源码采用 [GPL-3.0](../../LICENSE)，原创文档与实验图示采用 [CC BY-SA 4.0](../../LICENSE-DOCS.md)。第三方内容保留各自许可。设计文档根据团队的 rCore 学习笔记、模块设计记录和五实验版指导书整理。调度、管道、文件系统、设备时序图取自团队原指导书。

## 增量贡献

在 LearningOS ch5 的基础上，AhaCore 逐步接入调度、虚拟内存、进程通信、文件系统与设备 I/O 五组机制。团队先将上游代码移植并适配到各实验起点，再把核心机制留给学生实现。每关同时提供参考实现和对照测例。

| 阶段 | 团队完成的基础与适配 | 新增机制与验证 |
| --- | --- | --- |
| 基线内核 | 保留 ch5 的启动、Sv39 分页与基本进程管理。 | **堆边界修复**，在 `exec()` 后重新初始化堆边界。新增 **`spawn()`、时间查询、Stride 调度、匿名内存映射**，回归检查进程创建、跨页写回与映射回收。[堆边界](https://github.com/Snowed-night/AhaCore/pull/3) · [时间查询](https://github.com/Snowed-night/AhaCore/pull/1) · [进程创建](https://github.com/Snowed-night/AhaCore/pull/2) · [Stride 与匿名映射](https://github.com/Snowed-night/AhaCore/pull/4) |
| Lab 1 进程管理 | 提供运行计时、调度事件和 RR、Stride 对照组。 | **三级多级反馈队列（MLFQ）**按累计 CPU 用时降级。主动让出回本级队尾，高优先级抢占回本级队首，两者均保留剩余配额。周期性提升缓解低层等待。用混合负载比较短任务完成时间和整批完成时间。[调度实现](https://github.com/Snowed-night/AhaCore/commit/1359371) · [实验指导](lab1.md) |
| Lab 2 内存管理 | 提供[独立交换盘和引用计数交换槽](https://github.com/Snowed-night/AhaCore/commit/c077f8e)，沿用页帧与页表接口。 | **惰性分配**在首次访问时建页。**写时复制（COW）**让父子进程先共享私有可写页，用户态写入和内核写回都检查写保护。**共享零页**服务于未分配匿名页的读访问。**Clock 页面置换**扫描当前进程的私有匿名驻留页，按访问位 A 给予第二次机会。用相同访问序列对照 FIFO，统计热点页额外换入次数。[COW 实现](https://github.com/Snowed-night/AhaCore/commit/8d97954) · [内存机制实现](https://github.com/Snowed-night/AhaCore/commit/54b83b1) · [实验指导](lab2.md) |
| Lab 3 进程通信 | 接入[进程与线程拆分、同步原语、文件描述符和轮询管道](https://github.com/Snowed-night/AhaCore/commit/f322fb5)，将 MLFQ 计费落实到线程。 | **事件驱动等待**使进程和线程回收、管道读写按条件阻塞。**原子短写**要求不超过 64 字节的请求等空间足够后整体写入。释放空间后按需求唤醒写者，环形缓冲区以切片**批量复制**。**匿名共享内存**由父子进程继承同一可写页帧，以双管道同步。测试覆盖多写者数据完整性及共享写入的可见性与私有页隔离。[IPC 实现](https://github.com/Snowed-night/AhaCore/commit/fa212e5) · [实验指导](lab3.md) |
| Lab 4 文件系统 | 复用 [easy-fs 磁盘布局与镜像工具](https://github.com/Snowed-night/AhaCore/commit/c9eb095)，接入同步块设备、刷盘接口和可睡眠读写锁。 | **多级树形目录**逐级解析路径。**LRU 块缓存**按访问次序淘汰，并以 FIFO 对照设备读次数。**物理重做日志（WAL）**分阶段刷盘，重启后重放已提交的修改，验收覆盖各刷盘阶段的故障。另实现**硬链接、符号链接、顺序预读和批量事务提交**，供第 4 关选做。[目录、缓存与日志](https://github.com/Snowed-night/AhaCore/commit/4406052) · [扩展实现](https://github.com/Snowed-night/AhaCore/commit/6462d11) · [实验指导](lab4.md) |
| Lab 5 块设备 I/O | 接入 [PLIC 与 VirtIO 完成中断](https://github.com/Snowed-night/AhaCore/commit/49db2cc)，管理请求缓冲区生命周期，分离描述符发布与设备通知。 | **FIFO 请求队列**在描述符不足时等待，完成中断回收资源后继续提交。**同块并发读合并**让多个读者共享一个设备请求，同块写请求入队和完成时均撤销旧读登记。**批量提交与通知合并**按可用描述符发布同一事务阶段的多个请求，保留阶段间刷盘。A/B/C 三组对照分别测量在途并发与通知合并的影响。[驱动实现](https://github.com/Snowed-night/AhaCore/commit/c974715) · [写后读修复](https://github.com/Snowed-night/AhaCore/commit/79ea433) · [实验指导](lab5.md) |

各机制的正确性、性能数据与复现命令见[教学内核测试](testing.md)和[跨内核性能报告](benchmarks/README.md)。

用以下命令可分别核对基线改动、实验间适配和单个实验增量。使用双端点比较文件快照，避免把历史分支合并记录计入代码差异。

```bash
git diff --stat 1480adc c0675d9 -- os/src UTtests
git diff --stat e8cf593 35f6e52 -- os/src
git diff --stat 35f6e52 cf94243 -- os/src
```

<a id="ai"></a>

## AI 辅助设计与开发记录

团队确定了以性能优化为主线的五项实验，并划分了基础移植与学生任务。设计过程中，AI 辅助比较算法、分析边界条件，并参与部分内核与测例代码的编写、调试和文档整理。

| 设计问题 | 讨论与取舍 | 验证依据 |
| --- | --- | --- |
| 如何减少重复移植？ | 对照上游实现，将线程、同步原语、镜像工具和中断驱动提前接入对应题目分支。 | [各阶段增量](design.md) |
| 为什么将写时复制移入内存实验？ | 惰性分配、写时复制和换页共用缺页处理入口，需要统一判断原始权限、页帧引用和交换槽状态。 | [内存实验](lab2.md) |
| 100 字节的管道写请求能否分段？ | 64 字节是原子写入的保证上限。超过上限时，每轮按剩余请求长度和空闲空间决定写入量。 | [管道边界测试](testing.md) |
| 同步文件接口如何形成批量请求？ | 文件系统按日志阶段组织独立块，驱动根据可用描述符分批发布，保留阶段间的刷盘顺序。 | [设备 I/O 实验](lab5.md) |
| 如何区分管道扩容与读写算法的收益？ | 增设 512 B 等容量对照，再分别切换等待方式和复制方式。 | [跨内核性能对比](benchmarks/README.md) |
