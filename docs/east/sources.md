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

## AI 辅助开发与交互记录

使用工具包括 ChatGPT、OpenAI Codex。本次初赛资料整理与回归核对使用 GPT-6。下表按项目开发对话整理，保留影响设计的提问、反馈和核验方式。历史会话中未记录具体模型版本的部分不作推定。

| 团队提出的问题或约束 | AI 辅助工作与设计变化 | 可核查的结果 |
| --- | --- | --- |
| 上游已提供哪些机制，如何减少学生的移植量？ | 对照上游代码和现有内核，将线程、同步、镜像构建和中断接入移至题目起点。 | 对照[阶段差异](design.md)及各指导书“已完成的适配”。 |
| 内存管理能否独立成实验？ | 讨论写缺页、页帧共享和换出页继承，辅助迁移 COW 并加入 Clock、FIFO 对照。 | [内存集成记录](https://github.com/Snowed-night/AhaCore/pull/12)与[页帧计数测试](https://github.com/Snowed-night/AhaCore/blob/e8cf593/UTtests/user/ch5b_vm.rs)。 |
| 一次写入 100 字节时，64 字节的限制如何生效？ | 区分请求长度、可用空间和原子性保证，修订管道说明，补充多写者测试。 | [原子短写测例](https://github.com/Snowed-night/AhaCore/blob/a65837e/UTtests/user/ch5b_pipe_atomic.rs)。 |
| 同步文件接口能否形成批量请求？ | 分析描述符占用和刷盘依赖，辅助实现分阶段批量写入与三组设备测试。 | [驱动对照实验](testing.md)记录实际请求数与通知次数。 |
| 本地兼容性覆盖率能否代表国赛成绩？ | 辅助适配 Linux 接口、运行测试、检查失败归因并按公开判分程序复算。区分原始输入、权限对照和分批诊断。 | [增强分支](https://github.com/Snowed-night/AhaCore/pull/13)及[分项表](evidence/rv64.csv)。 |

AI 参与代码生成、注释、文档修订、测试执行和结果整理。以上为按主题摘录的交互记录，历史提交保留原始时间与作者信息。
