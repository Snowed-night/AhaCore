# 参照版本与增量贡献

[项目首页](../../README.md) · [设计过程](../design/README.md) · [实测与复现](../testing/README.md)

AhaCore 从 LearningOS 训练营 [ ch5](https://github.com/Snowed-night/AhaCore/tree/1480adce36ca2c85e2d1b20d2d6f5c2458203c2c)  开始开发，项目早期使用 UTcore 名称。

<a id="增量贡献"></a>

## 主要工作

| 阶段 | 基础与适配 | 核心增量 |
| --- | --- | --- |
| 基线内核 | ch5 启动、Sv39 分页、进程管理 | 堆边界修复、`spawn()`、时间查询、Stride 调度、匿名内存映射 |
| Lab 1 进程管理 | 运行计时、调度事件、RR 与 Stride 对照 | 多级反馈队列（MLFQ）、配额降级、跨级抢占、周期性提升 |
| Lab 2 内存管理 | 独立交换盘、交换槽引用管理 | 惰性分配、写时复制（COW）、共享零页、**Clock 页面置换** |
| Lab 3 进程通信 | 多线程、同步原语、文件描述符、轮询管道 | 事件驱动等待、阻塞式管道、原子短写、批量复制、匿名共享内存 |
| Lab 4 文件系统 | easy-fs 布局、镜像工具、同步块设备与刷盘 | 多级树形目录、LRU 块缓存、物理重做日志（WAL）与崩溃恢复 |
| Lab 5 块设备 I/O | PLIC 与 VirtIO 完成中断、请求缓冲区管理 | FIFO 请求队列、同块并发读合并、批量提交与通知合并 |

### 基线内核与系统调用

- **程序装载与堆管理**　修复 `exec()` 替换地址空间后仍使用旧堆边界的问题。新增 `spawn()`，从 ELF 直接创建子进程，省去先复制父进程地址空间再加载新程序的步骤。[堆边界修复](https://github.com/Snowed-night/AhaCore/pull/3) · [`spawn()`](https://github.com/Snowed-night/AhaCore/pull/2)
- **调度与内存起点**　增加 Stride 调度和匿名映射，提供时间查询和跨页写回检查。后续实验以这些接口为起点。[时间查询](https://github.com/Snowed-night/AhaCore/pull/1) · [Stride 与匿名映射](https://github.com/Snowed-night/AhaCore/pull/4)

### Lab 1 · 多级反馈队列（MLFQ）

- **就绪队列与累计配额**　实现三级就绪队列，优先运行最高非空队列的队首任务。各级配额为 10、20、40 ms，按实际运行时间累计扣减。任务用尽配额后降一级，末级任务重置配额并回队尾。
- **抢占与周期性提升**　主动让出回本级队尾，高优先级任务就绪导致的抢占回本级队首。两条路径都保留未用完的配额。每约 200 ms 将低层就绪任务提升至 Q0。
- **调度对照**　混合负载中，短任务平均完成时间的中位数由 RR 的 8.30 ms 降至 MLFQ 的 0.236 ms，整批完成时间增加 15.1%。[调度实现](https://github.com/Snowed-night/AhaCore/commit/1359371) · [指导书](../guides/lab1.md) · [实测](../testing/benchmarks/README.md)

### Lab 2 · 请求分页、写时复制与 Clock 页面置换

- **惰性分配与共享零页**　`mmap()` 只登记匿名区间与权限。首次读取尚未分配的页时，映射同一个只读零页。首次写入时为目标页分配独立页帧。
- **写时复制（COW）**　`fork()` 共享原先私有可写页并清除写权限。用户写入或内核写回时检查页帧引用，决定复制页帧还是直接恢复写权限。[COW 实现](https://github.com/Snowed-night/AhaCore/commit/8d97954)
- **Clock 页面置换与交换盘**　从当前进程的私有匿名驻留页中选择淘汰页，遇到访问位 A 已置位的页面就清零并跳过。换出后通过独立交换盘恢复原数据。指定热点访问序列中，FIFO 额外换入 1 次，Clock 为 0 次。[交换盘与交换槽](https://github.com/Snowed-night/AhaCore/commit/c077f8e) · [Clock 等内存机制](https://github.com/Snowed-night/AhaCore/commit/54b83b1) · [指导书](../guides/lab2.md) · [实测](../testing/README.md)

### Lab 3 · 事件等待、阻塞式管道与共享内存

- **阻塞等待与条件唤醒**　将子进程和线程回收、空管道读取及满管道写入接入等待队列。条件变化后唤醒等待者，恢复运行时重新检查条件。
- **管道原子短写与批量复制**　不超过 64 字节的写请求等空间足够后整体提交。读者释放空间时，从队首开始查找第一个能写入的等待者。复制时按环形缓冲区中的连续区间处理。[IPC 实现](https://github.com/Snowed-night/AhaCore/commit/fa212e5)
- **匿名共享内存**　父子进程继承同一组共享可写页帧，用双管道通知数据就绪和读取完成。验证父子进程能看到共享页上的写入，同时私有页继续遵循 COW 隔离。[多线程与文件描述符适配](https://github.com/Snowed-night/AhaCore/commit/f322fb5) · [指导书](../guides/lab3.md) · [实测](../testing/README.md)

### Lab 4 · 多级目录、LRU 块缓存与日志恢复

- **多级目录与混合索引**　支持绝对路径、相对路径和逐级目录查找。文件通过直接索引、一级和二级间接索引定位数据块。[easy-fs 移植](https://github.com/Snowed-night/AhaCore/commit/c9eb095)
- **LRU 块缓存**　块被访问后更新其位置，缓存满时淘汰最久未访问的块。在同一组缓存访问序列中，FIFO 触发 18 次设备读，LRU 触发 16 次。[实测](../testing/benchmarks/README.md)
- **物理重做日志（WAL）**　依次持久化日志数据、提交头、目标块与清除后的提交头。重启时根据有效提交头重放修改。通过各刷盘阶段的故障注入验证恢复结果。另有文件链接、顺序预读和批量事务提交三项选做任务。[核心实现](https://github.com/Snowed-night/AhaCore/commit/4406052) · [选做参考实现](https://github.com/Snowed-night/AhaCore/commit/6462d11) · [指导书](../guides/lab4.md)

### Lab 5 · 中断驱动 I/O 与请求合并

- **请求排队与完成处理**　驱动按 FIFO 发布待提交请求。描述符不足时保留队首，完成中断回收描述符后继续发布。[中断与请求缓冲区适配](https://github.com/Snowed-night/AhaCore/commit/49db2cc)
- **同块并发读合并**　多个线程共用同一盘块的读取结果。同块写入时撤销旧读登记，保证写入成功后的新读请求得到新数据。[驱动实现](https://github.com/Snowed-night/AhaCore/commit/c974715) · [写后读修复](https://github.com/Snowed-night/AhaCore/commit/79ea433)
- **批量提交与通知合并**　同一日志阶段的请求可以同时在途，每批发布后只通知设备一次。各阶段之间保留刷盘顺序。固定负载的 257 个设备请求中，通知次数由 257 降至 145。[指导书](../guides/lab5.md) · [实测](../testing/README.md)

### 实验指导与性能评测

五个实验各提供起始代码、参考实现与指导书。正确性测试覆盖各关功能及前序实验回归，性能测试保留组内对照与跨内核测试的负载配置、原始日志及复现步骤。[教学内核测试](../testing/README.md) · [跨内核性能报告](../testing/benchmarks/README.md)

## 参考代码

| 来源                                                         | 用途与范围                                                   | 版本与授权                                                   |
| ------------------------------------------------------------ | ------------------------------------------------------------ | ------------------------------------------------------------ |
| [LearningOS ch5](https://github.com/Snowed-night/AhaCore/tree/1480adce36ca2c85e2d1b20d2d6f5c2458203c2c) | RISC-V 启动、陷阱处理、Sv39 页表、基本进程管理、轮转调度和系统调用 | `1480adc`，[GPL-3.0](../../LICENSE)                          |
| [LearningOS 课程代码](https://github.com/LearningOS/2026s-oscamp-professional-2026s-rcore-rCore-Tutorial-Code)与 [rCore 教程](https://rcore-os.github.io/rCore-Tutorial-Book-v3/) | 参考文件接口、管道、进程与线程拆分、同步原语和设备中断模型。easy-fs 和镜像工具由 ch6 移入 | ch6 `0d0c8f1`，[导入记录](https://github.com/Snowed-night/AhaCore/commit/c9eb095)。课程代码遵循上游 GPL-3.0，其他章节的参考范围按模块列出 |
| [rCore-Tutorial-Test](https://github.com/LearningOS/rCore-Tutorial-Test/tree/a0593662ad55d670ba8c27ce1763347cd0dd552f) | 用户库及上游用户程序，作为独立子模块获取。项目自有测例在 `UTtests/user/` | `a059366`，保留上游权利声明。                                |
| [VirtIO 驱动](https://github.com/rcore-os/virtio-drivers/tree/4ee80e5) | 设备探测、描述符队列与块设备协议。项目调整请求存储、发布、通知和刷盘接口 | `4ee80e5`，[MIT 许可与来源](https://github.com/Snowed-night/AhaCore/tree/lab5_answer/third_party/virtio-drivers) |
| [RustSBI Prototyper](../../bootloader/rustsbi-qemu.toml)     | QEMU 启动固件，保留构建参数、版本和校验值                    | v0.4.1，[MIT](../../bootloader/LICENSE-RustSBI)              |
| [国赛测试集](https://github.com/oscomp/testsuits-for-oskernel/releases/tag/pre-20250615)与[判分器](https://github.com/oscomp/autotest-for-oskernel/tree/d1bb3a3c4b27274e196a2648518525c1a304e339/kernel) | 单独运行兼容性评测，仓库提供结果和计算方法                   | 镜像 `pre-20250615`，判分器 `d1bb3a3`。未打包测试镜像和判分器 |

本项目内核源码采用 [GPL-3.0](../../LICENSE)，原创文档与实验图示采用 [CC BY-SA 4.0](../../LICENSE-DOCS.md)。第三方内容保留各自许可。
