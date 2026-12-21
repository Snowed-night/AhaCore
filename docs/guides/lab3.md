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

首次获取学生代码时，在 Linux 或 WSL 中执行以下命令。后续测试均在仓库根目录运行。[构建说明](https://github.com/Snowed-night/AhaCore#readme)

```bash
git clone --branch lab3 https://github.com/Snowed-night/AhaCore.git
cd AhaCore
git submodule update --init
```

---

## 四、实验内容

### 第 1 关　事件驱动等待

**功能**　把子进程回收、线程回收和管道读写从轮询改为阻塞等待。目标退出、缓冲区可读写或对端关闭时再唤醒。

#### 1.1 阻塞式子进程与线程回收

**修改文件**　`os/src/syscall/process.rs`、`os/src/syscall/thread.rs`

退出唤醒已接好。补全 `sys_waitpid()` 和 `sys_waittid()` 的等待循环，移除返回 `-2` 的轮询分支。

```rust
pub fn sys_waitpid(pid: isize, exit_code_ptr: *mut i32) -> isize {
    // 1. 查匹配子进程（-1 匹配任意）；退出中或无匹配返回 -1。
    // 2. 已退出先写回退出码，成功再移出 children 返回 PID。
    // 3. 运行中则登记 wait_children，放借用与句柄后阻塞重查。
}

pub(crate) fn sys_waittid(tid: usize) -> isize {
    // 1. 拒绝主线程、自身、无效线程及退出中进程（返回 -1）。
    // 2. 已退出则取退出码并移除线程记录后返回。
    // 3. 运行中按 tid 登记 wait_threads，放借用与句柄后阻塞重查。
}
```

#### 1.2 阻塞式管道与关闭唤醒

**修改文件**　`os/src/fs/pipe.rs`

`PipeState` 增 `readers`、`writers`（在 `make_pipe()` 初始化）。`WaitQueue` 数字键在写等待中表示所需空位，在退出等待中表示 PID/TID。

```rust
struct PipeState {
    data: [u8; CAPACITY],
    head: usize,      // 下一处读取位置
    len: usize,       // 缓冲区中已有的字节数
    read_open: bool,
    write_open: bool,
    readers: WaitQueue,
    writers: WaitQueue,
}
```

```rust
impl File for Pipe {
    fn read(&self, addr: usize, len: usize) -> isize {
        // 1. 循环读到满或 EOF（空且写端已关）。
        // 2. 否则登记读者、放借用后阻塞重查。
        // 3. 先写回用户态再取走数据；失败先唤醒另一读者，返回已读数（0 则 -1）。
        // 4. 读后唤醒写者；仍有数据再唤醒一名读者。
    }
}
```

`write()` 满管道同样阻塞，未写入就失去读端返回 `-1`。

```rust
impl Drop for Pipe {
    fn drop(&mut self) {
        // 1. 最后一个引用释放时标记这侧端点已关闭。
        // 2. 关读端唤醒全部写者，关写端唤醒全部读者。
    }
}
```

完成后移除 `os/src/main.rs` 中 `PIPE_MODE=block` 的 `compile_error!`，先跑 `test_ipc.py --stage 1`。

**提示**　先登记再放借用后切换，醒来重查条件。

### 第 2 关　原子短写与批量复制

**功能**　不超过 64 字节的写请求一次写完。按空位唤醒能写入的线程，用切片成批复制管道数据。

#### 2.1 按需唤醒写者

**修改文件**　`os/src/task/wait.rs`

在 `WaitQueue` 中增加 `wake_fitting()`，保留仍需等待的写者的相对顺序。

```rust
impl WaitQueue {
    pub(crate) fn wake_fitting(&mut self, available: usize) {
        // 1. 从队首扫描，清理失效或不再阻塞的表项。
        // 2. 空位不够保留原位；移出并唤醒首个能写入的线程后停止。
    }
}
```

#### 2.2 原子短写与环形切片复制

**修改文件**　`os/src/fs/pipe.rs`

增设 `ATOMIC_WRITE = 64`；跨环尾分两段复制，释放空位后调 `wake_fitting()`。

```rust
impl File for Pipe {
    fn write(&self, addr: usize, len: usize) -> isize {
        // 1. 短写等整条放得下，长写有 1 字节空位即可。
        // 2. 不足时登记所需空间，放借用后阻塞，醒来重查空位与读端。
        // 3. 先读用户数据，成功从尾部写入（遇环尾从 0 续写）。
        // 4. 更新长度并唤醒读者；写完按剩余空位唤醒写者。
    }
}
```

读写沿用 Lab2 的 `read_user_bytes()` / `copy_to_user()`。完成后移除 `os/src/main.rs` 中 `PIPE_COPY=slice` 的 `compile_error!`，保留旧实现对照（`grade_lab3.py --oj` 会清空两变量，默认须走新实现）。

**提示**　复制失败时数据或空位仍在管道内，返回前先调 `readers.wake_one()` 或 `writers.wake_fitting()` 传递唤醒。

### 第 3 关　匿名共享内存

**功能**　补全 `shm_map()`，使父子进程能通过同一组页帧交换数据。

#### 3.1 建立带 SHARED 标志的匿名映射

**修改文件**　`os/src/mm/memory_set.rs`

在 [map_anonymous()](https://github.com/Snowed-night/AhaCore/blob/35f6e52702e35975de1a8c1f607898ca31874b76/os/src/mm/memory_set.rs#L80) 上新增 `shm_map()`：拒绝零长度，设读写和 `SHARED`（`fork()` 前须已建页），不用全局零页也不入 Clock 队列。

```rust
fn map_anonymous(&mut self, start: usize, len: usize, prot: usize, kind: PTEFlags) -> bool {
    // 1. 校验地址、权限和重叠（未建页区间也算占用）。
    // 2. 私有只登记区间；共享逐页建可写映射并保留页帧引用。
    // 3. 共享页全建好再登记区间，中途失败撤销已建映射。
}
```

#### 3.2 补全共享内存系统调用

**修改文件**　`os/src/syscall/process.rs`

[480 号系统调用](https://github.com/Snowed-night/AhaCore/blob/35f6e52702e35975de1a8c1f607898ca31874b76/os/src/syscall/mod.rs#L98) 已接到 [sys_shm_map()](https://github.com/Snowed-night/AhaCore/blob/35f6e52702e35975de1a8c1f607898ca31874b76/os/src/syscall/process.rs#L74)。保留分发与统计，调用 `MemorySet::shm_map()`，成功返回 0、失败返回 `-1`。

**提示**　仅单线程父进程可 `fork()`；[fork_flags()](https://github.com/Snowed-night/AhaCore/blob/35f6e52702e35975de1a8c1f607898ca31874b76/os/src/mm/memory_set.rs#L546) 已为 `SHARED` 页保留写权限。沿用 `munmap()`，一方解除不影响另一方，末引用释放才回收。

### 第 4 关　Linux 线程等待与进程通信（选做）

**功能**　支持 `futex` 等待和唤醒、非阻塞管道、命名管道及 System V 共享内存。

**自测**　编写小程序分别检查 `futex` 的立即返回、唤醒和超时。观察空管道写入前后的就绪状态，再让两个进程连接同一共享段并交换数据。

## 五、实验测试

### 5.1 本地自测

以下命令在仓库根目录运行。

| 测试阶段 | 运行命令 | 检查内容 |
| --- | --- | --- |
| 第 1 关 | `python3 UTtests/test_ipc.py --stage 1` | `waitpid()`、`waittid()` 阻塞回收，管道空读、满写和对端关闭唤醒 |
| 第 2 关 | `python3 UTtests/test_ipc.py --stage 2` | 短写不交错、按空位唤醒写者、跨环尾复制及失败后的唤醒 |
| 第 3 关 | `python3 UTtests/test_ipc.py --stage 3` | 共享映射检查与回滚、私有页隔离、继承与回收 |
| 完成必做关卡后 | `python3 UTtests/test_ipc.py` | 共享页与双管道示例，以及原有管道、线程和条件变量测例 |

`--stage N` 只运行指定关卡，结果默认写入 `reports/stageN.json`。

### 5.2 性能测试

性能测试程序会自动采集以下对比数据：

- 阻塞等待：读线程等待空管道期间的调度次数，以及后台计算线程的完成时间。
- 唤醒与传输：管道往返与线程退出的唤醒时延、不同块大小下的管道吞吐量，以及管道与共享内存传输 64 KiB、256 KiB 数据时的带宽对比。

### 5.3 平台评分

```bash
python3 UTtests/grade_lab3.py
```

以下为平台分值；本地脚本仅作自测，输出分值以脚本为准。

| 测试项 | 分数 | 说明 |
| --- | ---: | --- |
| 原有功能回归（`LAB2_REG`） | 15 | 私有页 COW、线程级 MLFQ、并发与管道 |
| 进程与线程阻塞等待（W1A、W1B） | 14 | 等待目标退出并回收 |
| 管道阻塞与关闭唤醒（W1C、W1D） | 15 | 空读、满写、对端关闭与退出 |
| 原子短写（P2A） | 10 | 并发写入的短消息不交错 |
| 按需唤醒与批量复制（P2B、P2C） | 18 | 空间匹配、跨环复制及出错后传递唤醒 |
| 共享映射与隔离（S3A、S3B） | 16 | 参数、回滚、共享可见性和私有页隔离 |
| 共享内存继承与传输（S3C、S3D） | 12 | 多代继承、回收与多页传输 |
| **总分** | **100** | |

### 5.4 提交方法

通过测评平台自动评测。使用学号注册并登录后，选择 **Lab 3 · 进程通信**，按照注意事项使用平台给出的 ZIP 提交或用 Git 开发并打包提交。实验报告无需手动上传，评测完成后可在平台提交详情页一键生成并排版下载 Word 版报告。

## 六、思考

1. 读线程被唤醒后，管道里一定还有数据吗？为什么 `waitpid()` 和 `waittid()` 在恢复运行后也要重新检查条件？
2. 假设写者 A 等待提交 64 字节短写，写者 B 等待写入 1 字节，此时读端腾出 16 字节空位。若只用 `wake_one()` 而不使用 `wake_fitting(16)`，队列中会发生什么？
3. **从 Lab3 到 Lab4。** 管道和共享内存中的数据都停留在内存里，系统重启后便全部消失。若要把数据可靠写入磁盘，需要怎样组织多级目录、缓存高频盘块，并在断电时维持磁盘状态一致？Lab4 将在持久化文件系统中处理这些问题。

## 七、扩展阅读

- [rCore-Tutorial-Guide 第七章：进程间通信与 I/O 重定向](https://learningos.cn/rCore-Tutorial-Guide/chapter7/index.html)
- [rCore-Tutorial-Guide 第八章：并发](https://learningos.cn/rCore-Tutorial-Guide/chapter8/index.html)

本指导书基于 [rCore-Tutorial-Guide 第五章练习](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)，并参考了 *周旭、刘真《计算机操作系统（第二版）》*。

选做参考代码见 [oscomp-rv64-lab5 分支的 os/src 目录](https://github.com/Snowed-night/AhaCore/tree/oscomp-rv64-lab5/os/src)。
