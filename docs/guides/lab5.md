# 设备管理：块设备请求排队与中断处理实验

**“两个线程等着读同一个盘块，磁盘读一次够不够？”**

## 一、实验简介

本实验在 AhaCore 的单块读写程序上实现请求排队、同一盘块的并发读合并和批量写入，沿用 Lab4 的文件系统和预写日志。

- **目标**　使多个请求能同时交给设备处理，减少重复读盘和设备通知次数
- **前置**　线程的阻塞与唤醒、设备中断、块缓存、预写日志、`Arc` 与 `VecDeque`
- **验收**　按关检查请求次序、读写结果和出错后的处理，比较三种写入方式的设备通知次数

## 二、块设备请求与中断处理

### 核心规则

**中断驱动 I/O**　驱动程序接收上层的读写要求，将其转为设备请求并启动设备。请求线程可以阻塞，处理机调度其他线程。设备完成后发出中断，驱动回收请求并唤醒等待者。

**本实验的排队方式**　用 `pending` 保存待发布请求。一个请求要用若干描述符说明命令、数据和完成状态在内存中的位置；描述符不足时保留队首，完成中断回收描述符后继续发布。块号说明要访问哪个盘块，`token` 用来从 `in_flight` 找回设备已完成的请求。一次设备通知可以对应多个已发布请求。

**同块并发读取**　同块的并发读可以共用一份未完成的结果，读失败时也要唤醒全部等待者。若中途有写入，写请求入队和完成时各撤销一次原有读登记，使写成功后发起的读取能得到新数据。

### 例子

**例 1（写完以后为什么还会读到旧值）**　盘块中原来存放的是 `17`，写线程要把它改为 `34`。在写请求发出后、写入完成前，线程 A 来读这一块。写线程确认写入成功后，线程 B 再读同一块。**假设驱动只在写请求入队时清理一次登记**，此时 A 的读请求仍留在 `reads` 中。

**思考**　这种情况下，B 能直接等 A 的结果吗？

![写请求入队后 A 才发起读，写成功后 B 应另发读请求](../assets/01-read-after-write.svg)

*图 1　同一盘块的读写次序。虚线表示写入完成，A 的读取与写入有重叠，B 的读取在写入成功之后。*

A 读到 `17` 或 `34` 都有可能。写请求入队时，A 还没来，第一次清理自然找不到它。若写完成时仍保留 A 的登记，B 就可能跟着 A 读到 `17`。所以写完成时还要清掉这条登记。**B 必须读到 `34`。**

这里撤销的只是供后来读者查找的登记。A 仍在等自己的读请求，驱动收到完成中断后仍要把结果交给它。

## 三、实验要求

