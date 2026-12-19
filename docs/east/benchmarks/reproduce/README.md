# RV64 内核对照实验复现说明

## 只复核数字

以下命令在本目录执行。需要 Python 3.10 或更高版本。

```bash
mkdir -p replay
unzip ../logs.zip -d replay
(cd replay && sha256sum -c SHA256SUMS && python3 ../analyze.py)
cmp replay/raw.csv ../raw.csv
cmp replay/summary.csv ../summary.csv
```

日志包已经附带主机端缓存计数和各组运行记录。原始输出保留各轮的串口和配置。每个样本的计量单位由对应行的 unit 指明。四分位数使用 Python statistics.quantiles 的 inclusive 方法，IQR 等于 Q3 减 Q1。

| 目录 | 内容 |
| --- | --- |
| series | 教学内核主组，预写 256 页。rc9wide 在 rc9 基础上把管道从 32 B 扩为 512 B |
| size | 改为 32、1024 页的进程与内存测试，每页 4 KiB |
| extra | 三种调度器、四种管道配置、三种 I/O 模式。文件名中的 32 是编译参数，不代表后台工作集 |
| shared | IPC 分支平台原生测试程序的 perf.d 部分 |
| cache-*.log | 主机模拟盘上的确定性访问计数，不汇总主机计时 |
| matched | Linux、CosmOS、AhaCore 兼容版使用同一份带中断重试的 ELF，均为 4 GiB |
| cos | 三内核预跑，CosmOS 使用 4 GiB，另两组使用 1 GiB |
| comp | 前置双内核对照，使用未加入 EINTR 重试的早期 ELF |
| standard | musl 国赛工具选测。commands.txt 是实际命令，assets.json 是文件摘要 |
| smoke*、cosmoke、cosdiag、std、stest | 调试轮，含超时、失败和配置探索。与正式结果隔离 |

## 准备工作区

将复现目录复制到独立的 Linux 工作区，再准备下文的仓库和工具。使用 QEMU 8.2.2、GNU RV64 bare-metal GCC 13.2.0、binutils 2.42。Rust 的教学分支与 ch5 使用 nightly-2024-05-02，ch9 使用 stable 1.99.1。安装 riscv64gc-unknown-none-elf 目标。根据 `versions.json` 把各仓库检出到下列独立目录。测试目录请使用全新副本，以免覆盖自己的 user 或磁盘文件。

- `aha`、`mm`、`ipc`、`fs`、`rc5` 来自 https://github.com/Snowed-night/AhaCore ，依次取 lab5_answer、lab2_answer、lab3_answer、lab4_answer 和原始 ch5 提交。对应目录内用 `git apply ../目录名.patch` 应用测量补丁。保留原 Cargo.lock，缺失时从 locks/ 补入。专用用户程序通过 user/build/elf 直接嵌入，不需要初始化这些副本的用户子模块。
- `xv6` 来自 https://github.com/mit-pdos/xv6-riscv 。应用 xv6.patch 后执行 `make -C xv6 kernel/kernel mkfs/mkfs`。
- `rc9` 来自 https://github.com/rcore-os/rCore-Tutorial-v3 。先应用 rc9-ref.patch。旁边的 vdrv 和 lose 目录分别放置 rcore-os/virtio-drivers 的 4ee80e5 和 yfblock/lose-net-stack 的 db42380。复制 os/src/linker-qemu.ld 为 os/src/linker.ld，在 os 中使用 LOG=WARN cargo build --release，将内核以 riscv64-unknown-elf-objcopy -O binary 转到 out/rc9.bin。另在 easy-fs-fuse 中运行 cargo build --release。等容量组从干净版本改用 rc9.patch 编译到 out/rc9wide.bin。两份补丁不能叠加。改动仅涉及同版依赖位置、允许用户读取时间、静默空闲循环，以及等容量组的容量常量。
- 原生内核通过启动设置 scounteren.TIME 允许用户读时间。仅启用计时权限，不调整内核时间片。rCore ch9 使用自带 RustSBI，ch5 和 AhaCore 使用 AhaCore 固件，xv6 使用其机器态引导。
- 在 aha/easy-fs-fuse 中编译 `cargo build --release --bin oj4_fixture`，从根目录运行 `aha/easy-fs-fuse/target/release/oj4_fixture empty out/empty.img`。构建脚本默认离线模式，首次构建前先在各目录执行 cargo fetch。

