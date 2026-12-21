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

首次获取代码时，在 Linux 或 WSL 中执行以下命令。最后一行检查原有文件系统能否写入文件并在重启后读回。后续命令也在仓库根目录运行。[构建说明](https://github.com/Snowed-night/AhaCore#readme)

```bash
git clone --branch lab5 https://github.com/Snowed-night/AhaCore.git
cd AhaCore
git submodule update --init
python3 UTtests/test_fs.py
```

---

## 四、实验内容

### 第 1 关　请求排队与完成处理

**功能**　让一批写请求按序入队，有空闲描述符时连续发布，空位不足时等完成中断后续发。

#### 1.1 记录一组请求的完成情况

**修改文件**　`os/src/disk.rs`

同组请求共用 `Completion`。`pending` 保存待发布请求，取代旧的描述符等待队列。

```rust
struct Completion {
    read_id: Option<u32>, // 第 2 关加入，记录合并读取的块号
    remaining: usize,
    error: Option<IoError>,
    data: Block,
    waiter: WaitQueue,
}

type Request = (Box<BlockRequest>, Arc<UPSafeCell<Completion>>);

// Driver 中的队列字段
// pending: VecDeque<Request>
// in_flight: BTreeMap<u16, Request>
```

第 1 关解除 B 模式编译限制并设为默认（或传 `UTCORE_IO_MODE=B`）；第 3 关再开放 C。`Disk::probe()` 初始化队列，启动阶段走轮询，开中断后单块请求也走 `submit()`。

#### 1.2 提交请求并等待完成

```rust
impl Disk {
    fn submit(
        &self,
        requests: impl Iterator<Item = Box<BlockRequest>>,
        count: usize,
        read_id: Option<u32>,
    ) -> Result<Block, IoError> {
        // 1. 建共享 Completion，整组入 pending 并调 pump()。
        // 2. remaining 为 0 直接返回数据或首个错误；否则同借用内登记等待者，放借用后阻塞重查。
    }
}

fn write_blocks(&self, blocks: &[(u32, Block)]) -> Result<(), IoError> {
    // 1. 空批次直接返回；启动阶段和 A 模式逐块写并等待。
    // 2. 其余模式整批生成写请求交给 submit()，等整组结束返回结果。
}
```

#### 1.3 发布请求与处理中断

```rust
impl Driver {
    fn pump(&mut self) {
        // 1. 队首所需描述符不够就保留，等中断回收。
        // 2. 够用则发布并按 token 登记在途（本关逐项通知）；失败交 finish()，继续看队首。
    }
}

impl Disk {
    fn complete(&self) {
        // 1. 确认中断，循环取已完成 token，从 in_flight 取出交 finish()；最后再调 pump()。
    }
}
```

`finish()` 记数据或首错并减 `remaining`，归零后唤醒等待者。

**提示**　空队列最多同发 5 个单块写请求；若始终仅 1 项在途，检查 `write_blocks()` 是否仍在逐块等。已发 `BlockRequest` 回收 `token` 前须固定原址。

### 第 2 关　同一盘块的并发读取合并

**功能**　合并同块并发读，保证读失败时所有读者都能醒来，写成功后的读取能拿到新值。

#### 2.1 按块号查找读请求

**修改文件**　`os/src/disk.rs`

`reads` 按块号登记进行中的读请求（值为 `Completion` 引用）；`UTCORE_IO_COALESCE=0` 保留关闭对照。

```rust
fn read_block(&self, id: u32, dst: &mut Block) -> Result<(), IoError> {
    // 1. 启动阶段走轮询路径。
    // 2. 开中断后构造单块读请求，传 Some(id) 给 submit()。
    // 3. 成功写入 dst，失败原样返回错误。
}

// submit() 增量（接第 1 关）
// 1. 开启合并且 reads 已有该块登记时，复用 Completion 并直接等待。
// 2. 否则新建 Completion、登记进 reads，再按第 1 关入队并调 pump()。
```

写请求入队时撤销该块旧读登记。

**测试提示**　`UTCORE_IO_TEST=1` 或 `fail` 时，首读者登记后发布前放借用并让出一次 CPU；`fail` 在 `complete()` 中将读结果改为设备错误。

#### 2.2 写入完成与读登记的撤销

写请求完成时，`complete()` 再撤销一次同块读登记。

```rust
fn finish(&mut self, completion: &Arc<UPSafeCell<Completion>>, result: Result<Block, IoError>) {
    // 1. 记结果并减 remaining，未结束先返回。
    // 2. 仅当读登记仍指向本 Completion 时删除（防误删新读者）。
    // 3. 结束时无论成败唤醒所有等待者。
}
```

**提示**　勿用 `result.take()` 取走共用结果，否则后醒读者拿不到。

### 第 3 关　批量写入与通知合并

**功能**　同一轮发布的请求只通知一次。批内出错时，取消尚未发布的同组请求，等已发布项回收后报错。

#### 3.1 合并设备通知

**修改文件**　`os/src/disk.rs`

默认切到 C 模式；保留 A、B 供 `UTCORE_IO_MODE` 对照。

| 模式 | 提交方式 | 通知设备的时机 |
| --- | --- | --- |
| A | 逐块写入，写完一块再发下一块 | 每发布一项通知一次 |
| B | 整批入队，允许多项在途 | 每发布一项通知一次 |
| C | 整批入队，允许多项在途 | 本轮发布结束后统一通知一次 |

`pump()` 统计本轮成功发布数；C 模式只要发出过请求，本轮结束时统一通知一次（部分发布也须通知，否则设备收不到信号）。

#### 3.2 处理批内错误

```rust
// 批内首错增量：从 pending 移除同组未发项并从 remaining 扣除；
// 已发项仍等中断回收，remaining 归零时清理登记并唤醒。
```

**提示**　只合并同一阶段内的通知，保留 Lab4 [日志提交](https://github.com/Snowed-night/AhaCore/blob/487d7def30637cd991cc7d701cd25b669a6897f5/easy-fs/src/journal.rs#L39)的四次 `flush()` 次序。

### 第 4 关　多盘接入与测例运行（选做）

**功能**　分别接入交换盘、文件系统工作盘和测试镜像，文件系统只探测工作盘。

**自测**　在独立工作盘上验证写入和读回。按[测例运行说明](https://github.com/Snowed-night/AhaCore/tree/oscomp-rv64-lab5/oscomp#运行与评分)准备镜像和依赖，再比较同一组 RV64 测例在补齐依赖前后的串口输出。

## 五、实验测试

### 5.1 本地自测

以下命令在仓库根目录运行。

| 测试阶段 | 运行命令 | 检查内容 |
| --- | --- | --- |
| 开始前 | `python3 UTtests/test_fs.py` | 验证原有文件系统写入与重启读回 |
| 第 1 关 | `UTCORE_IO_MODE=B python3 UTtests/test_io.py --stage 1` | 等待完成中断、描述符不足时按序续发、多线程读写和重启读回 |
| 第 2 关 | `python3 UTtests/test_io.py --stage 2` | 同块并发冷读只提交一次，读失败唤醒所有读者，写成功后读到新值 |
| 第 3 关 | `UTCORE_IO_MODE=C python3 UTtests/test_io.py --stage 3` | 合并设备通知，出错时取消未发项并回收在途项，重启后数据一致 |
| 完成必做关卡后 | `python3 UTtests/test_io.py` | 对比 A、B、C 的请求数和通知次数，并回归并发读写、写后读和故障唤醒 |

第 1、3 关分别在开放 B、C 模式后运行。最后一行会输出 `(notifications, requests)`。相同负载下，各组请求数应相同，C 的通知次数应少于 A 和 B，A、B 应相同。

### 5.2 性能测试

性能测试程序会自动采集以下对比数据：

- 批量提交与通知合并：相同跨块写入负载下的设备通知次数、最大在途请求数与单次通知最大批量。
- 同块读合并与混合负载：多线程并发冷读时的逻辑读与设备读次数对比，以及中断驱动 I/O 期间后台计算线程的运行进展。

### 5.3 平台评分

```bash
python3 UTtests/grade_lab5.py
```

以下为平台分值；本地脚本仅作自测，输出分值以脚本为准。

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

通过测评平台自动评测。使用学号注册并登录后，选择 **Lab 5 · 块设备 I/O**，按照注意事项使用平台给出的 ZIP 提交或用 Git 开发并打包提交。实验报告无需手动上传，评测完成后可在平台提交详情页一键生成并排版下载 Word 版报告。

## 六、思考

1. 请求发出时按先来先服务的次序排队，设备完成时为什么还要按 `token` 找回请求？
2. Lab4 的块缓存和本实验的 `reads` 都可以少读一次磁盘。一次读取结束后，两者各保留什么？
3. 若把写日志数据和写提交头之间的刷盘也省掉，断电重启后，文件系统可能读到怎样的日志？

## 七、扩展阅读

- [os/src/trap/mod.rs](https://github.com/Snowed-night/AhaCore/blob/487d7def30637cd991cc7d701cd25b669a6897f5/os/src/trap/mod.rs#L112)（设备中断入口） · [third_party/virtio-drivers/src/blk.rs](https://github.com/Snowed-night/AhaCore/blob/487d7def30637cd991cc7d701cd25b669a6897f5/third_party/virtio-drivers/src/blk.rs#L264)（VirtIO 描述符链与设备通知） · [UTtests/lab4_samples.py](https://github.com/Snowed-night/AhaCore/blob/487d7def30637cd991cc7d701cd25b669a6897f5/UTtests/lab4_samples.py#L83)（批量写入与并发读负载）

本指导书基于 [rCore-Tutorial-Guide 第五章练习](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)，并参考了 *周旭、刘真《计算机操作系统（第二版）》*。

选做参考代码见 [oscomp-rv64-lab5 分支的块设备驱动](https://github.com/Snowed-night/AhaCore/blob/oscomp-rv64-lab5/os/src/disk.rs) 和 [测例运行目录](https://github.com/Snowed-night/AhaCore/tree/oscomp-rv64-lab5/oscomp)。
