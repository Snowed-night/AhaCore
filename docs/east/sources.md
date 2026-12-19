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

本项目将已有算法引入同一套教学内核，让学生能在保持其他条件一致时改变一个机制，并观察跨模块影响。各阶段的工作可由下列提交和测试核对。

| 阶段 | 团队完成的适配 | 实验设计及参考实现 |
| --- | --- | --- |
| 基线 | 保留上游启动、分页与进程运行框架 | [堆边界修复](https://github.com/Snowed-night/AhaCore/pull/3)、[时间查询](https://github.com/Snowed-night/AhaCore/pull/1)、[直接创建进程](https://github.com/Snowed-night/AhaCore/pull/2)、[Stride 与匿名映射](https://github.com/Snowed-night/AhaCore/pull/4) |
| 调度 | 暴露运行计时、调度事件和对照组 | [三级 MLFQ](https://github.com/Snowed-night/AhaCore/commit/1359371)按累计运行时间降级，区分主动让出与抢占 |
| 内存 | [独立交换盘和交换槽引用管理](https://github.com/Snowed-night/AhaCore/commit/c077f8e) | [COW 与内核写回](https://github.com/Snowed-night/AhaCore/commit/8d97954)、[惰性映射、共享零页与局部置换](https://github.com/Snowed-night/AhaCore/commit/54b83b1)，以 FIFO 作对照 |
| 通信 | [线程级调度、同步与描述符](https://github.com/Snowed-night/AhaCore/commit/f322fb5) | [事件等待、按可用空间唤醒写者、共享内存](https://github.com/Snowed-night/AhaCore/commit/fa212e5)，验证共享写入与私有页隔离 |
| 文件系统 | [磁盘布局和镜像工具](https://github.com/Snowed-night/AhaCore/commit/c9eb095)，同步块设备与刷盘 | [目录、LRU 与事务恢复](https://github.com/Snowed-night/AhaCore/commit/4406052)，另有[链接、预读和合并提交](https://github.com/Snowed-night/AhaCore/commit/6462d11) |
| 设备 | [中断与请求生命周期](https://github.com/Snowed-night/AhaCore/commit/49db2cc) | [描述符不足时排队、同块读合并、分批通知](https://github.com/Snowed-night/AhaCore/commit/c974715)，补充[写后读一致性回归](https://github.com/Snowed-night/AhaCore/commit/79ea433) |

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
