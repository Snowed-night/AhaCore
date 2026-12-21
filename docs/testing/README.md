# 教学内核测试与 RV64 兼容性评测

[项目首页](../../README.md) · [实验指导书](../guides/README.md) · [测试报告](reports/00-总览与测试结果速查.md) · [测试规范](specs/README.md) · [跨内核性能对比](benchmarks/README.md)

## 本地评测与提交

[AhaCore 评测平台](https://seclog.91666.icu:60000/?lab=proc) 提供实验起始代码下载、提交与复评。按[本地评测指南](local-judge-commands.md)下载完整评测包并准备依赖。在解压目录运行 `make judge` 查看完整成绩，运行 `make judge-watch` 监听修改，运行 `make pack` 重新评测并生成提交包。分关测试使用 `make judge JUDGE_ARGS="--only 套件名"`。

| 实验 | 回归测试 | 各关套件（按关卡顺序） | 性能测试 |
| --- | --- | --- | --- |
| [Lab 1 进程管理](../guides/lab1.md) | `USERTEST UTBASE_PERF` | `MLFQ_STAGE1`、`MLFQ_STAGE2`、`MLFQ_STAGE3` | `LAB1_PERF` |
| [Lab 2 内存管理](../guides/lab2.md) | `MM_REG` | `MM_STAGE1`、`MM_STAGE2`、`MM_STAGE3`、`MM_STAGE4` | `MM_PERF` |
| [Lab 3 进程通信](../guides/lab3.md) | `LAB3_REG` | `IPC_STAGE1`、`IPC_STAGE2`、`IPC_STAGE3` | `LAB3_PERF` |
| [Lab 4 文件系统](../guides/lab4.md) | `LAB4_REG` | `FS_STAGE1`、`FS_STAGE2`、`FS_STAGE3`、`EXT4`（选做） | `LAB4_PERF` |
| [Lab 5 块设备 I/O](../guides/lab5.md) | `LAB5_REG` | `IO_STAGE1`、`IO_STAGE2`、`IO_STAGE3` | `LAB5_PERF` |

例如，进程通信的原子短写与批量传输用 `make judge JUDGE_ARGS="--only IPC_STAGE2"` 测试。性能套件不计入功能分。单独采集性能时，使用 `make judge JUDGE_ARGS="--only LAB3_PERF --json out/perf.json"` 导出进程通信的性能记录。即使终端显示功能分 `0 / 0`，仍可在 `out/perf.json` 的 `items` 中查看各项状态及指标。

## 分支回归测试

在 Git 工作区切换到对应分支后，执行 `git submodule update --init --recursive`，再从仓库根目录运行下列命令。分支脚本用于检查内核行为。提交到评测平台时，须将修改同步到对应完整评测包。

| 实验 | 分支 | 命令 |
| --- | --- | --- |
| 基线内核 | `main` | `python3 UTtests/test_baseline.py` |
| Lab 1 MLFQ | `lab1_answer` | `python3 UTtests/test_lab1.py --stage 3` |
| Lab 2 内存管理 | `lab2_answer` | `python3 UTtests/test_cow.py`、`python3 UTtests/test_vm.py`、`python3 UTtests/test_vm.py --fifo` |
| Lab 3 进程通信 | `lab3_answer` | `python3 UTtests/test_ipc.py` |
| Lab 4 题目基线 | `lab4` | `python3 UTtests/test_flat_fs.py` |
| Lab 4 文件系统 | `lab4_answer` | `python3 UTtests/test_fs.py --extensions` |
| Lab 5 设备 I/O | `lab5_answer` | `python3 UTtests/test_io.py` |

Lab 4 主机端测试使用 `cargo test --manifest-path easy-fs/Cargo.toml`。各关的原生测试命令见对应指导书第 5.1 节。

[回归输出摘录](evidence/regression.txt) · [缓存与日志计数](evidence/cache-wal.txt) · [RV64 分项数据](evidence/rv64.csv)

## 1. 教学内核实测

2026-12-18 在独立工作区复测。教学内核为 [lab5_answer · a65837e](https://github.com/Snowed-night/AhaCore/tree/a65837e)，用户程序为 `a059366`。使用单核 QEMU virt 8.2.2、RustSBI、Rust `nightly-2024-05-02`。文件系统故障注入另用主机端模拟块设备。各项记录一次固定测试序列的结果，不据此推算其他负载的平均性能。

| 实验 | 负载与指标 | 结果 |
| --- | --- | --- |
| 进程管理 | 检查就绪顺序、累计配额、抢占和提升事件 | 三阶段调度检查均通过 |
| 内存管理 | 申请 1,024 页，读前 512 页，再写其中一页 | 私有驻留数据页依次为 0、0、1。首次写入仅增加 1 个页帧 |
| 内存管理 | 驻留阈值为 64 页，写页 0～64，重读页 1，再写页 65 并读页 1 | FIFO 额外换入 1 次，Clock 为 0 次。Clock 清除了 65 次访问位 |
| 进程通信 | 共享内存、原子短写、大块传输、线程参数、条件变量与 COW | 6 个用户态程序通过 |
| 文件系统 | 目录、链接、预读、事务、缓存与故障恢复 | 22 项主机测试通过。QEMU 使用同一镜像重启，写入与读回共 4 项通过 |
| 设备 I/O | 固定批量写入，同块并发读、读失败与写后读 | 三组均发布 257 项请求，合并通知后减少 112 次通知 |

### 管道的 64 字节边界

在 [lab3_answer · cf94243](https://github.com/Snowed-night/AhaCore/tree/cf94243) 额外执行 `python3 UTtests/test_ipc.py --stage 2`。线程和进程两种写者分别测试 63、64 字节记录，每组 64 条，交错记录均为 0。65 字节请求在空间受限时先写入 16 字节，说明长请求允许分段。另一次跨环传输共 65,536 字节，收发双方的 CRC32 校验值均为 `5f97ede2`。[三项原始指标摘录](evidence/ipc-stage2.json)

### 为什么统计通知次数

[设备测试](https://github.com/Snowed-night/AhaCore/blob/a65837e/UTtests/test_io.py)在相同镜像初态下运行三种模式，统计 VirtIO 发布的读、写和刷盘请求，以及通知设备的次数。

| 模式 | 提交方式 | 请求数 | 通知次数 |
| --- | --- | ---: | ---: |
| A | 逐块等待 | 257 | 257 |
| B | 多项在途，每项通知一次 | 257 | 257 |
| C | 多项在途，每批通知一次 | 257 | 145 |

从 B 到 C，设备通知次数减少 **43.58%**。请求数量保持不变，因此可以把通知次数的变化归因于通知合并。该指标不能换算为吞吐率提升。脚本还检查描述符不足时能否继续提交，以及两个线程读取同一冷块时是否只发生一次设备读取。

### 可靠性的代价

[缓存与日志测试](https://github.com/Snowed-night/AhaCore/blob/a65837e/easy-fs/tests/lab3_perf.rs)中，18 次读取分别访问 inode 和数据块，共 36 次缓存访问，命中 20 次，设备读取 16 块。热点数据块未被重复读取。

写两个目标块时，直接写入需要 2 次块写和 1 次刷盘。开启重做日志后需要 6 次块写和 4 次刷盘，额外写入两个日志块及两次提交头。故障测试在各个刷盘点模拟失败并重新挂载，验证两个目标块保持完整的旧版本或新版本。测试范围限于模拟设备的持久化模型。

### 复现 a65837e 的回归结果

按[构建说明](../../README.md)准备工具链。下列命令在仓库根目录执行。使用全新克隆，避免覆盖本地实验修改。指导书在 `main` 分支，切换分支前可在浏览器中打开。

```bash
git switch --detach a65837ef0c74e6f9e0e7393aff28f6d9c7ece419
git submodule update --init --recursive
export PYTHONPATH=UTtests AHA_QEMU_TIMEOUT=90
python3 UTtests/test_lab1.py --stage 3
python3 UTtests/test_cow.py
python3 UTtests/test_vm.py
python3 UTtests/test_vm.py --fifo
python3 UTtests/test_ipc.py
cargo test --manifest-path easy-fs/Cargo.toml
cargo test --manifest-path easy-fs/Cargo.toml --test lab3_perf -- --nocapture --test-threads=1
python3 UTtests/test_fs.py --extensions
python3 UTtests/test_io.py
```

[回归摘录](evidence/regression.txt)保留脚本输出中的通过标记和计数。额外复测的 `main`、`time` 来自基线 `c0675d9`，`lab2-*` 来自 `e8cf593`，`dev-*` 来自 PR #12 的 `9df637f`。另在 `lab1_answer`、`lab3_answer`、`lab4_answer` 分别运行了调度三阶段、进程通信、文件系统扩展测试，输出以相应分支命名。其余段落来自 `a65837e`。集成分支与教学分支的 I/O 测试负载不同，不跨版本比较通知次数。

## 2. 国赛 RV64 兼容性评测

**以下为本地复算，未向国赛平台提交。** 测试使用独立的 Linux 兼容分支，考察用户程序和系统调用兼容性。教学内核的优化效果见上一节。华东区域赛没有给出将这些分数折算为初赛得分的规则。

| 运行范围 | Basic 原入口 | 仅为 Basic 脚本补执行权限 |
| --- | ---: | ---: |
| [公开增强版 6ea897f](https://github.com/Snowed-night/AhaCore/tree/6ea897f)，每套运行库选跑 240 项 LTP | 852.3445 | 1,036.3445 |
| 本地候选版 `25fb4e0`，全目录分批诊断，部分分项复用归档 | 1,101.0616 | 1,285.0616 |

- **脚本权限**。两套运行库的 `basic/run-all.sh` 在镜像中的权限均为 `0644`，直接执行失败。对照组只补执行位，每套取得 92 分，合计增加 184 分。该变化来自运行条件。
- **LTP 覆盖**。分批诊断尝试 musl 2,820 个、glibc 2,840 个目录条目，分别取得 2,672 和 2,684 条判分记录。其余条目中断或未产生判分记录，计零。通过检查点为 3,015 和 3,104，包含部分通过的用例。原脚本连续执行在本地限时内未完成。
- **可比范围**。候选版重跑两套 Basic、BusyBox、Lua、LTP 及 musl LibcTest，其余分项沿用增强版归档。测试范围和部分环境同时发生变化，两行的差额不能解释为内核性能增益。候选版尚未发布，所附数据可复核汇总计算。
- **计分方法**。按[公开判分代码](https://github.com/oscomp/autotest-for-oskernel/blob/d1bb3a3c4b27274e196a2648518525c1a304e339/kernel/postwork.py#L219-L283)仅输入 RV64 的 21 个分项。每套 LTP 的原始检查点数分别限制在 0～10,000，按下式换算后加上其他分项。网络和实时测试的零分保留。全国赛公开榜还涉及另一架构，此处不报告全国排名。

```text
LTP(x) = 500 × log10(1 + 9 × x / 10000)
候选版原入口 = 526.6441343 + LTP(3015) + LTP(3104) = 1101.0616
```

下载 [rv64.csv](evidence/rv64.csv) 后可在文件所在目录运行下列代码。前 21 行是分项原值，末行 `rank` 是判分器输出的浮点总分。

```python
import csv
import math

with open("rv64.csv", encoding="utf-8") as source:
    rows = list(csv.DictReader(source))
assert len(rows) == 22 and rows[-1]["group"] == "rank"
for column in list(rows[0])[1:]:
    total = 0.0
    for row in rows[:-1]:
        value = float(row[column])
        if row["group"].startswith("ltp-"):
            value = 500 * math.log10(1 + 9 * min(10000, max(0, value)) / 10000)
        total += value
    assert abs(total - float(rows[-1][column])) < 1e-6
    print(column, round(total, 4))
```

[测试镜像](https://github.com/oscomp/testsuits-for-oskernel/releases/tag/pre-20250615)的 RV64 压缩包 SHA-256 为 `2b59aee4d26681b2d78a8faa615ac216f723a8ea157544e7867bbc8c77aac087`。本地分批诊断内核 SHA-256 为 `0222637b0d1aee6f3d1e5475c055c3d55f036685296b108590f64230016a95ee`。
