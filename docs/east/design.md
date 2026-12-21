# AhaCore 的设计与开发过程

[项目首页](../../README.md) · [实测与复现](testing/README.md) · [参照版本与增量贡献](sources.md)

AhaCore 从一个问题开始：**学生写出能够运行的内核后，如何判断一次优化是否有效？** 五个实验依次改变 CPU 时间、物理页帧、等待线程、缓存块和设备请求的管理方式。每一步保留上一步的接口和回归测试，要求学生解释内核状态如何改变、减少了什么操作，以及为此增加的开销。

## 1. 从上游内核建立对照版本

阅读 rCore 的调度、虚拟内存和进程管理代码时，我们从三条执行路径定位实验起点。

| 上游执行路径 | 发现的问题 | 基线修改 |
| --- | --- | --- |
| `fork → exec → sbrk` | 新程序替换了地址空间，堆边界仍可能指向旧程序的位置。 | [重新初始化堆边界](../reference/exec-heap-fix.md)，并用堆起点不同的程序回归。 |
| `fork → exec` | 父进程的用户页刚复制到子进程，就随新程序加载而释放。 | [直接创建进程](https://github.com/Snowed-night/AhaCore/commit/8e30285)的 `spawn` 适合立即运行新程序。仍需继承父进程状态的场景留给 Lab 2。 |
| 时钟中断 → 选取就绪任务 | 按同一时间片轮转无法表达不同权重。时间换算错误也会改变配额。 | [校准 10 MHz 时钟并检查跨页写回](https://github.com/Snowed-night/AhaCore/pull/1)，[实现 Stride 和匿名映射](https://github.com/Snowed-night/AhaCore/pull/4)，作为调度与内存实验的起点。 |

团队在相邻实验之间移植基础设施。学生从对应的题目分支开始，只需要实现本实验的核心机制。下表的“差异”只对比同一实验的起始版与答案版，排除了上一阶段的移植工作。

| 实验 | 题目已经提供 | 学生实现与验证 | 版本差异 |
| --- | --- | --- | --- |
| [1 进程管理](guides/lab1.md) | 单核时钟抢占、Stride、运行计时 | 区分主动让出、配额耗尽和高优先级抢占 | [lab1 → lab1_answer](https://github.com/Snowed-night/AhaCore/compare/2d24e9b..5d809c2) |
| [2 内存管理](guides/lab2.md) | 立即复制、匿名映射、独立交换盘 | 惰性分配、写时复制、共享零页、Clock 与 FIFO 对照 | [lab2 → lab2_answer](https://github.com/Snowed-night/AhaCore/compare/7e60557..e8cf593) |
| [3 进程通信](guides/lab3.md) | 多线程、同步原语、文件描述符、轮询管道 | 等待与唤醒、原子短写、批量传输及共享页 | [lab3 → lab3_answer](https://github.com/Snowed-night/AhaCore/compare/35f6e52..cf94243) |
| [4 文件系统](guides/lab4.md) | 单层目录、同步磁盘、镜像工具与刷盘接口 | 多级目录、LRU 与日志恢复，可选链接、预读和批量事务 | [lab4 → lab4_answer](https://github.com/Snowed-night/AhaCore/compare/2f4136b..87d5c90) |
| [5 设备 I/O](guides/lab5.md) | 外部中断、阻塞式单块读写、请求缓冲区 | 请求排队、并发读合并、批量提交与通知合并 | [lab5 → lab5_answer](https://github.com/Snowed-night/AhaCore/compare/487d7de..a65837e) |

## 2. 从进程调度到线程等待

最初的调度实验只按优先级选取任务。加入主动让出后，同一任务可能分多次用完配额。为此，[就绪队列](https://github.com/Snowed-night/AhaCore/commit/e01bbd0)只维护顺序，[运行计时](https://github.com/Snowed-night/AhaCore/commit/5bb908d)记录剩余配额，[调度入口](https://github.com/Snowed-night/AhaCore/commit/1359371)决定任务重新入队的位置。

例如，Q1 的任务已运行 12 ms，剩余 8 ms。若此时 Q0 有任务就绪，调度检查将当前任务放回 Q1 队首，保留 8 ms。若是主动让出，则放回 Q1 队尾。约每 200 ms 将低层就绪任务提升至 Q0，限制持续高优先级负载对低层任务的影响。

[引入多线程](https://github.com/Snowed-night/AhaCore/commit/f322fb5)后，地址空间和文件描述符归进程，运行配额归线程。管道读端释放 40 字节空间时，若写等待队列依次有需要 64 和 32 字节的两个线程，`wake_fitting()` 跳过前者，唤醒后者。它先进入就绪队列，实际获得 CPU 后仍须检查可用空间。[管道和等待实现](https://github.com/Snowed-night/AhaCore/commit/fa212e5)

## 3. 为什么把写时复制独立到内存实验

[早期版本](https://github.com/Snowed-night/AhaCore/commit/af94839)把写时复制与调度放在同一实验。后来加入惰性映射和换页，三个机制都要回答同一个问题：访问某个虚拟页时，应当从哪里取得数据？因此把写时复制迁入 Lab 2，保留 Lab 1 的立即复制作为对照。

| 访问时的页面状态 | 内核处理 |
| --- | --- |
| 地址未登记，或访问违反原始权限 | 拒绝访问。不能只因页表项不存在就分配页面。 |
| 已登记，首次读取 | 映射全局只读零页。首次写入私有可写页时分配独立页帧。 |
| 写入带 COW 标志的私有页 | 写权限位 W 已清零。若其他映射仍引用页帧，复制后恢复写权限。只剩当前映射时直接恢复。 |
| 访问已经换出的页面 | 从交换槽恢复原内容。换入成功后释放当前映射的槽引用。 |
| 写入 Lab 3 的共享可写页 | 保持同一物理页帧，另一进程可观察到写入。同步通知由管道承担。 |

用户指令通过缺页异常进入处理路径。内核按物理地址写用户缓冲区时可能绕过用户页表的写保护，因此 `copy_to_user()` 也要检查每个目标页。跨页写回先检查并固定目标页，再复制数据，避免后续换入淘汰已检查的页。

最初只检查驻留队列长度，无法排除“分配了页帧却没有入队”的错误。[补充测试](https://github.com/Snowed-night/AhaCore/commit/e8cf593)直接检查页帧分配计数。子进程继承队列和交换槽引用，自己的换入、换出计数从零开始。

## 4. 从一次文件提交到设备中断

[文件系统](https://github.com/Snowed-night/AhaCore/commit/4406052)把一次事务涉及的块暂存在内存中。同一阶段的块可以一起交给设备，跨阶段写入受到刷盘顺序约束。以修改两个目标块为例：

| 阶段 | 写入内容 | 恢复依据 |
| --- | --- | --- |
| 1 | 两份日志块映像，刷盘 | 提交头仍为空，目标块保留旧值。 |
| 2 | 记录目标块号的提交头，刷盘 | 有效提交头持久化后，可从日志重建新版本。 |
| 3 | 两个目标块，刷盘 | 即使只写完一块，也可重放两块。 |
| 4 | 清空提交头，刷盘 | 目标块已持久化，下次挂载无需再次重放。 |

提交头写入或刷盘报错时，内核无法仅凭错误码判断提交头是否落盘。`Journal::commit()` 返回 `NeedsRecovery`，上层停止继续写入，重新挂载后依据磁盘内容恢复。[故障注入用例](https://github.com/Snowed-night/AhaCore/blob/lab5_answer/easy-fs/tests/journal_recovery.rs)

最初如果逐块提交后立即阻塞，单核上不一定同时出现多个待发请求。于是由文件系统调用 `write_blocks()` 给出同一阶段的独立块，由[驱动](https://github.com/Snowed-night/AhaCore/commit/c974715)决定每次发布多少项。这样可以固定请求集合，分别测量多项在途和合并通知的影响。

**开发中发现的次序错误**。旧读者尚未领取结果时，同块写入可能已经完成。若后来到达的读者仍复用旧结果，就会读到过期数据。[修复](https://github.com/Snowed-night/AhaCore/commit/79ea433)将可合并的读登记与已发请求的生命周期分开。写请求入队和完成时移除同块读登记，原读者继续持有自己的完成状态。[回归测例](https://github.com/Snowed-night/AhaCore/blob/lab5_answer/UTtests/user/ch5b_fs_read_after_write.rs)在写后挤出缓存，再检查新读者得到的全部 512 字节。

## 5. 开发记录与工具使用

早期为四实验版本，历史提交中的 IPC、文件系统、设备 I/O 曾分别编号为 Lab 2、3、4。新增独立内存实验后对应 Lab 3、4、5。旧测试脚本和测例名保留原编号。当前入口以[五份指导书](../../README.md)与各分支提交为准。

实验划分、内存管理和设备 I/O 的设计讨论见 [AI 辅助设计与开发记录](https://github.com/Snowed-night/AhaCore/blob/90e5a5d/docs/east/sources.md#ai)。
