# AhaCore Lab 4 OJ 评测工程改动设计方案

> 文中的 JSON、CSV 文件名为原始归档标识。仓库内的测试结果和图表见[本实验测试报告](../../../内核测试/reports/04-Lab4-文件系统完整测试报告.md)。

> 当前使用 `lab4-judge.zip`，执行 `make judge` 调用 `UTtests/grade_lab4.py`。回归与性能套件分别为 `LAB4_REG` 和 `LAB4_PERF`。详见[第 4 个实验的测试与提交方法](../../../实验指导书/lab4.md)。
>
> 下文是四实验版的设计和实测记录，旧 Lab 3 对应现 Lab 4。

## 1 概述

课程维护者在 qsnas 部署 Lab 3 文件系统 OJ，覆盖目录、缓存、日志、前向回归和三个选做项。本次实现以 `lab3@539dd4ca` 和 `lab3_answer@968b6213` 为起点，执行《Lab2-Lab3-OJ 落地实现提示词》第 5 节以及三条 Lab 3 修订。评分沿用《Lab3 测试用例与性能指标规范》及《Lab3.md》的业务接口。

## 2 环境与指标

| 项目 | 配置或指标 |
| --- | --- |
| 运行环境 | qsnas SSD `/opt/oj`，`oj-toolchain:8.2.2`，Rust `nightly-2024-05-02`，QEMU 8.2.2 TCG 单 hart |
| 容器约束 | CPU 1，内存上限 2 GiB，内存与 swap 合计上限 2 GiB，256 PID，`--network=none`，`/work` 为可执行的 2 GiB tmpfs |
| 评分 | 19 个必做子项 95 分，E1/E2/E3 分别为 8/6/6 分，另保留人工报告 5 分 |
| 实机验收 | 同镜像评测参考、必做历史提交和学生起点，独立核对兼容入口、无泄漏、定向负向用例和重采样绘图 |

## 3 总体方案

镜像以学生起点为官方树，再将本次提交的白名单代码叠加到 `/work/run`。宿主任意阶段只运行一个评测容器。评分器按目标运行原生 Cargo 测试，并为每个客机窗口独立启动 QEMU。重启复验沿用该用例的 tmpfs raw 磁盘。汇总器用宿主测试结果、串口退出码和只读设备轨迹裁决，输出含 SHA-256 的 `grade.json`。证据存储为 raw 镜像、串口文本和 JSON，无外部评分数据库依赖。

## 4 模块与接口

| 模块 | 实现 |
| --- | --- |
| 内核计量 | 继承 410–413，414 提供 120 B 设备计量。固定设备层记录真实读写、批写、刷盘及日志头和载荷。系统调用分发支持 5 参数，内核栈为 4 页 |
| 学生代码输入 | 接收 `easy-fs/src` 中的 `durable.rs`、`durable/*`、`journal.rs`、`read_ahead.rs`、`layout.rs`、`lib.rs`，以及 `os/src/fs/{durable.rs,mod.rs}` 和 `os/src/syscall/fs.rs`。逐路径检查常规文件类型和符号链接 |
| 主机测试 | 目录、缓存、恢复与性能各为独立 Cargo 目标。E1/E2/E3 分别探测对应接口，按 `links`、`read_ahead`、`group_commit` 运行 |
| 客机测试 | 自研程序注入临时 `user/` 副本。固定镜像工具创建缓存热点、覆写、跨块和选做夹具。种子从宿主经串口输入，重启前后使用同一值 |
| 发布镜像 | `oj/Dockerfile.oj-grader-lab3` 在构建阶段锁定并预取 `os`、`user`、`easy-fs`、`easy-fs-fuse` 依赖，预编镜像工具和主机测试依赖。运行阶段使用离线 Cargo |

## 5 规格修订与关键判据

**L3-1。** L2A 在实际 16 槽下经公开接口复现命中提升和淘汰，使用独立盘面重放比较热块及牺牲块的设备读证据。inode 元数据占用真实槽位，报告同时记录应用请求与缓存访问。J3C 将 F2 的落盘前、落盘后错误注入设备，在旧挂载上要求 `read_at`、`write_at`、`create` 返回 `RecoveryRequired` 且设备增量为 0，再重挂载核对内容和后续写入。

**L3-2。** D1D 由多进程并发执行 `chdir` 和 `mkdirat`。固定 `SleepRwLock` 只记录获取、释放、阻塞及唤醒。同名创建只有一个成功，目录和哨兵内容一致，轨迹中的写重叠计数为 0。

**L3-3。** 主机必做目标和选做目标分别按名编译。选做能力缺失时输出 `SKIP reason=not_implemented`，`FS_LINKS` 由宿主依据接口探测设置。隔离验收读取历史提交 `4406052` 的真实源文件，保留该版本的目录、LRU 与 WAL 实现。

J3D 核对日志槽、有效提交头、原位块和全零清头间的四次真实 flush。日志槽和对应原位块按 512 B 原样比较。E3 用两进程写入不同文件并重启验读，统计同一个提交头是否包含两个目标块，再和同载荷串行写入对比。

## 6 可重复性与隔离

固定基线由学生起点的 FIFO／直写实现构建，使用五轮相同负载，保留二进制、夹具、环境和原始记录摘要。团队消融使用 `FS_CACHE=fifo|lru` 与 `FS_WAL=off|on` 四种参考配置。预读对照在临时参考树把打开文件的预读分发切换为普通读取，继续使用相同的母盘、三次连续读取和 LRU/WAL 配置。分数使用功能、物理事件和设备计数，耗时作为同机对照。所有学生输入在单独 tmpfs 树构建，原 `user/` 子模块由无泄漏脚本检查。

