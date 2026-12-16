# AhaCore 国赛 RV64 适配

此分支基于 `lab5_answer` 的 `a65837ef`，沿用五个课程实验和原来的 `user` 子模块。国赛程序通过独立入口加载。默认构建继续使用课程程序。请在单独的检出目录里运行国赛测试。

## 构建

在仓库根目录初始化子模块。使用课程 Rust 工具链、`riscv64gc-unknown-none-elf` 目标和锁定的依赖。

```bash
git submodule update --init
bash oscomp/build.sh
```

`oscomp/target/kernel-rv` 是交给 QEMU 的内核 ELF。运行器通过本地路径依赖 `user_lib`。构建脚本把入口程序写入 `oscomp/target/elf`，只在构建这份内核时设置 `OSCOMP_RUNNER`。课程的配置文件、实验入口和 `user` 仓库无需打补丁。

## 从进程启动到磁盘访问

- `os/src/loader.rs` 读取来宾程序和参数，`os/src/mm/memory_set/linux_elf.rs` 装载静态 ELF 或带解释器的 ELF。进程在 exec 时确定 ABI，`os/src/syscall/mod.rs` 据此区分同号调用。课程的 `vm_stat` 等入口仍由原生分发表处理。
- `os/src/trap/mod.rs` 先调用课程内核的 `resolve_fault`，处理惰性分配、换入和写时复制。Linux 文件映射和共享零页使用已有页表、页帧引用和 COW，单独管理映射生命周期，不将这些页加入课程 Clock 置换队列。内核写入共享映射时补记脏位。
- `os/src/syscall/linux_thread.rs` 复用线程、内核栈和等待队列处理线程退出与唤醒。原有 MLFQ 负责调度。信号帧写入用户栈前释放线程借用，避免写时复制再次访问同一线程时冲突。
- `os/src/fs/linux.rs` 和 `easy-fs/src/durable/links/linux.rs` 在原 DurableFs 上处理目录描述符、定位读写、链接、改名和截断，保留原来的磁盘布局、缓存、日志和块设备请求队列。单次启动模拟的文件属性随来宾退出而消失。
- `oscomp/vm.py` 用总线 0 接交换盘、1 接 DurableFs 工作盘、2 接国赛镜像。工作盘和国赛镜像使用快照。程序文件按清单打包后由 QEMU 放入独立输入区，串口记录来自来宾内实际执行的 ELF。

本次沿用上一版国赛兼容功能，没有补写 Socket、VFAT、动态挂载、实时调度或缺失的系统调用。兼容层的能力与默认教学分支分开统计。

## 运行与评分

测试需要 Linux、Python 3.10 以上、可运行离线 QEMU 镜像 `oj-grader-lab4:8.2.2` 的 Docker 环境，以及已有的 RV64 国赛数据目录。分支中不提交镜像、外部库、判分脚本和原始测例。目录约定如下。

| 路径 | 内容 |
| --- | --- |
| `contest.img`、`image/{musl,glibc}` | [pre-20250615](https://github.com/oscomp/testsuits-for-oskernel/releases/tag/pre-20250615) 镜像和保留执行位的解包文件 |
| `manifest.json`、`tools/score.py`、`judge/` | 固定的选测清单、本地串口解析程序和配套判分器 |
| `bin/large-disk.img` | 已初始化的 DurableFs 工作盘 |
| `followup16/lib/overlay/`、`tools/fixtures/unixbench/sort.src` | 仅在补环境对照时使用的 RV64 库、locale 和输入数据 |
| `results/` | 每次启动的串口输出、输入摘要、命令和 QEMU 参数 |

`OSCOMP_HOME` 使用绝对路径。每轮用新前缀，避免覆盖历史记录。下例从仓库根目录执行。

```bash
export OSCOMP_HOME=/path/to/rv64-data
tag=$(date -u +%Y%m%dT%H%M%SZ)
bash oscomp/suite.sh musl "$tag-raw"
bash oscomp/suite.sh glibc "$tag-raw"
bash oscomp/scripts.sh "$tag-script"
bash oscomp/supplement.sh "$tag-env"
python3 oscomp/grade.py "$tag-raw" "$OSCOMP_HOME/report-$tag" \
    --scripts "$tag-script" --supplement "$tag-env"
```

- `suite.sh` 按清单启动 12 组，两套库各 628 条。LTP 每套选跑 240 条。iPerf、Netperf 和 CyclicTest 只保留脚本实测结果。来宾中断时从尚未启动的命令继续，已经失败的命令不会被跳过后改记成功。
- `scripts.sh` 直接运行 Basic、BusyBox、Lua、LibcTest 原脚本，并单列 Basic 补执行位和 glibc 补依赖的对照。原脚本和逐条启动的分母可能不同。
- `supplement.sh` 按原命令复跑 glibc LibcTest、LmBench 的 exec 和 UnixBench 的三条 shell 负载。分别增加运行库及 locale、提前复制 hello、提供 sort.src 并给两个原始脚本加来宾执行位。
- `grade.py` 对照内核和工作盘摘要，从串口重新判分。原输入和补环境分别存入 `standard/`、`supplied/`。补环境方案按测例 ID 替换实际复跑项，保留其他项。成对数据写入 `逐项成绩.csv`，`分段判分.csv` 列出各次启动的判分器原始分数，`性能结果.csv` 保存单位和原文。

本地百分制按清单中完整通过或有效测量的位置数除以清单总数计算。部分通过、跳过、未运行、超时、零计数和依赖失败都得零分。性能用例只对有效测量计一次，原始性能数值另列。UnixBench 无配套判分器。不同组的检查点和性能分数不直接相加，本地覆盖分不能换算成比赛排名。