在 [AhaCore 仓库（lab5 分支）](https://github.com/Snowed-night/AhaCore/tree/487d7def30637cd991cc7d701cd25b669a6897f5) 完成实验，本文所有源码与测试路径均从仓库根目录出发（三关只修改 [os/src/disk.rs](https://github.com/Snowed-night/AhaCore/blob/487d7def30637cd991cc7d701cd25b669a6897f5/os/src/disk.rs#L54)）。题目已接通 PLIC 和单块中断阻塞，`third_party/virtio-drivers/src/blk.rs`（[队列接口](https://github.com/Snowed-night/AhaCore/blob/487d7def30637cd991cc7d701cd25b669a6897f5/third_party/virtio-drivers/src/blk.rs#L264)）已提供发布、通知与回收接口。先看以下函数：

- `easy-fs/src/block_io.rs`：[BlockIo::write_blocks()](https://github.com/Snowed-night/AhaCore/blob/487d7def30637cd991cc7d701cd25b669a6897f5/easy-fs/src/block_io.rs#L29)
- `os/src/disk.rs`：[Disk::transfer()](https://github.com/Snowed-night/AhaCore/blob/487d7def30637cd991cc7d701cd25b669a6897f5/os/src/disk.rs#L84)、[Disk::complete()](https://github.com/Snowed-night/AhaCore/blob/487d7def30637cd991cc7d701cd25b669a6897f5/os/src/disk.rs#L119)

交换盘由 `os/src/mm/swap.rs` 同步读写，`Disk::probe()` 会跳过它；本实验只改工作盘。

| 项目 | 取值或约定 |
| --- | --- |
| 盘块大小 | 512 字节 |
| 设备队列 | 共 16 个描述符，读或写一块需要 3 个，刷盘需要 2 个 |
| `pending` 与 `in_flight` | 前者按入队次序保存待发布请求，后者用 `token` 查找在途请求 |
| `reads` | 用盘块号查找可以合并的读请求。请求结束后删除登记 |

下载 [lab4-judge.zip](../../tools/local-judge/starters/lab4-judge.zip)，按[本地评测指南](../testing/local-judge-commands.md)准备依赖。在解压目录完成实验，测试与提交命令见第五节。

如使用 Git 开发，按[构建说明](../../README.md#实验环境)准备环境，在 Linux 或 WSL2 中获取 `lab5` 分支。最后一条命令检查原有文件系统的写入与重启读回。

```bash
git clone --branch lab5 https://github.com/Snowed-night/AhaCore.git
cd AhaCore
git submodule update --init --recursive
python3 UTtests/test_fs.py
```

---

## 四、实验内容

### 第 1 关　请求排队与完成处理

#### 1.1 管理请求状态

**修改文件** `os/src/disk.rs`

```rust
struct Driver {
    pending,   // 新增：待发布请求的先进先出（FIFO）队列。
    in_flight, // 已发布、待回收的请求，按 token 索引。
    // 移除：等待描述符空位的 resource_wait。
}

struct Completion {
    // 移除：仅保存单项结果的 result。
    remaining, // 新增：该组尚未结束的请求数。
    error,     // 新增：该组的首个错误。
    data,      // 新增：读取结果。
    waiter,    // 等待本组结果的线程队列。
}

impl Disk {
    fn probe();    // 修改：初始化 pending。
    fn transfer(); // 修改：中断模式下将单项请求交给 submit()。

    // 新增：提交一组请求并等待结果。count 为请求数，read_id 为读合并使用的块号。
    fn submit(requests, count, read_id) {
        1. 创建完成状态，每个请求持有同一完成状态的句柄。
        2. 将请求放入 pending，再调用 pump() 尝试发布。
        3. 若 remaining 为 0，返回数据或首个错误。
        4. 否则登记等待者，释放借用后阻塞。醒来后重查。
    }
}
```

#### 1.2 发布与回收

**修改文件** `os/src/disk.rs`

```rust
impl Driver {
    // 新增：按描述符余量发布队首请求。
    fn pump() {
        1. 用 available_descriptors() 取得空位数，用 descriptors() 取得队首请求所需的描述符数。
        2. 空位不足时保留队首，由完成处理回收描述符后再尝试。
        3. 空位足够时取出队首并调用 publish()。成功后按 token 纳入 in_flight。
        4. 发布失败时调用 finish()。发布成功的请求须在本次返回前通知设备。
    }

    fn finish(completion, result); // 新增：记录结果，扣减 remaining，为 0 时唤醒等待者。
}

impl Disk {
    // 修改：完成项回收后继续发布排队请求。
    fn complete() {
        1. 确认设备中断，循环调用 pop_used() 回收完成项。
        2. 按 token 取出请求，调用 finish() 更新该组状态。
        3. 处理完当前完成项后调用 pump()。
    }
}
```

队列有 16 个描述符。普通单块写占用 3 个，空队列可同时发布 5 项。检查第 6 项是否等待描述符回收后继续提交。

### 第 2 关　同一块的并发读取合并

**修改文件** `os/src/disk.rs`

```rust
struct Completion {
    read_id, // 新增：同块读取的块号，其他请求为 None。
}

struct Driver {
    reads, // 新增：按块号登记正在处理的读请求及其完成状态。
}

impl BlockIo for Disk {
    fn read_block(id, dst); // 修改：中断模式下将读请求和块号 id 交给 submit()。
}

impl Disk {
    // 修改：同一块的并发读共用完成状态。
    fn submit(requests, count, read_id) {
        1. read_id 为待读块号。已有登记时取得其完成状态，跳到第 3 步。
        2. 首个读者先登记到 reads，再将请求加入 pending 并尝试发布。同块写请求入队时移除旧读登记。
        3. 等待读取结束。所有读者都从同一个完成状态取得数据或错误。
    }

    fn complete(); // 修改：写请求完成时再次移除同块的读登记。
}

impl Driver {
    fn finish(); // 修改：读请求完成时，只清除仍指向本次完成状态的登记，再唤醒所有等待者。
}
```

用两个线程读取同一未缓存块，检查只发布了一次读请求。注入错误后，两个线程都应收到错误。

### 第 3 关　批量写入与通知合并

**修改文件** `os/src/disk.rs`

```rust
impl BlockIo for Disk {
    // 修改：同一事务阶段的写请求合成一组。
    fn write_blocks(blocks) {
        1. 空批次直接返回。中断尚未启用或采用 A 模式时逐块写入并等待。
        2. 其余模式将各块写请求交给 submit()，整组结束后返回。
    }
}

impl Driver {
    // 修改：按模式决定设备通知时机。
    fn pump() {
        1. B 模式每发布一项就通知一次设备。
        2. C 模式尽量发布当前描述符能容纳的请求，再统一通知一次。
        3. 描述符不足时，先通知本轮已发布的请求，再等回收后继续发布。
    }

    // 修改：处理批次内第一个失败的请求。
    fn finish(completion, result) {
        4. 记录首个错误，移除 pending 中同组的未发布项，并更新 remaining。
        5. 等待已发布项全部完成并回收后，唤醒等待者，由 submit() 返回错误。
    }
}
```

本批完成后，文件系统调用 `flush()` 刷盘，再进入下一事务阶段。

### 第 4 关　混合读写负载下的 I/O 调度（选做）

**问题**　一个线程连续提交多批写请求，另一个线程只等待读取一个无关盘块。第 3 关合并了设备通知，读请求为什么仍可能等待很久？

**思路**　尝试为读请求保留部分描述符，或让等待过久的请求优先发布。结合同块读合并和 Lab4 的四次刷盘，哪些请求可以提前？若读请求不断到达，怎样避免写请求长期等待？

## 五、实验测试

### 5.1 本地自测

在 **`lab4-judge.zip` 解压目录**运行 `make judge` 完整评测。分关测试命令如下。

```bash
make judge JUDGE_ARGS="--only IO_STAGE1"    # 第 1 关
make judge JUDGE_ARGS="--only IO_STAGE2"    # 第 2 关
make judge JUDGE_ARGS="--only IO_STAGE3"    # 第 3 关
make judge JUDGE_ARGS="--only LAB4_REG"    # 原有功能回归
```

单独检查 `I1A` 时，执行 `make judge JUDGE_ARGS="--only I1A"`。查询提示使用 `make judge JUDGE_ARGS="--hint I1A --hint-level 2"`。

在 **Git 分支根目录**可直接运行原生脚本，检查各关的内核行为。

| 测试阶段 | 运行命令 | 检查内容 |
| --- | --- | --- |
| 开始前 | `python3 UTtests/test_fs.py` | 验证原有文件系统写入与重启读回 |
| 第 1 关 | `UTCORE_IO_MODE=B python3 UTtests/test_io.py --stage 1` | 等待完成中断、描述符不足时按序续发、多线程读写和重启读回 |
| 第 2 关 | `python3 UTtests/test_io.py --stage 2` | 同块并发冷读只提交一次，读失败唤醒所有读者，写成功后读到新值 |
| 第 3 关 | `UTCORE_IO_MODE=C python3 UTtests/test_io.py --stage 3` | 合并设备通知，出错时取消未发项并回收在途项，重启后数据一致 |
| 完成必做关卡后 | `python3 UTtests/test_io.py` | 对比 A、B、C 的请求数和通知次数，并回归并发读写、写后读和故障唤醒 |

第 1、3 关分别在开放 B、C 模式后运行。最后一行会输出 `(notifications, requests)`。相同负载下，各组请求数应相同，C 的通知次数应少于 A 和 B，A、B 应相同。

### 5.2 性能测试

在完整评测包中执行 `make judge JUDGE_ARGS="--only LAB4_PERF --json out/perf.json"`，在 `out/perf.json` 的 `items` 中查看性能记录。

性能测试程序会自动采集以下对比数据：

- 批量提交与通知合并：相同跨块写入负载下的设备通知次数、最大在途请求数与单次通知最大批量。
- 同块读合并与混合负载：多线程并发冷读时的逻辑读与设备读次数对比，以及中断驱动 I/O 期间后台计算线程的运行进展。

### 5.3 平台评分

下表列出必做功能分。性能分单独计算，5 项指标各 20 分，以平台复评结果为准。

| 测试项 | 分数 | 说明 |
| --- | ---: | --- |
| 原有功能回归（`LAB4_REG`） | 15 | 调度、COW、进程通信与文件系统重启回归 |
| 中断阻塞与并发读写（I1A、I1C） | 18 | 等待设备完成、多线程并发与重启校验 |
| 请求排队与描述符续发（I1B） | 10 | 空位不足时等待，空位释放后按序续发 |
| 同块读合并与故障唤醒（I2A、I2B） | 19 | 合并并发冷读，读失败唤醒全部读者 |
| 写后读一致性（I2C） | 9 | 写成功后再次读取取得新值 |
| 批量发布与通知合并（I3A） | 10 | 连续发布后统一通知设备 |
| 批内错误与混合负载（I3B、I3C） | 19 | 取消未发项、回收在途请求与重启校验 |
| **总分** | **100** | |

### 5.4 提交方法

使用 Git 开发时，先按完整评测包内 `UTtests/lab.json` 的文件清单将修改同步到完整评测包。在解压目录执行 `make pack`，系统会重新完整评测并生成 `submit_io.zip`。检查 `local_grade.json` 后，将该 ZIP 上传至 [Lab 5 · 块设备 I/O 评测页面](https://seclog.91666.icu:60000/?lab=io)。实验报告可在提交详情页生成并下载。

## 六、思考

1. 请求发出时按先来先服务的次序排队，设备完成时为什么还要按 `token` 找回请求？
2. Lab4 的块缓存和本实验的 `reads` 都可以少读一次磁盘。一次读取结束后，两者各保留什么？
3. 若把写日志数据和写提交头之间的刷盘也省掉，断电重启后，文件系统可能读到怎样的日志？

## 七、扩展阅读

- [os/src/trap/mod.rs](https://github.com/Snowed-night/AhaCore/blob/487d7def30637cd991cc7d701cd25b669a6897f5/os/src/trap/mod.rs#L112)（设备中断入口） · [third_party/virtio-drivers/src/blk.rs](https://github.com/Snowed-night/AhaCore/blob/487d7def30637cd991cc7d701cd25b669a6897f5/third_party/virtio-drivers/src/blk.rs#L264)（VirtIO 描述符链与设备通知） · [UTtests/lab4_samples.py](https://github.com/Snowed-night/AhaCore/blob/487d7def30637cd991cc7d701cd25b669a6897f5/UTtests/lab4_samples.py#L83)（批量写入与并发读负载）

本指导书基于 [rCore-Tutorial-Guide 第五章练习](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)，并参考了 *周旭、刘真《计算机操作系统（第二版）》*。
