# 实验评测机

[文档目录](../README.md) · [在线平台](https://seclog.91666.icu:60000/?lab=proc) · [本地评测指南](local-judge-commands.md) · [测试规范](specs/README.md) · [评测机源码](../../tools/local-judge/)

[平台总体设计与实现](../设计文档/README.md#第-7-章-实验教学与评测平台) · [学情画像](../设计文档/README.md#74-学情画像) · [智能助教与实验报告](../设计文档/README.md#75-智能助教与实验报告)

## 评测体系

AhaCore 为五个实验提供独立的起始工程和本地判分器。本地测试与在线复评采用相同的实验标识、用例编号和评分配置。平台在统一环境中复评，课程进度与排行榜只统计已核验成绩。

| 实验 | 必做功能项 | 选做功能项 | 独立性能指标 | 评分配置 |
| --- | ---: | ---: | ---: | --- |
| Lab 1 进程管理 | 13 | 0 | 5 | [proc.json](../../tools/local-judge/labs/proc.json) |
| Lab 2 内存管理 | 19 | 0 | 5 | [mm.json](../../tools/local-judge/labs/mm.json) |
| Lab 3 进程通信 | 14 | 0 | 5 | [ipc.json](../../tools/local-judge/labs/ipc.json) |
| Lab 4 文件系统 | 14 | 3 | 5 | [fs.json](../../tools/local-judge/labs/fs.json) |
| Lab 5 设备 I/O | 12 | 0 | 5 | [io.json](../../tools/local-judge/labs/io.json) |

- **功能分**按测试项给分，每项实验满分 100 分。Lab 4 的链接、预读和批量事务提交合计可加 20 分，功能总分上限仍为 100 分。
- **性能分**独立计算。每项实验设置 5 个指标，每个指标按实测值和计分区间折算为 0～20 分。必做功能满分、性能数据完整并通过同一基线复评后，成绩进入性能榜。

## 本地评测与提交

[AhaCore 评测平台](https://seclog.91666.icu:60000/?lab=proc) 提供实验起始代码下载、提交与复评。按[本地评测指南](local-judge-commands.md)下载完整评测包并准备依赖。在解压目录运行 `make judge` 查看完整成绩，运行 `make judge-watch` 监听修改，运行 `make pack` 重新评测并生成提交包。分关测试使用 `make judge JUDGE_ARGS="--only 套件名"`。

| 实验 | 回归测试 | 各关套件（按关卡顺序） | 性能测试 |
| --- | --- | --- | --- |
| [Lab 1 进程管理](../实验指导书/lab1.md) | `USERTEST UTBASE_PERF` | `MLFQ_STAGE1`、`MLFQ_STAGE2`、`MLFQ_STAGE3` | `LAB1_PERF` |
| [Lab 2 内存管理](../实验指导书/lab2.md) | `MM_REG` | `MM_STAGE1`、`MM_STAGE2`、`MM_STAGE3`、`MM_STAGE4` | `MM_PERF` |
| [Lab 3 进程通信](../实验指导书/lab3.md) | `LAB3_REG` | `IPC_STAGE1`、`IPC_STAGE2`、`IPC_STAGE3` | `LAB3_PERF` |
| [Lab 4 文件系统](../实验指导书/lab4.md) | `LAB4_REG` | `FS_STAGE1`、`FS_STAGE2`、`FS_STAGE3`、`EXT4`（选做） | `LAB4_PERF` |
| [Lab 5 块设备 I/O](../实验指导书/lab5.md) | `LAB5_REG` | `IO_STAGE1`、`IO_STAGE2`、`IO_STAGE3` | `LAB5_PERF` |

例如，进程通信的原子短写与批量传输用 `make judge JUDGE_ARGS="--only IPC_STAGE2"` 测试。性能套件不计入功能分。单独采集性能时，使用 `make judge JUDGE_ARGS="--only LAB3_PERF --json out/perf.json"` 导出进程通信的性能记录。即使终端显示功能分 `0 / 0`，仍可在 `out/perf.json` 的 `items` 中查看各项状态及指标。

[Git 分支回归测试](../内核测试/README.md#分支回归测试) · [各实验测试报告与评分结果](../内核测试/reports/00-总览与测试结果速查.md)