## 教学组复跑

建议先备份原始数据。run.py 会在当前目录写 out/work.img 并终止自己的 QEMU 进程。各批次必须串行执行。主机没有逻辑 CPU 6、8 时统一改为同一对非兄弟逻辑 CPU，并单独注明。本组测试为 1 个来宾 CPU，主机两个逻辑 CPU 用于 QEMU 及其辅助线程。

```bash
bash build.sh 256 rc5 rc9 xv6 aha mm mm-eager
cp out/rc9-256.elf out/rc9wide-256.elf
cp out/rc9-256.img out/rc9wide-256.img
python3 run.py repeat-main 10 rc5-256 rc9-256 rc9wide-256 xv6-256 aha-256 mm-256 mm-eager-256
for n in 32 1024; do bash build.sh "$n" rc5 rc9 xv6 aha mm mm-eager; done
python3 run.py repeat-size 10 {rc5,rc9,xv6,aha,mm,mm-eager}-{32,1024}
for mode in sched io ipc fs; do bash variants.sh "$mode"; done
python3 run.py repeat-extra 10 sched-rr-32 sched-stride-32 sched-mlfq-32 ipc-poll-byte-32 ipc-poll-slice-32 ipc-block-byte-32 ipc-block-slice-32 aha-A-32 aha-B-32 aha-C-32
```

共享内存使用另一个干净的 lab3_answer 副本，初始化 user 子模块，运行 `taskset -c 6,8 python3 shared.py 副本路径`。脚本调用 UTtests/qemu.py 的正式入口。代码中的 Lab2 表示历史编号。

## Linux ABI 组

- 下载 Debian trixie installer-riscv64 的 netboot 内核并按 versions.json 验证 Image。使用 `bash build.sh 256 linux` 得到静态 ELF 和最小 initramfs。用户程序的最终版本仅在 Linux ABI 编译时增加 EINTR 重试。前置调试轮使用早期 ELF，单次启动记录保留相应摘要。
- AhaCore 兼容版使用团队的本地候选 `fd02592`。将该版本内核复制到 adapter/target/kernel-rv，并用 versions.json 核对摘要。公开仓库提供本轮的测量程序、运行配置和原始结果。候选内核及其开发补丁由团队另行归档。OSCOMP_HOME 指向已展开的国赛环境，需包含 image、manifest.json、tools、bin/large-disk.img、contest.img 和可写 results 目录。每次使用新实验编号。
- CosmOS 取本地参赛仓库 bbfbc17。os/cargo-config 复制到 os/.cargo。原仓库指定 nightly-2025-01-18，本机使用 RUSTUP_TOOLCHAIN=stable RUSTC_BOOTSTRAP=1，编译参数为 `cargo build --release --target riscv64gc-unknown-none-elf --no-default-features --features ext4,legacy-vdb-names,trap_context_cache,process_identity_cache,return_work_cache,current_task_cache,io_perf_counters,cosmos-meminfo`。objcopy 转为 out/cosmos.bin。将 out/linux-256.elf 同时放到 out/cosmos-256.elf 和 root/sbin/init，建立空的 root/{etc,dev,proc,tmp,sys}。对一个全新的 64 MiB 普通文件 cosmos.img 用 mkfs.ext4 -b 4096 -d root 打包。仅使用文件镜像。
- 在新的实验工作区执行 `python3 compat.py matched 10` 和 `python3 standard.py standard 10`。matched 模式将三台来宾统一为 4 GiB。standard 模式使用国赛镜像中的 musl 工具与依赖文件，调整了测试时长与校准参数。测例镜像、第三方内核及编译工具需要单独准备。
- 复跑数据需放回表中约定目录后再运行 analyze.py。不得混用不同配置和调试轮数据。