## 7 实机问题与处理

初次打包时，通用二进制排除规则也排除了 RustSBI 固件。独立启动日志定位到 QEMU 无法加载固件，镜像随后显式包含 `bootloader/rustsbi-qemu.bin`。参考内核关闭链接分发时，编译器拒绝未使用的链接函数，函数定义与分发已采用一致的条件。

QEMU 恢复启动后，带种子的 shell 指令返回 `exec=-1`。课程 shell 将整行解释为可执行文件名，D1C、R3 和跨块重启案例改用固定宽度串口种子。414 调用显式清零保留寄存器，主机 Cargo 结果从测试行中提取结构化指标。跨块用例完成真实读写后曾在计算吞吐时触发客机非法指令。客机采用整数定点数报告 MiB/s，保留原始字节和微秒计数。首次失败命令、构建日志和串口诊断保存在实机闸门目录。

## 8 交付清单

| 交付项 | 位置 |
| --- | --- |
| 学生起点 | `/opt/oj/repo-lab3`，`a09d9893e1e874f2ecadd82febfa7fbb8ac65c41` |
| 参考提交 | `/opt/oj/repo-lab3-answer`，`d5edb89ba3787f914a0f7cd57d3ab611e33cca17` |
| 镜像 | `oj-grader-lab3:8.2.2`，`sha256:f02048cb0b103bddaf4b12a408d3d10f4ca608849df56dd124b8e512972736e2` |
| 评分 | 参考 `grade.json`、仅必做 `grade-required-only.json`、学生起点 `grade-starter.json` |
| 原始数据及汇总 | CSV `lab3_raw.csv`、汇总 CSV `lab3_summary.csv`、汇总 JSON `lab3_summary.json`、运行清单 `lab3_manifest.json`、官方基线 `baseline_lab3_fifo.json` |
| 图表 | [FIFO／LRU](../../../内核测试/reports/charts/lab3/fig1_cache.png)、[直写／WAL](../../../内核测试/reports/charts/lab3/fig2_wal.png)、[路径深度和跨块](../../../内核测试/reports/charts/lab3/fig3_paths_bulk.png)、[预读与合批](../../../内核测试/reports/charts/lab3/fig4_extensions.png) |

## 9 验收过程与复现

完成固定基座、测试和镜像打包后，使用同一颗 CPU 采样官方起点，再依次运行主机闸门、三种提交的独立评分、兼容回归及消融。构建、负例、组态与串口证据分别保留在 `/opt/oj/lab3-validation/gates`、`/opt/oj/lab3-validation/gates/host-aa8kwo`、`/opt/oj/lab3-validation/gates/team` 和 `/opt/oj/lab3-validation/output`。

```bash
# 在 qsnas 的 /opt/oj 上，由宿主启动同一发布镜像
bash /opt/oj/lab3-validation/run-grade.sh reference
bash /opt/oj/lab3-validation/run-grade.sh required-only
bash /opt/oj/lab3-validation/run-grade.sh starter
# 团队环境的容器命令
python3 UTtests/bench_lab3.py --all --plot --reps 3 --out-dir /out/bench
python3 UTtests/bench_lab3.py --from-raw /out/bench/lab3_raw.csv --plot
```

## 10 闸门证据

| 闸门 | 实测结果 |
| --- | --- |
| 兼容回归 | `test_flat_fs.py`与原有文件系统、扩展回归通过。三个阶段各 25/25 |
| 无泄漏 | 两树固定文件校验通过，起点显式 LRU/WAL-on 均命中预期编译诊断。起点和答案的九个构建配置满足各自判据，`user/` 子模块工作区干净 |
| 参考提交 | 必做 95/95，选做 20/20 |
| 仅必做与学生起点 | `4406052` 得 95/95，起点得 16/95。两者的 E1/E2/E3 均为 `SKIP reason=not_implemented` |
| 定向负例 | N1 FIFO 热块淘汰、N2 直写绕过 WAL、N3 取消恢复栅栏、N4 接受文件 chdir、N5 逐笔提交均命中目标 |
| 消融与重绘 | 四组必做配置各三轮。顺序预读开关各五轮，同载荷串行和并发合批分别采样。原始 CSV、聚合 JSON 与四张图完成，`--from-raw` 重绘通过 |
| 归档 | 本报告、三份评分、基线摘要、CSV、JSON 和四张图均写入共享盘 |

N1 同时使 L2B 检测到热点回读。N2 使 J3C 的 F2 故障窗口失去触发条件。两者均保留同组其余独立用例的结果。三份评分均校验规范化 JSON 的 SHA-256。

```text
reference: 95/95 + 20/20 SHA256=658bc68ccba01124e4564a7710ff0bcffa22ad538b665c907904b5aab0151b01
required-only: 95/95 + 0/20 SHA256=54662231ef6dff248bb591029271c2c47bc50af26d63c737159afe6faf534bd1
starter: 16/95 + 0/20 SHA256=4a276130fd6fbf6e7e08557576eabe95a7a96b914047b1beaa9e1867e5203114
```

## 11 实测结论

缓存场景中，官方 FIFO 五轮均读盘 180 块，参考 LRU 读 80 块，其中热点数据块回读 0 次。等长覆写场景中，直写写入 2 块并刷盘 1 次。参考 WAL 写入 6 块并刷盘 4 次，日志槽与原位块的内容匹配，冷启动读回通过。

三次连续 512 B 读取中，关闭预读时第三次需求窗口读入第三块 1 次。启用预读后，第二次读取就预取第三块 1 次。E3 的四轮并发和四轮串行各写 8 笔，并发提交头 4 次，串行提交头 8 次。合批数据通过同盘重启检查。
