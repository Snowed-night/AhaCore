# Lab 5　块设备 I/O

[实验总览](../../README.md) · [题目代码](https://github.com/Snowed-night/AhaCore/tree/lab5) · [参考实现](https://github.com/Snowed-night/AhaCore/tree/lab5_answer) · [测试记录](testing.md)

**同一事务阶段要写入 6 块，设备队列有 16 个空闲描述符，首批能发布几项？** 每项普通写请求的请求头、数据和响应各占一个描述符，首批最多发布 5 项。若等待第 6 项也发布完再通知设备，提交线程可能一直等不到空闲描述符。

本实验保留文件系统的刷盘顺序，改变每个阶段内的请求排队和通知方式。还要处理同一块上的读写次序。图中旧读者可以领取原请求的结果，写入成功后到达的新读者必须读到新值。

![同块读取与写入的顺序约束](assets/01-read-after-write.svg)

## 一、实验准备

| 题目分支   | 参考分支          | 实验内容             |
| ------ | ------------- | ---------------- |
| `lab5` | `lab5_answer` | 请求排队、同块读取合并、批量写入 |

文件路径相对于仓库根目录。切换到题目分支后，先验证磁盘写入与重启读取。

```bash
git switch lab5
git submodule update --init
python3 UTtests/test_fs.py
```

### 已完成的适配

- 已接入平台级中断控制器（PLIC）和 VirtIO 完成中断。设备可直接访问的请求存储由 `BlockRequest` 管理，驱动按描述符链首编号 `token` 回收请求。
- 驱动已提供提交描述符链的 `publish()`、通知设备的 `notify()` 和取出完成项的 `pop_used()`。文件系统已按事务阶段调用批量写入 `write_blocks()`，题目分支逐块等待完成。

## 二、实验内容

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

// 移除：实现批量提交后，移除文件开头禁止 UTCORE_IO_MODE 取 B 或 C 的编译检查。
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
        1. 记录首个错误，移除 pending 中同组的未发布项，并更新 remaining。
        2. 等待已发布项全部完成并回收后，唤醒等待者，由 submit() 返回错误。
    }
}
```

本批完成后，文件系统调用 `flush()` 刷盘，再进入下一事务阶段。

## 三、实验验收

```bash
python3 UTtests/test_io.py
```

| 模式 | 提交和通知方式 |
| --- | --- |
| A | 逐块提交，逐块等待。 |
| B | 多项在途，逐项通知。 |
| C | 多项在途，每批通知一次。 |

检查三组完成相同数量的设备请求，C 的设备通知次数少于 A 和 B。脚本还检查描述符等待，以及同块读取合并成功和失败的路径。
