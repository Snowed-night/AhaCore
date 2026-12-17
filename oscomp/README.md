# AhaCore 国赛 RV64 适配

此分支基于 `oscomp-rv64-lab5` 的 `3e99319`，教学基线为 `lab5_answer` 的 `a65837ef`，沿用五个课程实验和原来的 `user` 子模块。国赛程序通过独立入口加载。默认构建继续使用课程程序。请在单独的检出目录里运行国赛测试。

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
- `os/src/fs/linux.rs` 和 `easy-fs/src/durable/links/linux.rs` 在原 DurableFs 上处理目录描述符、定位读写、链接、改名和截断，沿用原来的缓存、日志和块设备请求队列。文件身份和权限元数据暂存于本次启动，未写入教学磁盘。
- `oscomp/vm.py` 用总线 0 接交换盘、1 接 DurableFs 工作盘、2 接国赛镜像。工作盘和国赛镜像使用快照。程序文件按清单打包后由 QEMU 放入独立输入区，串口记录来自来宾内实际执行的 ELF。

## 增强分支的边界

- `easy-fs/src/durable/index.rs` 在 128 字节 inode 中保留 28 个直接槽和一级索引。超过旧上限时将原二级索引接入三级树。空洞按需分配，读取返回零。新内核可读旧盘，旧内核无法解释升级后的索引。只用新建工作盘测试，避免回写课程镜像。
- Linux 文件操作检查文件属主、有效身份和逐级目录搜索权限。身份和权限管理仅覆盖来宾启动期。Linux 的 uname 报告 Linux，release 保留 AhaCore。两种 ALARM 时钟可读取时间和精度，尚不支持唤醒硬件。
- `os/src/task/linux_core.rs` 在信号终止时检查转储额度和访问权限，将寄存器和额度内的驻留私有页写成 RV64 ELF，优先保留栈。仅支持单活跃主线程，文件发布成功才置转储位。
- 进程地址空间限额按虚拟页计算。只有显式指定 `--as-mib` 的对照启动才会预设限额。未加入网络、VFAT 挂载、实时调度或多核支持。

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
# 仅首次初始化空目录时运行。已有工作盘时跳过此行。
bash oscomp/mkdisk.sh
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

执行计数只统计完整通过或有效测量的记录，官方分数另按判分脚本计算。LTP 部分通过的检查点仍有分值。UnixBench 没有配套判分器。

### 镜像脚本和独立诊断

```bash
for lib in musl glibc; do
    for group in ltp libcbench lmbench iozone; do
        python3 oscomp/run.py "$group-$lib" "$tag-original-$group-$lib" --script --timeout 1800
    done
done
bash oscomp/probe-build.sh
python3 oscomp/run.py libcbench-musl "$tag-probe" --probe --timeout 60
for mb in 16 24 32 64; do
    python3 oscomp/run.py libctest-glibc "$tag-limit-$mb" --supply both --as-mib "$mb" --timeout 65
done
```

LTP 原脚本遍历本次打包的目录，其中只有清单所列 240 个程序和它们的助手。未装入的程序没有得分。诊断探针单独打包，不参与排名。限额实验对整组 217 项生效，保留不限额的对照结果。
