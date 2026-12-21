# 事件等待与进程通信：阻塞等待、管道与共享内存实验

**“等不到的条件不该靠空转去问，等到了再由内核把线程叫醒。”**

## 一、实验简介

本实验在 AhaCore 中实现阻塞等待、阻塞式管道和匿名共享内存。管道用于进程间通信，读写时需要等待的是调用 `read()` 或 `write()` 的线程。基于[rCore Tutorial 第七章](https://learningos.cn/rCore-Tutorial-Guide/chapter7/index.html) · [第八章](https://learningos.cn/rCore-Tutorial-Guide/chapter8/index.html)。

- **目标**：将子进程/线程回收与管道读写从轮询改为阻塞等待，支持短写原子提交，并通过共享页在父子进程间直接交换数据
- **前置**：PCB 与 TCB 拆分、任务状态转换、`WaitQueue` 与 `UPSafeCell`、文件描述符表、Lab2 的匿名映射与写时复制
- **验收**　按关检查阻塞与唤醒、短写原子性和共享页读写。

## 二、事件等待与进程通信

进程是资源的分配单位，线程是处理机的调度单位。本实验中地址空间和文件描述符归进程所有，遇到暂时不能完成的操作时，发起操作的线程将会进入阻塞态。

### 核心规则

**阻塞与唤醒**　条件未满足时，运行线程进入等待队列并让出处理机。事件发生后，内核将等待者移入就绪队列。线程再次获得处理机时，应重新检查条件。

**管道通信**　管道按先进先出传送字节。管道为空且写端仍开着时，读者等待。写端全部关闭后，读者先读完剩余数据，再读到 EOF（文件结束标志，返回 `0`）。本实验的管道容量为 512 字节，不超过 64 字节的短写必须一次放入。读端全关且本次未写入任何字节时，非空写请求返回 `-1`。实现上用 `UPSafeCell` 保证互斥，用等待队列保证同步。

**共享存储区**　各进程可把同一组物理页映射到自己的地址空间，通过读写交换数据。共享映射本身不保证访问顺序，例 2 用管道通知对方何时可以读。

| 映射方式 | 一方写入后，另一方看到什么 |
| --- | --- |
| 写时复制 | 仍看到原值 |
| 共享零页 | 其他虚页仍读到 0 |
| 显式共享内存 | 从同一个共享页读到新值 |

### 例子

**例 1（空管道读取）**：父进程只保留读端，分两次各读 1 字节；子进程只保留写端，延时后写入 `A` 并关闭写端。

**思考**：父进程两次 `read()` 分别返回什么？子进程写入前，父进程会反复获得 CPU 吗？

![阻塞管道的等待队列与环形缓冲区](../assets/01-pipe-block-wake-flow.svg)

*图 1　读者等数据、写者等空位；数据跨环尾时分两段复制。*

- **第 1 次 `read(1)`**：管道空且写端未关，读线程进 `readers` 阻塞，**等待期间不占 CPU**；子进程写入 `A` 后唤醒父进程，读出 `A` 返回 **1**。
- **第 2 次 `read(1)`**：写端关闭触发 `Pipe::drop()` 置 `write_open = false` 并唤醒读者，父进程见写端全关且管道已空，返回 **0**（EOF）。

**例 2（共享页、私有页与双管道）**：父进程用 `shm_map` 映射 `SHARED` 页、用 `mmap` 映射 `PRIVATE` 页（写入 `11`），建 `message`、`reply` 两条管道后 `fork()`。父写 `SHARED = 25` 经 `message` 通知子进程；子改 `SHARED = 33`、`PRIVATE = 99` 后经 `reply` 回复。

![共享页与私有 COW 页的映射对比及双管道同步](../assets/02-shm-cow-dual-pipe.svg)

*图 2　`SHARED` 页在 `fork()` 后共用可写，`PRIVATE` 页写入触发 COW 分离，双管道负责同步。*

父进程收到 `reply` 后，从 `SHARED` 读到子进程写入的 **33**；`PRIVATE` 仍是 **11**，子进程写入 `99` 时已分离到新物理页。

## 三、实验要求

在 [AhaCore 仓库（lab3 分支）](https://github.com/Snowed-night/AhaCore/tree/35f6e52702e35975de1a8c1f607898ca31874b76) 完成实验，本文所有源码与测试路径均从仓库根目录出发。题目已拆分进程与线程，并提供线程级 MLFQ、定时睡眠、`os/src/task/wait.rs`（[等待队列](https://github.com/Snowed-night/AhaCore/blob/35f6e52702e35975de1a8c1f607898ca31874b76/os/src/task/wait.rs)）和轮询管道。先看以下函数：

- `os/src/fs/pipe.rs`：[Pipe::read()](https://github.com/Snowed-night/AhaCore/blob/35f6e52702e35975de1a8c1f607898ca31874b76/os/src/fs/pipe.rs#L61)、[Pipe::write()](https://github.com/Snowed-night/AhaCore/blob/35f6e52702e35975de1a8c1f607898ca31874b76/os/src/fs/pipe.rs#L101)
- `os/src/syscall/process.rs`：[sys_waitpid()](https://github.com/Snowed-night/AhaCore/blob/35f6e52702e35975de1a8c1f607898ca31874b76/os/src/syscall/process.rs#L60)
- `os/src/syscall/thread.rs`：[sys_waittid()](https://github.com/Snowed-night/AhaCore/blob/35f6e52702e35975de1a8c1f607898ca31874b76/os/src/syscall/thread.rs#L14)

| 常量 / 接口 | 取值或约定 | 说明 |
| --- | --- | --- |
| `CAPACITY` | 512 字节 | 管道环形缓冲区容量 |
| `ATOMIC_WRITE` | 64 字节 | 长度不超过 64 字节的写入须一次性提交 |
| `SYSCALL_SHM_MAP` | 480 | 匿名共享内存系统调用，参数 `(start, len)`，固定读写权限（`prot = 3`） |
| `wait_children` 键 | `pid as usize` | `pid == -1` 转为 `usize::MAX`，`wake_matching()` 匹配任意退出的子进程 |

下载 [lab3-judge.zip](../../tools/local-judge/starters/lab3-judge.zip)，按[本地评测指南](../testing/local-judge-commands.md)准备依赖。在解压目录完成实验，测试与提交命令见第五节。

如使用 Git 开发，按[构建说明](../../README.md#实验环境)准备环境，在 Linux 或 WSL2 中获取 `lab3` 分支。

```bash
git clone --branch lab3 https://github.com/Snowed-night/AhaCore.git
cd AhaCore
git submodule update --init --recursive
```

---

## 四、实验内容

### 第 1 关　事件驱动等待

#### 1.1 子进程与线程退出等待

**修改文件** `syscall/process.rs`

```rust
// 移除：子进程仍在运行时直接返回 -2。
// 修改：按退出事件等待子进程。
fn sys_waitpid(pid) {
    1. 查找目标子进程。pid 为 -1 时匹配任意子进程。
    2. 无匹配项或本进程正在退出时，返回 -1。
    3. 已有退出结果时，先写回退出码，再移除子进程并返回 PID。
    4. 否则登记到子进程退出等待队列 wait_children，释放 PCB 借用和句柄后阻塞，醒来后重查。
}
```

**修改文件** `syscall/thread.rs`

```rust
// 移除：线程仍在运行时直接返回 -2。
// 修改：按退出事件等待线程。
fn sys_waittid(tid) {
    1. 目标为主线程（TID 为 0）、当前线程或无效线程，或本进程正在退出时，返回 -1。
    2. 目标已退出待回收（Zombie）时，移除线程并返回退出码。
    3. 否则登记到线程退出等待队列 wait_threads，释放 PCB 借用和句柄后阻塞，醒来后重查。
}
```

#### 1.2 阻塞式管道

**修改文件** `fs/pipe.rs`

```rust
struct PipeState {
    readers, // 新增：读等待队列。
    writers, // 新增：写等待队列。
}

fn make_pipe(); // 修改：初始化两个等待队列。

impl File for Pipe {
    // 移除：空管道分支中的主动让出。
    // 修改：按缓冲区状态阻塞读取。
    fn read() {
        1. 缓冲区为空且写端仍在时，登记读者、释放借用并阻塞。醒来后重查。
        2. 写端关闭且缓冲区读尽时，返回已读长度。
        3. 读出数据后唤醒写者。缓冲区仍有数据时继续唤醒读者。
    }

    // 移除：满管道分支中的主动让出。
    // 修改：按缓冲区状态阻塞写入。
    fn write() {
        4. 读端关闭时返回已写长度，未写入时返回 -1。
        5. 缓冲区满时登记写者、释放借用并阻塞。醒来后重查。
        6. 写入数据后唤醒读者。
    }
}

impl Drop for Pipe {
    fn drop(); // 修改：最后一个端点释放时标记关闭，唤醒对端所有等待者。
}
```

检查等待者在目标退出、管道状态变化或对端关闭后恢复。登记和条件检查使用同一次状态借用，切换前释放借用。

### 第 2 关　原子短写与批量复制

#### 2.1 原子短写

**修改文件** `fs/pipe.rs`

```rust
const ATOMIC_WRITE = 64; // 新增：原子短写上限，单位为字节。管道容量为 512 字节。

// 修改：短记录一次提交。
fn write() {
    1. 确定最小可写空间 needed。请求长度不超过 64 字节时取整段长度，否则取 1 字节。
    2. 空闲空间少于 needed 时登记并阻塞，醒来后重查。
    3. 本轮写入长度取剩余待写长度和空闲空间的较小值。先将本段用户数据读入内核缓冲区，再提交到管道。
    4. 写完后若有空位，调用 wake_fitting() 继续唤醒写者。
}

fn read(); // 修改：释放空间后调用 wake_fitting()。
```

**修改文件** `task/wait.rs`

```rust
impl WaitQueue {
    fn wake_fitting(available); // 新增：按空闲字节数 available 唤醒首个满足条件的写者。
}
```

#### 2.2 批量复制

**修改文件** `fs/pipe.rs`

```rust
// 移除：read() 和 write() 中逐字节复制环形缓冲区的循环。
impl File for Pipe {
    fn read();  // 修改：从读位置 head 开始，用 copy_from_slice() 分两段复制，先到环尾，再从环头补齐。
    // 修改：用已有数据长度 len 和管道容量 CAPACITY 求写位置 (head + len) % CAPACITY。
    fn write(); // 从写位置开始分两段复制。
}

// 按用户页边界访问缓冲区。复制成功后更新 head 或 len。

```

用两个写者发送长度不超过 64 字节的记录，检查记录内部无交错。再用长度超过缓冲区容量的数据检查回绕与分段读取。

### 第 3 关　匿名共享内存

#### 3.1 建立映射

**修改文件** `mm/memory_set.rs`

```rust
// 新增：拒绝空映射，传入读写权限及共享页标志 SHARED。
fn shm_map();

// 修改：按映射类型标志 kind 区分私有页和共享页。
fn map_anonymous(start, len, prot, kind) {
    1. 检查地址范围、权限和映射冲突。
    2. 私有映射只登记区间，首次访问时按需建页。
    3. 共享映射逐页分配页帧，设置 SHARED，保留写权限，不加入 Clock 队列。
    4. 任一页失败时撤销本次已建立的映射。全部成功后登记共享区间。
}
```

**修改文件** `syscall/process.rs`

```rust
// 修改：调用 MemorySet::shm_map()，成功返回 0，失败返回 -1。
fn sys_shm_map(start, len);
```

#### 3.2 父子进程共享数据

用 `UTtests/user/ch5b_ipc_probe.rs` 验证父子进程读写。

1. `fork()` 前创建一个共享页、一个私有页和两条通知管道。
2. 父进程写共享页，再通过第一条管道通知子进程。
3. 子进程读取共享页，写入回复后通过第二条管道通知父进程。
4. 子进程同时修改私有页。父进程看到共享页的回复，私有页仍保持原值。
5. 子进程退出后，父进程继续读取共享页，最后调用 `munmap()`。

### 第 4 关　基于共享内存的消息队列（选做）

**问题**　例 2 中，父子进程轮流改写共享页。若多个子进程同时向父进程发送变长消息，怎样避免相互覆盖，并区分消息边界和发送者？

**思路**　结合第 2 关的环形缓冲区和第 3 关的共享页，考虑让写者共用一条队列，或各自维护一条队列。若一个写者预留空间后被抢占，其他写者能否继续提交？读者如何避开尚未写完的消息？

## 五、实验测试

### 5.1 本地自测

在 **`lab3-judge.zip` 解压目录**运行 `make judge` 完整评测。分关测试命令如下。

```bash
make judge JUDGE_ARGS="--only IPC_STAGE1"    # 第 1 关
make judge JUDGE_ARGS="--only IPC_STAGE2"    # 第 2 关
make judge JUDGE_ARGS="--only IPC_STAGE3"    # 第 3 关
make judge JUDGE_ARGS="--only LAB3_REG"    # 原有功能回归
```

单独检查 `W1A` 时，执行 `make judge JUDGE_ARGS="--only W1A"`。查询提示使用 `make judge JUDGE_ARGS="--hint W1A --hint-level 2"`。

在 **Git 分支根目录**可直接运行原生脚本，检查各关的内核行为。

| 测试阶段 | 运行命令 | 检查内容 |
| --- | --- | --- |
| 第 1 关 | `python3 UTtests/test_ipc.py --stage 1` | `waitpid()`、`waittid()` 阻塞回收，管道空读、满写和对端关闭唤醒 |
| 第 2 关 | `python3 UTtests/test_ipc.py --stage 2` | 短写不交错、按空位唤醒写者、跨环尾复制及失败后的唤醒 |
| 第 3 关 | `python3 UTtests/test_ipc.py --stage 3` | 共享映射检查与回滚、私有页隔离、继承与回收 |
| 完成必做关卡后 | `python3 UTtests/test_ipc.py` | 共享页与双管道示例，以及原有管道、线程和条件变量测例 |

`--stage N` 只运行指定关卡，结果默认写入 `reports/stageN.json`。

### 5.2 性能测试

在完整评测包中执行 `make judge JUDGE_ARGS="--only LAB3_PERF --json out/perf.json"`，在 `out/perf.json` 的 `items` 中查看性能记录。性能项不占功能分，单独运行时功能分可显示为 `0 / 0`。

性能测试程序会自动采集以下对比数据：

- 阻塞等待：读线程等待空管道期间的调度次数，以及后台计算线程的完成时间。
- 唤醒与传输：管道往返与线程退出的唤醒时延、不同块大小下的管道吞吐量，以及管道与共享内存传输 64 KiB、256 KiB 数据时的带宽对比。

### 5.3 平台评分

下表列出必做功能分。性能分单独计算，5 项指标各 20 分，以平台复评结果为准。

| 测试项 | 分数 | 说明 |
| --- | ---: | --- |
| 原有功能回归（`LAB3_REG`） | 15 | 私有页 COW、线程级 MLFQ、并发与管道 |
| 进程与线程阻塞等待（W1A、W1B） | 14 | 等待目标退出并回收 |
| 管道阻塞与关闭唤醒（W1C、W1D） | 15 | 空读、满写、对端关闭与退出 |
| 原子短写（P2A） | 10 | 并发写入的短消息不交错 |
| 按需唤醒与批量复制（P2B、P2C） | 18 | 空间匹配、跨环复制及出错后传递唤醒 |
| 共享映射与隔离（S3A、S3B） | 16 | 参数、回滚、共享可见性和私有页隔离 |
| 共享内存继承与传输（S3C、S3D） | 12 | 多代继承、回收与多页传输 |
| **总分** | **100** | |

### 5.4 提交方法

使用 Git 开发时，先按完整评测包内 `UTtests/lab.json` 的文件清单将修改同步到完整评测包。在解压目录执行 `make pack`，系统会重新完整评测并生成 `submit_ipc.zip`。检查 `local_grade.json` 后，将该 ZIP 上传至 [Lab 3 · 进程通信 评测页面](https://seclog.91666.icu:60000/?lab=ipc)。实验报告可在提交详情页生成并下载。

## 六、思考

1. 读线程被唤醒后，管道里一定还有数据吗？为什么 `waitpid()` 和 `waittid()` 在恢复运行后也要重新检查条件？
2. 假设写者 A 等待提交 64 字节短写，写者 B 等待写入 1 字节，此时读端腾出 16 字节空位。若只用 `wake_one()` 而不使用 `wake_fitting(16)`，队列中会发生什么？
3. **从 Lab3 到 Lab4。** 管道和共享内存中的数据都停留在内存里，系统重启后便全部消失。若要把数据可靠写入磁盘，需要怎样组织多级目录、缓存高频盘块，并在断电时维持磁盘状态一致？Lab4 将在持久化文件系统中处理这些问题。

## 七、扩展阅读

- [rCore-Tutorial-Guide 第七章：进程间通信与 I/O 重定向](https://learningos.cn/rCore-Tutorial-Guide/chapter7/index.html)
- [rCore-Tutorial-Guide 第八章：并发](https://learningos.cn/rCore-Tutorial-Guide/chapter8/index.html)

本指导书基于 [rCore-Tutorial-Guide 第五章练习](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)，并参考了 *周旭、刘真《计算机操作系统（第二版）》*。
