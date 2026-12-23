# 五项实验的算法对照实测

[项目首页](../../../README.md) · [逐轮数据](measurements.csv) · [设备事件记录](device-events.csv) · [跨内核对照](../benchmarks/README.md)

本页对应答辩材料中的单内核复测。每组固定用户程序与负载，改变所研究的机制。各组运行 10 轮，表中使用中位数，图中误差线表示第 25 至第 75 百分位。每轮先计算本轮的指标，再对十轮结果取中位数。例如，短任务首次响应时间是每轮短任务首次获得 CPU 的平均等待时间。

## 复测环境与版本

2026 年 12 月 21 日，AMD Ryzen 9 7945HX，WSL2 Ubuntu，QEMU 8.2.2 TCG，RustSBI，单核 RV64，Rust `nightly-2024-05-02`。同组使用相同的宿主 CPU 绑定，按轮次轮换配置顺序。不同模块可能同时运行，绝对耗时受宿主负载影响。主机模拟盘和 QEMU 来宾使用各自的访问序列。

| 实验与参考提交 | 数据编号 | 重点观测 |
| --- | --- | --- |
| [Lab 1 · 5d809c2](https://github.com/Snowed-night/AhaCore/tree/5d809c2) | L1-01～03 | 固定立即复制，比较 RR、Stride、MLFQ，再改变优先级提升周期和时钟频率 |
| [Lab 2 · e8cf593](https://github.com/Snowed-night/AhaCore/tree/e8cf593) | L2-01～04 | 固定 MLFQ，比较立即复制、COW 与直接创建进程。另测零页、FIFO 与 Clock |
| [Lab 3 · 8de6359](https://github.com/Snowed-night/AhaCore/tree/8de6359) | L3-01～03 | 区分轮询和阻塞、逐字节和批量复制、管道和共享内存 |
| [Lab 4 · 3be0cc1](https://github.com/Snowed-night/AhaCore/tree/3be0cc1) | L4-01～04 | 区分设备实际读块、模拟盘命中率、日志持久化开销、预读与合并提交 |
| [Lab 5 · 687f27f](https://github.com/Snowed-night/AhaCore/tree/687f27f) | L5-01～04 | 比较逐块等待、多请求逐项通知、批量通知。另测同块读合并、混合负载与宿主 CPU 绑定范围 |

以上提交保留复测时的版本。后续仓库已统一五实验版的脚本编号。每个实验的评测分数来自服务器复评，见[课程评分记录](../reports/00-总览与测试结果速查.md)。本页只报告具体负载的实测值。

## 如何复核结果

在 [measurements.csv](measurements.csv) 中按图号、指标、图例和横坐标筛选一行。第 1～10 轮是本轮复测的输入值。下面的命令可在本目录核对所有记录的中位数。

```bash
python3 - <<'PY'
import csv, math, statistics
with open("measurements.csv", encoding="utf-8-sig", newline="") as f:
    rows = list(csv.DictReader(f))
for row in rows:
    runs = [float(row[f"第{i}轮"]) for i in range(1, 11)]
    assert math.isclose(statistics.median(runs), float(row["中位数"]), abs_tol=1e-5), row
print(len(rows))
PY
```

### 请求数与耗时

![同一冷块的并发读取合并](read-coalescing.png)

- **同块读合并（L5-02）**　4 个读者并发读取同一冷块。关闭合并时，总耗时的四分位区间为 2.530～2.644 ms，开启后为 2.468～2.560 ms。两组区间有重叠，设备请求数的变化更稳定。
- **批量通知（L5-01）**　32 KiB 写入负载中，逐项通知和合并通知分别触发 257 和 145 次通知。该轮写入窗口的中位数分别为 73.62 和 99.07 ms。减少通知次数不保证缩短这组负载的耗时。宿主 CPU 绑定的影响另见 L5-04。
- **单次事件轨迹**　在 [device-events.csv](device-events.csv) 中，9 个块写请求分为 5 项和 4 项发布，分别通知设备一次。队列有 16 个描述符，首批 5 项占用 15 个，回收资源后才能继续发布。该记录用于核对事件顺序。

### 数据处理说明

Lab 4 的主机端初次构建缺少 Cargo.lock，补齐锁文件后按相同配置和断言重跑受影响的 30 条主机记录，已成功的 QEMU 记录保持不变。L5-04 使用 128 KiB 负载，与 L5-01 的 32 KiB 负载分开统计。跨内核报告使用另一组内核版本和测试程序，两批结果分别比较。
