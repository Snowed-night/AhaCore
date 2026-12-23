# AhaCore 设计文档

[下载 PDF](AhaCore-设计文档.pdf) · [文档目录](../README.md) · [完整内核源码](https://github.com/Snowed-night/AhaCore/tree/02509c1)

杭州电子科技大学　·　2026 年 12 月

## 目录

- [第 1 章 概述](#第-1-章-概述)
- [第 2 章 进程管理与调度](#第-2-章-进程管理与调度)
- [第 3 章 内存管理](#第-3-章-内存管理)
- [第 4 章 线程同步与进程通信](#第-4-章-线程同步与进程通信)
- [第 5 章 文件系统](#第-5-章-文件系统)
- [第 6 章 块设备与中断驱动](#第-6-章-块设备与中断驱动)
- [第 7 章 实验教学与评测平台](#第-7-章-实验教学与评测平台)
- [第 8 章 系统测试与总结](#第-8-章-系统测试与总结)

## 第 1 章 概述

### 1.1 操作系统内核整体设计

AhaCore 是在 rCore-Tutorial 第五章基础上开发的教学型操作系统内核。系统使用 Rust 语言实现，运行于 QEMU virt 模拟的单核 RISC-V 64 平台，采用 Sv39 分页机制，支持进程间地址空间隔离和进程内多线程并发执行。

用户程序通过系统调用访问内核服务。用户态访存引起的缺页异常、时钟中断和外部设备中断由陷阱处理模块接收，根据事件类型转入相应的处理过程。内核各模块通过进程控制块、地址空间、文件对象和等待队列交换运行状态。

![图 1-1　AhaCore 教学内核架构](assets/architecture.svg)

*图 1-1　AhaCore 教学内核架构*

系统的教学实验分为进程管理、内存管理、进程通信、文件系统和块设备 I/O 五部分。各实验保留原有功能和对照实现，使同一用户程序能够在不同配置下运行。内核负责记录调度、内存和设备事件，评测程序依据事件序列和程序运行结果分别检验机制与性能。

### 1.2 主要工作

项目以 LearningOS 训练营第五章内核为起点。原有程序装载、页表管理和进程切换构成系统的基本运行环境。我们在此基础上修复了程序替换后的堆边界问题，补充了时间查询、直接创建进程、Stride 调度和匿名地址映射功能。

**表 1-1　五项实验的基础与新增机制**

| 模块 | 实验起点 | 主要增量 |
| --- | --- | --- |
| 进程管理 | 单队列 Stride 调度 | 三级反馈队列、累计计时、跨级抢占及周期性提升 |
| 内存管理 | 申请时分配页帧，创建进程时立即复制 | 惰性分配、写时复制、共享零页及 Clock 页面置换 |
| 进程通信 | 多线程、文件描述符和轮询管道 | 事件驱动等待、原子短写、批量复制与匿名共享内存 |
| 文件系统 | easy-fs 磁盘布局、单级目录和同步块设备 | 多级目录、LRU 缓存、预写日志、链接、预读与合并提交 |
| 设备 I/O | 中断驱动的单块读写 | 请求排队、同块并发读取合并、批量发布与通知合并 |

**实验组织**

每个实验均提供起始工程、参考实现和指导书。多线程、系统调用接口以及设备接入等基础适配在相邻实验之间完成。以第三个实验为例，起始工程已经提供线程、管道和阻塞接口，实验任务集中在等待条件的设计、数据传输和共享映射。

五个实验共设 16 个必做关卡，配套 72 项必做功能测试、3 项文件系统选做测试和 25 项性能指标。评测平台保留每次提交的源码、用例状态和运行数据，支持按提交记录分析功能变化与性能差异。

### 1.3 内核初始化与系统调用

#### 1.3.1 内核初始化

RustSBI 完成底层初始化后，将控制权交给内核入口。汇编入口建立启动栈，随后调用 rust_main()。内核首先清零未初始化数据区，建立堆分配器、物理页帧分配器和内核地址空间，再创建初始进程。下列代码取自第五个实验的参考实现。

[os/src/main.rs · 第 105～123 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/main.rs#L105-L123)

```rust
pub fn rust_main() -> ! {
    clear_bss();
    kernel_log_info();
    mm::init();
    mm::remap_test();
    eval::init_counters();
    eval::sched_stat::init_window();
    task::add_initproc();
    println!("after initproc!");
    trap::init();
    eval::io_driver::register();
    fs::durable::mount_at_boot();
    disk::enable_interrupts();
    trap::enable_timer_interrupt();
    timer::set_next_trigger();
    loader::list_apps();
    task::run_tasks();
    panic!("Unreachable in rust_main!");
}
```

初始进程进入就绪队列后尚未执行。此时内核可以在固定的启动上下文中挂载文件系统，检查提交头并恢复尚未写完的事务。该阶段没有可供阻塞的请求线程，块设备通过轮询取得完成结果。

挂载结束后，内核启用设备中断和时钟中断，设置下一次时钟触发时间，进入 run_tasks()。从这一时刻起，普通线程等待磁盘时可以切回调度循环。启动期与运行期共用块设备接口，但等待完成的方式不同。

**时间基准**

QEMU virt 的时基频率为 10 MHz。调度器将时钟读数换算成微秒后结算配额。时基频率决定计数到时间的换算关系，中断频率决定内核检查运行状态的间隔，两者分别配置。

#### 1.3.2 系统调用与异常返回

RISC-V 用户程序将系统调用号放入 a7，将参数依次放入 a0 至 a4，执行 ecall 后进入监管态。陷阱入口保存用户寄存器，切换到内核页表与当前线程的内核栈。trap_handler() 读取 scause 和 stval，确定陷阱原因和相关地址。

[os/src/trap/mod.rs · 第 68～77 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/trap/mod.rs#L68-L77)

```rust
Trap::Exception(Exception::UserEnvCall) => {
    // jump to next instruction anyway
    let mut cx = current_trap_cx();
    cx.sepc += 4;
    // get system call return value
    let result = syscall(cx.x[17], [cx.x[10], cx.x[11], cx.x[12], cx.x[13], cx.x[14]]);
    // cx is changed during sys_exec, so we have to call it again
    cx = current_trap_cx();
    cx.x[10] = result as usize;
}
```

系统调用正常返回时，程序计数器 sepc 应指向 ecall 的后一条指令。exec() 成功后原地址空间已被替换，因此分发函数返回后必须再次取得当前陷阱上下文，再填写返回值。

缺页异常的处理不同。发生异常的访存指令尚未完成，补页成功后仍从原 sepc 执行。读、写和取指分别要求 R、W 和 X 权限。对非法地址或不允许的访问，内核结束当前进程。

**表 1-2　部分系统调用及其作用**

| 调用号 | 接口 | 作用 |
| --- | --- | --- |
| 220 / 221 | fork / exec | 派生子进程或替换当前程序 |
| 222 / 215 | mmap / munmap | 登记或解除匿名映射 |
| 260 / 462 | waitpid / waittid | 等待并回收子进程或线程 |
| 480 / 481 | shm_map / vm_stat | 建立共享映射或读取虚拟内存统计 |
| 410～415 | 评测接口 | 读取等待、调度、内存、通信、文件系统及设备指标 |

## 第 2 章 进程管理与调度

### 2.1 进程和线程的数据结构

进程是地址空间和文件资源的管理单位，线程是调度器分配处理机时间的基本单位。第一个实验中每个进程只有一个执行流。引入多线程后，内核将原有控制块拆分为进程控制块与线程控制块，调度算法仍以单个可运行任务为处理对象。

[os/src/task/process.rs · 第 15～33 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/task/process.rs#L15-L33)

```rust
pub(crate) struct ProcessControlBlock {
    pid: PidHandle,
    inner: UPSafeCell<ProcessInner>,
}

pub(crate) struct ProcessInner {
    pub(crate) memory_set: MemorySet,
    pub(crate) cwd: u32,
    pub(crate) parent: Option<Weak<ProcessControlBlock>>,
    pub(crate) children: Vec<Arc<ProcessControlBlock>>,
    pub(crate) threads: BTreeMap<usize, Arc<TaskControlBlock>>,
    pub(crate) fd_table: Vec<Option<Arc<dyn File>>>,
    pub(crate) mutex_list: Vec<Arc<dyn Mutex>>,
    pub(crate) semaphore_list: Vec<Arc<Semaphore>>,
    pub(crate) condvar_list: Vec<Arc<Condvar>>,
    pub(crate) wait_children: WaitQueue,
    pub(crate) wait_threads: WaitQueue,
    pub(crate) exiting: Option<i32>,
    pub(crate) exit_code: Option<i32>,
```

进程控制块通过 ProcessInner 管理地址空间、工作目录、父子关系、线程表和文件描述符表。同一进程中的线程共享上述资源。父进程持有子进程的强引用，子进程使用弱引用记录父进程，避免父子双方相互持有而无法回收。

[os/src/task/task.rs · 第 11～17 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/task/task.rs#L11-L17)

```rust
pub(crate) struct TaskControlBlock {
    pub(crate) process: Weak<ProcessControlBlock>,
    pub(crate) tid: usize,
    pub(crate) trap_va: usize,
    pub(crate) kernel_stack: KernelStack,
    inner: UPSafeCell<TaskControlBlockInner>,
}
```

线程控制块记录所属进程、线程号、陷阱上下文地址以及内核栈。线程表中的强引用保证阻塞线程能够继续存在，等待队列只保留弱引用。一个线程退出后，即使其等待记录仍未清理，也不会仅因该记录而长期占用内核栈。

#### 2.1.1 进程创建与程序替换

fork() 的语义是建立一份能够从当前指令之后继续执行的子进程环境。系统先构造子地址空间，复制文件描述符表中的对象句柄，再为子进程创建主线程。子进程主线程的陷阱上下文独立保存，父子进程从同一系统调用返回时可取得不同的返回值。

[os/src/task/process.rs · 第 122～140 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/task/process.rs#L122-L140)

```rust
pub(crate) fn fork(self: &Arc<Self>) -> Option<Arc<Self>> {
    let mut inner = self.inner_exclusive_access();
    if inner.threads.len() != 1 {
        return None;
    }
    let memory_set = inner.memory_set.fork_cow()?;
    let ppn = memory_set
        .translate(VirtAddr::from(TRAP_CONTEXT_BASE).floor())?
        .ppn();
    let child = Self::with_space(
        memory_set,
        inner.heap_bottom,
        inner.program_brk,
        inner.fd_table.clone(),
    );
    let thread = TaskControlBlock::new(&child, 0, TRAP_CONTEXT_BASE, ppn);
    let cx = thread.inner_exclusive_access().get_trap_cx();
    cx.kernel_sp = thread.kernel_stack.get_top();
    cx.x[10] = 0;
```

多线程进程可能存在由其他线程持有的互斥锁、未完成的设备请求和正在使用的用户栈。当前实现要求线程表中仅有一个线程才能执行 fork 或 exec。已经结束但尚未回收的线程也可能仍在表中。

**exec 与 spawn**

exec 保留进程标识并重新装载 ELF。新的堆起始地址 heap_bottom 和当前堆顶 program_brk 必须同时更新，否则新程序第一次调用 sbrk 就可能沿用旧映像的边界。内核随后更新主线程的陷阱上下文页号，以新程序入口和用户栈重新初始化现场。

若父进程只需启动一个已有程序，spawn 直接依据目标 ELF 创建新的子进程。它省去了构造父程序继承映像的步骤，适合与 fork 后立即 exec 的路径比较。两种接口提供的初始执行环境不同。

### 2.2 多级反馈队列调度算法

Stride 调度为每个任务记录累计步长，每次从就绪队列中选择累计步长最小的任务，再按其优先级增加步长。单队列实现需要扫描所有就绪项。多级反馈队列根据任务运行历史调整优先级，将选取范围限制在固定数量的队列内。

![图 2-1　三级就绪队列与配额转移](assets/mlfq.svg)

*图 2-1　三级就绪队列与配额转移*

系统设置 Q0、Q1、Q2 三级双端队列，Q0 优先级最高。新任务从 Q0 开始运行，三层配额依次为 10、20、40 ms。低层任务一次可连续运行更长时间，从而减少计算任务的切换次数。

[os/src/task/mlfq.rs · 第 37～49 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/task/mlfq.rs#L37-L49)

```rust
pub(super) fn enqueue(&mut self, task: Arc<TaskControlBlock>, position: QueuePosition) {
    let level = task.inner_exclusive_access().level;
    let queue = &mut self.ready_queue[level];
    match position {
        QueuePosition::Front => queue.push_front(task),
        QueuePosition::Back => queue.push_back(task),
    }
}

//取最高优先级的非空队列队首任务
pub(super) fn fetch(&mut self) -> Option<Arc<TaskControlBlock>> {
    self.ready_queue.iter_mut().find_map(VecDeque::pop_front)
}
```

取任务时按下标递增顺序查找第一个非空队列，并取其队首。普通入队与取队的开销由队列层数决定。全局提升需要逐项移动低层就绪任务，因此不能将整个调度过程的所有操作都视为常数时间。

#### 2.2.1 累计计时与任务降级

处理机对象在调度任务时记录本轮计时起点 run_started_us。线程被时钟中断打断、主动让出或进入阻塞时，charge_current() 取出计时起点，计算本次占用的时间，并从当前层的剩余配额中扣除。

[os/src/task/processor.rs · 第 114～136 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/task/processor.rs#L114-L136)

```rust
pub(super) fn charge_current(now: usize) -> bool {
    let mut processor = PROCESSOR.exclusive_access();
    let Some(started) = processor.run_started_us.take() else {
        return false;
    };
    let Some(task) = processor.current.as_ref() else {
        return false;
    };
    let elapsed = now.saturating_sub(started);
    let mut inner = task.inner_exclusive_access();
    let before = inner.remaining_us;
    inner.remaining_us = before.saturating_sub(elapsed);
    let key = task.key();
    sched_stat::on_charge(key, elapsed);
    sched_stat::record_overrun(elapsed as u64, before as u64);
    thread_trace::push(key, now, Event::Charge {
        level: inner.level,
        before,
        elapsed,
        after: inner.remaining_us,
    });
    inner.remaining_us == 0
}
```

计时起点通过 take() 取出并清空。同一段运行时间只能结算一次。减法采用饱和运算，若中断到达时任务已经超过本级配额，余额归零，同时由评测模块记录超时量。

例如，Q0 的任务先运行 4 ms 后主动让出，再次执行 3 ms 后又让出，此时仍只剩 3 ms。第三次运行满 3 ms 时，任务降入 Q1，取得新的 20 ms 配额。若每次主动让出均重置配额，任务即可通过频繁调用 yield 长期占据最高优先级。

进入阻塞时也要先结算已消耗的时间。线程在等待队列中停留的时间不计入运行配额，重新得到处理机时才开始下一轮计时。

#### 2.2.2 抢占与周期性提升

调度器在检查点先结算配额。配额耗尽的任务按新层级回到队尾，未耗尽而主动让出的任务保留余额回到本层队尾。随后检查提升周期，最后判断当前尚未入队的任务是否需要被更高层任务抢占。

[os/src/task/mod.rs · 第 109～131 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/task/mod.rs#L109-L131)

```rust
if task_cx_ptr.is_none() {
    let task = current_task().unwrap();
    let (level, remaining_us) = {
        let inner = task.inner_exclusive_access();
        (inner.level, inner.remaining_us)
    };
    //周期性优先级提升。Q0：保留剩余配额，继续运行，Q1，Q2停止入Q0队尾
    if boosted && level > 0 {
        task.inner_exclusive_access().reset_mlfq_level(0);
        debug!("[mlfq] boost pid={} from={}", task.getpid(), level);
        task_cx_ptr = Some(requeue_current(QueuePosition::Back, "boost", now));
    }
    // 5、高优先级抢占， 保留原层级和剩余配额，放回原队列队首
    else if manager::has_higher_ready(level) {
        debug!(
            "[mlfq] preempt pid={} level={} remaining_us={}",
            task.getpid(),
            level,
            remaining_us
        );
        task_cx_ptr = Some(requeue_current(QueuePosition::Front, "preempt", now));
    }
}
```

高层任务就绪并不意味着在唤醒函数中立即发生上下文切换。检查点发现更高层队列非空时，被抢占的任务退回本层队首。该任务已经等待过一次，恢复时可优先用完本轮余额。

**周期性提升**

提升周期为 200 ms。原 Q0 队列中的任务保持顺序和余额，Q2、Q1 中的任务依次追加到 Q0 队尾。正在运行的低层任务在同一检查点完成提升。该过程缩短了持续有高层任务到达时低层任务可能出现的长期等待。

线程阻塞期间不在就绪队列内。唤醒时，内核比较阻塞起点 blocked_at 与最近一次提升时间 last_boost_us。若阻塞跨越了提升时刻，处于低层的线程在重新入队前补做提升。

### 2.3 调度循环与上下文切换

系统分别保存用户态陷阱上下文 TrapContext 和内核任务上下文 TaskContext。前者记录从用户程序进入内核时的寄存器状态，后者保存内核执行流切换所必需的返回地址、栈指针及被调用者保存寄存器。

![图 2-2　线程阻塞、调度与恢复](assets/switch.svg)

*图 2-2　线程阻塞、调度与恢复*

假设线程 A 读取空管道，写端仍处于打开状态。A 在读等待队列登记后切换到调度栈。调度循环选中线程 B，并把 B 的状态改为 Running。B 写入管道时只负责使 A 恢复就绪，B 可以继续执行到下一次调度点。

[os/src/task/processor.rs · 第 85～94 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/task/processor.rs#L85-L94)

```rust
// release coming task_inner manually
drop(task_inner);
// release coming task TCB manually
processor.current = Some(task);
processor.run_started_us = Some(now);
// release processor manually
drop(processor);
unsafe {
    __switch(idle_task_cx_ptr, next_task_cx_ptr);
}
```

线程 A 再次获选时，处理机从调度循环切回 A 的内核栈，恢复在 schedule() 内部暂停的执行流。A 返回原来的读循环，重新检查管道中的数据。系统调用完成后，陷阱返回过程才将处理机交还给用户程序。

### 2.4 调度性能测试

#### 2.4.1 首次响应时间

测试固定进程创建方式和混合负载，分别选择 RR、Stride 与 MLFQ。对每个短任务记录从进入就绪状态到首次获得 CPU 的间隔。每轮先计算短任务平均等待时间，再取 10 轮的中位数。

![图 2-3　短任务首次响应时间（ms）](assets/response.svg)

*图 2-3　短任务首次响应时间（ms）*

RR 将短任务加入同一就绪队列，前方的计算任务需要依次让出处理机。MLFQ 将已耗尽配额的计算任务逐级下移，新创建的短任务可优先从 Q0 获选。在本组负载下，MLFQ 的首次响应时间比 RR 减少约 77.6%。

#### 2.4.2 就绪队列操作开销

![图 2-4　一次入队与取队的平均指令计数](assets/queuecost.svg)

*图 2-4　一次入队与取队的平均指令计数*

就绪任务数为 200 时，Stride 和 MLFQ 的平均指令计数分别为 2,578.5 和 54。测试使用 rdinstret 记录模拟环境下的相对指令开销。两种算法在一次取队时需要检查的对象数量不同，响应时间接近的配置仍可表现出明显不同的取队开销。

#### 2.4.3 时钟频率对配额结算的影响

时间配额由实际运行时间决定，而检查点由时钟和调度事件决定。任务在两次中断之间用尽配额时，若期间未发生其他调度事件，内核要等到下一次中断才能发现配额耗尽。

**表 2-1　不同检查频率下的时间误差与中断开销**

| 中断频率 | 平均超时量（ms） | 最大超时量（ms） | 处理时间占比 |
| --- | --- | --- | --- |
| 100 Hz | 0.994 | 9.988 | 0.268% |
| 200 Hz | 0.478 | 4.704 | 0.498% |
| 500 Hz | 0.260 | 1.839 | 1.207% |
| 1,000 Hz | 0.241 | 0.943 | 2.265% |

从 100 Hz 提高到 500 Hz，检查间隔由 10 ms 缩短至 2 ms，最大超时量下降到 1.839 ms。进一步提高到 1,000 Hz 时，平均超时量仅减少约 0.019 ms，中断处理时间占比则继续上升。对于同一配额，检查精度和中断开销需要同时考虑。

**全局提升周期的选择**

对周期性提升使用另一组测试。提升周期分别为 100、200 和 500 ms 时，长任务最长等待时间的中位数为 37.868、87.214 和 128.222 ms。关闭提升时本组负载也未出现饥饿，且最长等待时间波动较大。因此，这组数据可以用于比较固定负载下的等待情况，不能据此断言关闭提升一定出现饥饿。

调度测试分别记录首次响应、最长等待和调度器自身开销。前两项反映具体任务的运行状态，第三项反映每次调度操作需要执行的工作量。

## 第 3 章 内存管理

### 3.1 地址空间与页帧管理

AhaCore 采用 Sv39 三级页表，基本页大小为 4 KiB。一个虚拟地址由三级页表索引和页内偏移组成。页表完成地址转换，地址空间对象 MemorySet 负责维护映射范围、访问权限以及物理资源的归属。

**表 3-1　地址空间中的主要数据结构**

| 数据结构 | 索引依据 | 主要作用 |
| --- | --- | --- |
| PageTable | 三级虚页索引 | 保存虚页到物理页的映射和权限 |
| MapArea | 连续虚页区间 | 管理装入段、用户栈和陷阱上下文等映射 |
| Regions | 匿名区间起始页 | 记录申请范围与原始权限 |
| anonymous_pages | 虚页号 | 保存当前驻留的匿名页帧引用 |
| Clock | 虚页队列与槽位表 | 选择换出页，记录已换出页面的位置 |

物理页分配器维护尚未分配的连续区间和已经归还的物理页号。分配时优先使用回收栈，回收栈为空时再从连续区间取出下一页。

[os/src/mm/frame_allocator.rs · 第 70～79 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/mm/frame_allocator.rs#L70-L79)

```rust
fn alloc(&mut self) -> Option<PhysPageNum> {
    if let Some(ppn) = self.recycled.pop() {
        Some(ppn.into())
    } else if self.current == self.end {
        None
    } else {
        self.current += 1;
        Some((self.current - 1).into())
    }
}
```

FrameTracker 的析构函数将页号归还给分配器。共享页面由 Arc 包装，页表项只记录物理页号。清除一条页表映射后，还必须释放地址空间中对应的页帧引用。最后一个强引用释放时，物理页才可重新分配。

### 3.2 匿名映射与惰性分配

原有 mmap 在申请时为整个区间建立映射。对于只访问其中少量页面的程序，分配和清零大量页帧会增加启动时间与物理内存占用。惰性分配将地址区间登记与物理页分配分为两个阶段。

[os/src/mm/vm.rs · 第 5～19 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/mm/vm.rs#L5-L19)

```rust
#[derive(Default, Clone)]
pub(super) struct Regions(BTreeMap<VirtPageNum, (VirtPageNum, PTEFlags)>);

impl Regions {
    pub(super) fn add(&mut self, pages: VPNRange, flags: PTEFlags) {
        if pages.get_start() != pages.get_end() {
            self.0.insert(pages.get_start(), (pages.get_end(), flags));
        }
    }

    pub(super) fn flags(&self, page: VirtPageNum) -> Option<PTEFlags> {
        let (_, &(end, flags)) = self.0.range(..=page).next_back()?;
        (page < end).then_some(flags)
    }
```

Regions 使用有序映射，以区间起始虚页号为键，保存结束页号和权限。查找时先取得起点不大于目标页的最后一个区间，再根据右端点判定目标页是否落入其中。该检查依赖区间互不重叠的约束。

**区间登记**

map_anonymous() 检查地址对齐、长度、访问权限及区间冲突。尚未分配页帧的区间也必须参与重叠检查。当前实现保留单次申请页数与可用页帧数的检查，因而延迟建立映射不等于允许任意规模的地址空间超额申请。

**局部解除映射**

假设申请虚页区间 [10, 20)，随后解除 [13, 16)。区域表保留 [10, 13) 与 [16, 20)，两段继承原权限。被解除的页面可能从未访问、已驻留或已经换出，分别需要撤销区间登记、释放页帧或者释放交换槽引用。

#### 3.2.1 首次访问的缺页处理

处理器访问无有效页表项的虚页时产生缺页异常。内核依据访存类型检查原始权限，并查询该虚页是否已经有交换槽。对于换出过的页面，必须先恢复原数据，不能用全零内容代替。

[os/src/mm/memory_set/anonymous.rs · 第 59～88 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/mm/memory_set/anonymous.rs#L59-L88)

```rust
fn populate(&mut self, vpn: VirtPageNum, access: PTEFlags) -> Option<PhysPageNum> {
    let flags = self.regions.flags(vpn)?;
    if !flags.contains(access) || self.anonymous_pages.contains_key(&vpn) {
        return None;
    }
    let swapped = self.clock.slots.get(&vpn).cloned();
    let zero = swapped.is_none() && access == PTEFlags::R;
    let (frame, perms) = if zero {
        (Arc::clone(&ZERO_PAGE), fork_flags(flags))
    } else {
        let frame = self.private_frame()?;
        if let Some(slot) = &swapped {
            slot.load(frame.ppn)?;
        }
        (Arc::new(frame), flags)
    };
    let ppn = frame.ppn;
    if !self.page_table.try_map(vpn, ppn, perms | PTEFlags::A) {
        return None;
    }
    self.anonymous_pages.insert(vpn, frame);
    if !zero {
        self.clock.queue.push_back(vpn);
    }
    if swapped.is_some() {
        self.clock.slots.remove(&vpn);
        self.clock.reloads += 1;
    }
    Some(ppn)
}
```

首次读取尚无数据的匿名页时，内核取得共享零页引用。首次写入则经 private_frame() 分配私有页帧。新映射建立成功后才登记驻留页。普通私有页加入 Clock 队列，全局零页不进入置换队列。

若换入过程中分配页帧、读取交换盘或建立映射失败，函数不会提前删除原交换槽。这样可以避免有效数据尚未重新驻留，保存它的磁盘空间却已被回收。

### 3.3 写时复制

#### 3.3.1 父子进程的页表构造

立即复制方式为子进程分配新的用户页帧并复制全部内容。对于随后立即执行 exec 的子进程，这些页面很快会被新程序替换。写时复制使父子进程先共用物理页帧，在第一次写入时完成必要的分离。

![图 3-1　父子进程写时分离](assets/cow.svg)

*图 3-1　父子进程写时分离*

页表项使用第 8 位 COW 标记写时复制页，第 9 位 SHARED 标记显式共享页。原来允许写入的私有用户页将写权限位 W 置为 0，再设置 COW。原本只读的页面保留只读权限，避免后续将非法写入误判成写时复制。

[os/src/mm/memory_set.rs · 第 569～575 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/mm/memory_set.rs#L569-L575)

```rust
fn fork_flags(flags: PTEFlags) -> PTEFlags {
    if flags.contains(PTEFlags::U | PTEFlags::W) && !flags.contains(PTEFlags::SHARED) {
        (flags - PTEFlags::W) | PTEFlags::COW
    } else {
        flags
    }
}
```

fork_cow() 为子进程建立独立页表，并为陷阱上下文分配独立页帧。父页表需要撤销写权限的项目先保存在 protect_parent 中，待子页表建立成功后再统一修改。这样，创建失败不会使父进程提前失去原有写权限。

#### 3.3.2 写保护异常与原地复用

写入 COW 页时，物理数据仍然驻留在内存中。异常由写权限不足引起。内核先确认页表项具有用户访问权限和 COW 标志，再从匿名页表或普通映射区域取得持有该页帧的句柄。

[os/src/mm/memory_set/anonymous.rs · 第 115～138 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/mm/memory_set/anonymous.rs#L115-L138)

```rust
        let frame = match self.anonymous_pages.get_mut(&vpn) {
            Some(frame) => frame,
            None => self
                .areas
                .iter_mut()
                .find_map(|area| area.data_frames.get_mut(&vpn))?,
        };
        if Arc::strong_count(frame) > 1 {
            let private = frame_alloc()?;
            private
                .ppn
                .get_bytes_array()
                .copy_from_slice(frame.ppn.get_bytes_array());
            *frame = Arc::new(private);
        }
        frame.ppn
    };
    self.page_table.replace_leaf(
        vpn,
        ppn,
        (flags - PTEFlags::COW) | PTEFlags::W | PTEFlags::A,
    );
    Some(ppn)
}
```

若页帧仍有多个强引用，则生成独立副本并替换当前映射持有的句柄。若原页帧已经独占，直接复用原物理页。上述两条路径最后都清除 COW 标志并恢复写权限。内核临时持有的强引用也可能使计数增加，此时采用保守的复制策略。

**多代进程的写入隔离**

父进程派生子进程后，子进程再次 fork，三者可指向同一原始页帧。孙进程首先写入时产生第一个副本；子进程写入时产生第二个副本。父进程最后写入时，若无其他引用，只需恢复权限。该例中发生三次写保护异常，但只复制两次数据。

#### 3.3.3 内核向用户空间写回

内核通过物理地址修改用户缓冲区时，不会自动触发用户页表的写保护异常。若系统调用直接向共享物理页写入结果，父子进程之间的隔离将被破坏。因此，系统调用写回与用户态写缺页共用 ensure_user_writable()。

[os/src/mm/memory_set.rs · 第 389～405 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/mm/memory_set.rs#L389-L405)

```rust
let mut addr = start;
let mut chunks = Vec::new();
while addr < end {
    let va = VirtAddr::from(addr);
    let Some(ppn) = self.ensure_user_writable(va.floor()) else { return false; };
    let offset = va.page_offset();
    let len = (end - addr).min(PAGE_SIZE - offset);
    // 固定已验证的匿名页，防止后续换入把先前记录的物理页帧淘汰。
    let pin = self.anonymous_pages.get(&va.floor()).cloned();
    chunks.push((ppn, offset, len, pin));
    addr += len;
}
let mut src = bytes;
for (ppn, offset, len, _pin) in chunks {
    ppn.get_bytes_array()[offset..offset + len].copy_from_slice(&src[..len]);
    src = &src[len..];
}
```

对于跨页写回，内核先计算每一段的物理页号、页内偏移和长度，把验证结果加入 chunks。已检查的匿名页由临时句柄固定，使后续页面换入时不能把前面的页面换出。全部页面检查完成后才开始复制数据。

例如，8 字节结果从第一页末尾前 4 字节处开始写入。若第二页只读，本次写回应当失败，第一页末尾的 4 字节也必须保持原值。预检查阶段可能已为第一页建立了新映射，保证的是用户数据没有被部分改写。

### 3.4 共享零页与局部页面置换

#### 3.4.1 共享零页

匿名区间对程序呈现初始值为零的存储空间。若程序只读取其中的页面，为每页保留一份相同的数据没有必要。内核启动时初始化全局零页，首次读取时由多个虚页映射到同一物理页帧。

[os/src/mm/memory_set/anonymous.rs · 第 105～113 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/mm/memory_set/anonymous.rs#L105-L113)

```rust
if !flags.contains(PTEFlags::COW) {
    return None;
}
let ppn = if pte.ppn() == ZERO_PAGE.ppn {
    let frame = self.private_frame()?;
    let ppn = frame.ppn;
    self.anonymous_pages.insert(vpn, Arc::new(frame));
    self.clock.queue.push_back(vpn);
    ppn
```

对于具有原始写权限的页面，首次写入会分配已清零的私有页帧。零页本身始终保持只读，不允许通过修改零页的权限来完成写入。真正的只读区间没有 COW 标志，写入时直接失败。

**表 3-2　匿名页访问过程的页帧变化**

| 操作 | 私有驻留数据页 | 主要新增资源 |
| --- | --- | --- |
| 申请 1,024 页 | 0 | 区间记录 |
| 逐步读完 1,024 页 | 0 | 累计新增 3 个页帧（含页表） |
| 改写其中 32 页 | 32 | 32 个私有数据页 |

测试分别记录实际驻留的私有数据页和包括页表在内的新增页帧。应用读取 1,024 页后，私有数据页数仍为零，但地址转换所需的页表结构已经扩展。将两类计数分开能避免低估地址空间管理本身的成本。

#### 3.4.2 Clock 算法

每个地址空间维护一条私有匿名页队列。安装交换盘后，当队列长度达到 64 页，下一次申请私有页帧先调用 make_room()。队首代表当前扫描位置，跳过的候选页移动到队尾。

![图 3-2　Clock 的第二次访问机会](assets/clock.svg)

*图 3-2　Clock 的第二次访问机会*

[os/src/mm/clock.rs · 第 40～62 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/mm/clock.rs#L40-L62)

```rust
for _ in 0..2 * count {
    let vpn = *self.queue.front()?;
    let frame = frames.get(&vpn)?;
    if Arc::strong_count(frame) != 1 {
        self.queue.rotate_left(1);
        continue;
    }
    let flags = table.translate(vpn)?.flags();
    if !cfg!(vm_fifo) && flags.contains(PTEFlags::A) {
        table.replace_leaf(vpn, frame.ppn, flags - PTEFlags::A);
        // 返回用户态前 __restore 统一执行 sfence.vma。
        self.chances += 1;
        self.queue.rotate_left(1);
        continue;
    }
    let slot = swap::Slot::store(frame.ppn)?;
    self.slots.insert(vpn, slot);
    table.unmap_and_reclaim(vpn);
    frames.remove(&vpn);
    self.queue.pop_front();
    self.evictions += 1;
    return Some(());
}
```

访问位 A 由地址转换过程记录页面是否被访问。扫描到 A 为 1 的页面时，将其清零并给予一次保留机会；再次扫描时仍未访问的独占页面可被换出。返回用户态时，跳板代码执行 sfence.vma，使后续访问使用更新后的映射。

强引用数超过 1 的页面可能由多个进程共享，或正被内核固定。一次扫描最多检查两圈，若全部候选都无法换出，允许队列暂时超过阈值。64 页限制的是局部置换的触发时机。

#### 3.4.3 交换槽与页面生命周期

系统为换页保留独立的 VirtIO 块设备。交换盘签名用于识别设备，避免将普通文件系统镜像当作交换区。每个页帧大小为 4 KiB，对应 8 个 512 字节扇区。当前实现设置 2,048 个交换槽。

[os/src/mm/swap.rs · 第 81～110 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/mm/swap.rs#L81-L110)

```rust
pub(super) struct Slot(usize);

impl Slot {
    pub(super) fn store(ppn: PhysPageNum) -> Option<Arc<Self>> {
        let mut guard = DISK.exclusive_access();
        let disk = guard.as_mut()?;
        // 传输全部成功之后才占用槽。失败时原页及映射仍有效。
        let slot = *disk.free.last()?;
        for (i, sector) in ppn.get_bytes_array().chunks_exact(SECTOR).enumerate() {
            disk.dev.write_block(slot * SECTORS + i, sector).ok()?;
        }
        disk.free.pop();
        Some(Arc::new(Self(slot)))
    }

    pub(super) fn load(&self, ppn: PhysPageNum) -> Option<()> {
        let mut guard = DISK.exclusive_access();
        let disk = guard.as_mut()?;
        for (i, sector) in ppn.get_bytes_array().chunks_exact_mut(SECTOR).enumerate() {
            disk.dev.read_block(self.0 * SECTORS + i, sector).ok()?;
        }
        Some(())
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        DISK.exclusive_access().as_mut().unwrap().free.push(self.0);
    }
}
```

换出前，系统取得候选槽号并逐扇区写入，全部写入成功后才从空闲表中取走该槽。随后记录虚页到槽位的对应关系，撤销叶页表项，释放当前驻留页帧。若写盘失败，原映射及页帧继续有效。

已经换出的页面再次参与 fork 时，父子进程各自保存同一个交换槽的强引用。子进程换入后删除自己的槽位引用，父进程仍可从原槽位恢复数据。最后一个引用释放时，槽位重新进入空闲表。这样无需在 fork 时读回整片换出区域。

### 3.5 内存管理性能测试

#### 3.5.1 进程创建开销

固定 MLFQ 调度策略，父进程先写入指定数量的页面。分别采用立即复制后执行新程序、写时复制后执行新程序及 spawn 直接创建三种方式，统计启动到退出回收的平均耗时。

![图 3-3　预写 1,024 页后创建、执行与回收的平均耗时（ms）](assets/fork.svg)

*图 3-3　预写 1,024 页后创建、执行与回收的平均耗时（ms）*

父进程预写 1,024 页时，立即复制路径每次分配页帧数的中位数为 1,090，COW 为 28.5，spawn 为 19。28.5 是两个中间样本的平均值。COW 保留 fork 的继承语义，spawn 适用于直接装载新程序的情形。

#### 3.5.2 热点页换入次数

![图 3-4　热点页累计换入次数（次）](assets/hot.svg)

*图 3-4　热点页累计换入次数（次）*

驻留阈值为 64 页。第 10 批访问时，FIFO 重新换入了全部 8 个热点页，Clock 仍只记录了最初的 8 次换入。16 批结束后，两种算法累计换出次数分别为 144 和 136。两组采用相同页帧预算，差异来自访问位对候选页选择的影响。

## 第 4 章 线程同步与进程通信

### 4.1 基于事件的等待机制

系统中存在多种持续时间不可预知的等待。父进程可能等待子进程退出，线程可能等待管道内出现数据，块设备请求则需要等待中断。在轮询方式下，等待线程每次检查条件不成立就主动让出处理机，随后又会被调度器选中。改为事件等待后，线程只有在相关条件发生变化时才有必要重新参与调度。

![图 4-1　空管道读与条件复查](assets/pipe.svg)

*图 4-1　空管道读与条件复查*

WaitQueue 保存等待条件和指向线程控制块的弱引用。不同对象赋予条件字段不同的含义。回收操作使用目标编号，管道写者使用所需空间，普通互斥等待使用统一的占位值。

**表 4-1　等待队列的唤醒规则**

| 方法 | 触发条件 | 选择范围 |
| --- | --- | --- |
| wake_one | 出现一个可用资源 | 按队列次序选择一个有效等待者 |
| wake_fitting | 管道释放写空间 | 首个满足本次空闲容量的写者 |
| wake_matching | 指定进程或线程退出 | 匹配目标编号或等待任意目标的线程 |
| wake_all | 端点关闭或共同请求完成 | 所有有效等待者 |

#### 4.1.1 子进程等待与回收

waitpid 的参数指定目标进程，传入 −1 表示等待任意子进程。内核首先检查父子关系，再查询相应的退出码。目标存在且尚未结束时，内核登记等待条件，释放进程内部状态的可变借用，随后切换到调度循环。

[os/src/syscall/process.rs · 第 60～83 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/syscall/process.rs#L60-L83)

```rust
pub fn sys_waitpid(pid: isize, exit_code_ptr: *mut i32) -> isize {
    loop {
        let process = current_process();
        let mut inner = process.inner_exclusive_access();
        let matches = |child: &ProcessControlBlock| pid == -1 || child.getpid() == pid as usize;
        if inner.exiting.is_some() || !inner.children.iter().any(|p| matches(p)) {
            return -1;
        }
        let result = inner.children.iter().enumerate().find_map(|(idx, child)| {
            if matches(child) { child.inner_exclusive_access().exit_code.map(|code| (idx, code)) }
            else { None }
        });
        if let Some((idx, code)) = result {
            if !inner.memory_set.copy_to_user(exit_code_ptr as usize, &code.to_ne_bytes()) {
                return -1;
            }
            return inner.children.remove(idx).getpid() as isize;
        }
        inner.wait_children.register(pid as usize);
        drop(inner);
        drop(process);
        crate::task::block_current_and_run_next();
    }
}
```

子进程退出时先公布退出状态，再唤醒父进程中与其 PID 匹配的等待者。恢复执行的线程从循环起点重新检查。多个线程等待同一子进程时，其中一个线程可能已将该子进程回收，其他线程不能继续使用原来的索引。

写回退出码和删除子进程记录的次序同样重要。若调用者提供的缓冲区不可写，copy_to_user 返回失败，子进程仍留在列表内。调用者可提供合法地址再次回收，既不会丢失退出码，也不会提前释放 PID。

#### 4.1.2 线程退出与同步原语

普通线程退出后，内核回收该线程的用户栈等独立映射，唤醒等待相应线程号的线程。主线程退出时，内核先设置进程退出状态，唤醒仍在等待的其他线程。只有当运行中的线程数归零后，才能释放整个地址空间，并向父进程公布进程退出码。

[os/src/task/mod.rs · 第 241～254 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/task/mod.rs#L241-L254)

```rust
let mut inner = process.inner_exclusive_access();
if task.tid == 0 {
    inner.exiting = Some(exit_code);
    inner.wait_children.wake_all();
    inner.wait_threads.wake_all();
    for sibling in inner.threads.values() {
        if sibling.tid != 0 {
            wakeup_task(Arc::clone(sibling));
        }
    }
} else {
    inner.reclaim_thread_pages(task.tid);
    inner.wait_threads.wake_matching(task.tid);
}
```

**条件变量**

线程等待条件变量时必须先加入等待队列，再释放保护共享状态的互斥锁。若交换这两步，另一线程可能在等待者尚未登记时发出通知，导致等待者无法恢复。

[os/src/sync/blocking.rs · 第 111～116 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/sync/blocking.rs#L111-L116)

```rust
pub(crate) fn wait(&self, mutex: Arc<dyn Mutex>) {
    self.0.exclusive_access().register(0);
    mutex.unlock();
    block_current_and_run_next();
    mutex.lock();
}
```

唤醒后需重新取得互斥锁，再由调用方检查共享状态。该等待协议依赖单核内核的临界区和调度约束。扩展到多核时，登记等待者与切换为阻塞状态之间还需要跨核同步。

### 4.2 阻塞式管道与原子短写

管道由读端、写端和一个 512 字节环形缓冲区组成。两端共用同一份状态。读者从队首取走数据，写者依据队首位置和当前有效长度计算队尾。空缓冲区与满缓冲区均可能出现首尾下标相等的情况，内核使用有效长度区分两者。

[os/src/fs/pipe.rs · 第 13～30 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/fs/pipe.rs#L13-L30)

```rust
const CAPACITY: usize = 512;
const ATOMIC_WRITE: usize = 64;

struct PipeState {
    data: [u8; CAPACITY],
    head: usize,
    len: usize,
    read_open: bool,
    write_open: bool,
    readers: WaitQueue,
    writers: WaitQueue,
}

/// IPC pipe
pub struct Pipe {
    reader: bool,
    state: Arc<UPSafeCell<PipeState>>,
}
```

当缓冲区为空且仍有写端时，读者加入读等待队列。最后一个写端关闭后，内核唤醒全部读者。剩余数据仍可读取，数据耗尽后读取返回 0。最后一个读端关闭时，所有等待空间的写者都应被唤醒，重新判断能否继续写入。

**多读者与多写者**

多个线程可通过复制或继承的文件描述符访问同一管道。并发写入的数据按提交次序进入共同的字节流。读者从管道头部消费已有数据，内核不按发送进程筛选，也不向每个读者广播相同内容。需要定向投递时，应用可以为各接收方建立独立管道。

#### 4.2.1 写入长度与等待条件

本实验将原子短写上限设置为 64 字节。长度不超过此值的单次写请求必须等到全部数据都能放入缓冲区后再提交。较长请求只要存在可用空间就允许开始传输，提交长度由剩余数据量和空闲空间共同决定。

[os/src/fs/pipe.rs · 第 119～136 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/fs/pipe.rs#L119-L136)

```rust
let needed = if len <= ATOMIC_WRITE { len } else { 1 };
let mut done = 0;
while done < len {
    if current_is_exiting() {
        return -1;
    }
    let mut state = self.state.exclusive_access();
    if !state.read_open {
        break;
    }
    let free = CAPACITY - state.len;
    if free < needed {
        state.writers.register(needed);
        drop(state);
        block_current_and_run_next();
        continue;
    }
    let count = (len - done).min(free);
```

![图 4-2　按空闲空间选择写者](assets/waitspace.svg)

*图 4-2　按空闲空间选择写者*

队列中的写者 A 需要 64 字节，写者 B 需要 32 字节。缓冲区初始空闲 40 字节，A 此时无法写入，B 可以完成提交。读者再释放 56 字节后，空闲容量达到 64 字节，A 可以被唤醒。

若单次请求为 100 字节，空闲容量为 120 字节，则允许一次写完。若只剩 40 字节，则先写入 40 字节。该请求并不保证前 50 字节原子提交。需要此保证的应用应将前 50 字节单独作为一次短写。

#### 4.2.2 条件匹配与批量复制

缓冲区释放空间后，若简单唤醒等待队首，可能出现队首请求仍然无法写入，而后面的请求具备写入条件却继续等待的情况。wake_fitting() 从队首开始扫描，跳过条件尚未满足的写者。

[os/src/task/wait.rs · 第 46～64 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/task/wait.rs#L46-L64)

```rust
pub(crate) fn wake_fitting(&mut self, available: usize) {
    let mut i = 0;
    while i < self.tasks.len() {
        let (needed, task) = &self.tasks[i];
        let task = task
            .upgrade()
            .filter(|t| t.inner_exclusive_access().task_status == TaskStatus::Blocked);
        if let Some(task) = task {
            if *needed > available {
                i += 1;
                continue;
            }
            self.tasks.remove(i);
            wakeup_task(task);
            break;
        }
        self.tasks.remove(i);
    }
}
```

等待队列决定哪些线程可以恢复就绪，MLFQ 决定这些线程何时获得 CPU。线程真正运行前，可用空间可能已被其他写者消耗。因此唤醒不预留缓冲区，被唤醒的线程仍需重新判断空间。

**环形缓冲区的数据复制**

若管道容量为 512 字节，队首为 500，本次取出 32 字节，则先复制下标 500～511 的 12 字节，再从下标 0 复制剩余 20 字节。新的队首为 20。两段连续复制替代了逐字节取模。

读端先将数据复制到临时缓冲区，待用户空间写回成功后再移动队首。若写回失败，原数据仍可供后续读者使用，并唤醒其他读者，避免一次错误阻断整个读队列。

### 4.3 匿名共享内存

普通匿名映射在 fork 后按写时复制规则处理，任何一方写入都可能建立自己的副本。进程通信要求父子进程继续访问同一份物理数据，因此 shm_map() 在创建映射时即分配页帧，并在页表中设置 SHARED 标志。

[os/src/mm/memory_set.rs · 第 99～112 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/mm/memory_set.rs#L99-L112)

```rust
let flags = PTEFlags::from_bits_truncate((prot as u16) << 1) | PTEFlags::U | kind;
// 显式共享映射必须在 fork 前建立同一组可写页帧。
if kind.contains(PTEFlags::SHARED) {
    for page in pages {
        let mapped =
            frame_alloc().filter(|frame| self.page_table.try_map(page, frame.ppn, flags));
        let Some(frame) = mapped else {
            self.release_anonymous(VPNRange::new(pages.get_start(), page));
            return false;
        };
        self.anonymous_pages.insert(page, Arc::new(frame));
    }
}
self.regions.add(pages, flags);
```

共享映射创建途中可能因页帧不足而失败。系统按已成功映射的前缀撤销页表项和页帧引用，待所有页面就绪后再登记整个区间。子进程继承地址空间时沿用共享映射的写权限，也不会将其加入私有页的 Clock 置换队列。

![图 4-3　一页共享缓冲区的交接](assets/shared.svg)

*图 4-3　一页共享缓冲区的交接*

本实现用于通过 fork 继承共享区域的进程。发送者写完数据后通过第一条管道通知接收者，接收者处理完毕后再经第二条管道确认。第二次通知保证发送者不会在前一批数据尚未读完时提前覆盖共享页。

### 4.4 通信性能测试

#### 4.4.1 轮询与阻塞

空管道等待约 150 ms 时，采用切片复制的轮询组记录约 8.70 万次无效调度，阻塞组为 0。阻塞消除了等待期间的反复运行。实际传输速度还取决于管道容量、每次请求长度和复制方式。

![图 4-4　4 KiB 写入请求的管道吞吐量（MiB/s）](assets/pipebw.svg)

*图 4-4　4 KiB 写入请求的管道吞吐量（MiB/s）*

请求长度为 4 KiB 时，一次调用跨越多个缓冲区。阻塞方式下，将逐字节复制改为批量复制，吞吐量从 31.20 MiB/s 提高到 34.00 MiB/s。该结果描述本次读写交替的负载，不能直接推广到所有生产者与消费者组合。

#### 4.4.2 管道与共享内存

![图 4-5　按 4 KiB 分块传输的有效吞吐量（MiB/s）](assets/transfer.svg)

*图 4-5　按 4 KiB 分块传输的有效吞吐量（MiB/s）*

传输 256 KiB 时，管道数据先写入再读出内核缓冲区，共涉及 512 KiB 的缓冲区数据复制。共享内存通过管道传递控制信息，数据载荷留在共享页中。两端仍需访问和校验数据，实测吞吐量约为管道组的 1.95 倍。

## 第 5 章 文件系统

### 5.1 文件系统总体结构

AhaCore 沿用 easy-fs 的基本磁盘布局与镜像工具。原有单级目录把所有文件放在根目录中，目录扩展后，内核需要依次解析路径分量，并同时维护目录内容、索引节点和分配位图。一次文件操作可能更新多个盘块，因此将路径管理、块缓存和日志提交统一在 DurableFs 中处理。

![图 5-1　文件访问的分层结构](assets/filesystem.svg)

*图 5-1　文件访问的分层结构*

[easy-fs/src/durable.rs · 第 60～69 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/easy-fs/src/durable.rs#L60-L69)

```rust
/// easy-fs 磁盘格式上的目录、LRU 和支持合并提交的日志。
pub struct DurableFs {
    dev: Arc<dyn BlockIo>,
    layout: Layout,
    journal: Journal,
    open_inodes: Mutex<LinkState>,
    cache: Mutex<VecDeque<(u32, Block)>>,
    writers: Mutex<WriteGroup>,
    yield_task: fn(),
}
```

系统调用层通过文件描述符找到打开的文件对象。文件对象保存访问方式和当前偏移，向文件系统传递索引节点号及需要访问的字节范围。文件系统负责将逻辑文件偏移转换成盘块号，底层块设备只接收块号和数据。

文件系统与设备之间使用 BlockIo 接口。同步驱动可以依次写入多个盘块，中断驱动则可将一组盘块同时提交。两种实现必须遵循相同的完成及刷盘语义。

### 5.2 多级目录与路径解析

目录文件按固定长度保存目录项，每个目录项将名称与索引节点号联系起来。进程控制块中的 cwd 保存当前工作目录的索引节点号。目录的层次关系和单个文件内部的块索引是两个独立问题。

[easy-fs/src/durable/links.rs · 第 81～102 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/easy-fs/src/durable/links.rs#L81-L102)

```rust
let mut dir = if path.starts_with('/') { 0 } else { cwd };
let mut parts: VecDeque<String> = path
    .split('/')
    .filter(|s| !s.is_empty())
    .map(str::to_string)
    .collect();
let mut final_dir = path.ends_with('/');
let mut follows = 0;
while let Some(name) = parts.pop_front() {
    if self.inode(changes, dir)?.kind != DIRECTORY {
        return Err(IoError::Invalid);
    }
    if name == "." || (name == ".." && dir == 0) {
        continue;
    }
    let Some(id) = self.slot(changes, dir, &name)?.1 else {
        return if parts.is_empty() && !final_dir && valid_name(&name) {
            Ok(PathEnd::Missing(dir, name))
        } else {
            Err(IoError::Invalid)
        };
    };
```

解析绝对路径从根目录开始，解析相对路径从 cwd 开始。路径按照斜线拆分，空分量被忽略。处理每个分量前检查当前节点是否为目录。单点表示当前目录，双点表示上级目录，在根目录继续向上仍停留在根目录。

设当前目录为 /data，访问 ./nested/../nested/record 时，第一次查找 nested 确认其为目录，随后经双点返回 /data，再进入 nested 查找 record。路径解析不能在检查节点类型前简单抵消一对名称与双点，否则普通文件后接双点也可能被错误接受。

若只有末级名称不存在，解析器可返回父目录与待创建名称。若中间分量不存在或末尾斜线要求目录，则不会把失败路径当成普通文件创建请求。

#### 5.2.1 索引节点和混合索引

文件系统使用 512 字节盘块和 128 字节索引节点。普通文件首先使用 28 个直接指针，随后使用一级和二级间接索引。每个盘块号占 4 字节，一个完整的索引块能够容纳 128 个块号。

[easy-fs/src/durable.rs · 第 150～164 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/easy-fs/src/durable.rs#L150-L164)

```rust
fn data_id(&self, changes: &Changes, inode: &Inode, index: usize) -> Result<u32, IoError> {
    let id = if index < DIRECT {
        inode.blocks[index]
    } else if index < DIRECT + POINTERS {
        get(&self.read_block(changes, inode.blocks[DIRECT])?, (index - DIRECT) * 4)
    } else {
        let index = index - DIRECT - POINTERS;
        if index >= POINTERS * POINTERS { return Err(IoError::Invalid); }
        let outer = self.read_block(changes, inode.blocks[DIRECT + 1])?;
        let inner = self.read_block(changes, get(&outer, index / POINTERS * 4))?;
        get(&inner, index % POINTERS * 4)
    };
    if id < self.layout.data_start || id >= self.layout.end { return Err(IoError::Invalid); }
    Ok(id)
}
```

**表 5-1　逻辑块号与索引层次**

| 索引方式 | 逻辑块号范围 | 寻址规则 |
| --- | --- | --- |
| 直接索引 | 0～27 | 直接读取索引节点中的数据块号 |
| 一级间接 | 28～155 | 先读取一级索引块，再查找第 i−28 项 |
| 二级间接 | 156～16,539 | 从 i 中减去 156，以商和余数确定两级下标 |

例如，访问逻辑块 300 时，减去前两段可直接覆盖的 156 块，得到相对序号 144。以 128 为除数，商为 1，余数为 16。先读外层索引块的第 1 项，再读对应内层索引块的第 16 项，得到实际数据块号。以上下标均从 0 开始。

教学版的理论索引范围还受磁盘空间和分配条件限制。独立国赛适配分支扩展的文件能力不计入这里的教学版实现。

#### 5.2.2 文件链接与延迟回收

硬链接在目标目录增加一个新的目录项，并将其指向已有索引节点。目录项和链接计数必须在同一事务中更新，否则中途断电可能导致名称数量与链接计数不符。

[easy-fs/src/durable/links.rs · 第 225～238 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/easy-fs/src/durable/links.rs#L225-L238)

```rust
    self.transaction(|changes| {
        let id = self.resolve(changes, cwd, source, false)?;
        let mut inode = self.inode(changes, id)?;
        if inode.kind == DIRECTORY || inode.links == 0 {
            return Err(IoError::Invalid);
        }
        if inode.links == MAX_LINKS {
            return Err(IoError::NoSpace);
        }
        self.append_name(changes, parent, name, id)?;
        inode.links += 1;
        self.put_inode(changes, id, &inode)
    })
}
```

符号链接使用独立索引节点保存目标路径，可以指向尚未创建的文件。解析器将目标路径的分量放回待处理序列。绝对目标从根开始，相对目标从符号链接所在目录开始。实现限制跟随次数为 16，避免循环引用导致无限解析。

**最后一个名称被删除时的处理**

目录中的链接数只反映名称引用。若进程已经打开文件，删除最后一个目录项后，打开的文件对象仍须能够访问原数据。系统分别管理磁盘链接计数和内存中的打开引用。

当链接数降至零时，文件系统将其作为待回收对象。最后一次打开引用释放后才可回收数据块、索引块和索引节点。若系统在目录项删除后、资源回收前中断，挂载时先恢复日志，再清理没有有效链接的遗留节点。

### 5.3 LRU 块缓存

缓存以盘块号为键，使用容量为 16 的双端队列维护最近访问次序。命中时将相应项移动到队尾；新块进入已满的缓存时，从队首移出最久未使用的项。缓存内保存的是已提交版本，尚未提交的修改保存在事务的暂存区。

[easy-fs/src/durable/transactions.rs · 第 80～95 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/easy-fs/src/durable/transactions.rs#L80-L95)

```rust
{
    let mut cache = self.cache.lock();
    if let Some(i) = cache.iter().position(|entry| entry.0 == id) {
        let entry = cache.remove(i).unwrap();
        cache.push_back(entry);
        return Ok(entry.1);
    }
}
let mut block = [0; BLOCK_SZ];
self.dev.read_block(id, &mut block)?;
// 读盘期间可能有写者完成提交。旧的读结果不能覆盖已更新的缓存。
let group = self.writers.lock();
if !group.committing && !group.recovery_required && group.epoch == changes.epoch {
    self.remember(id, block);
}
Ok(block)
```

当普通读取未命中时，文件系统释放缓存锁后再发起设备读。等待期间其他线程仍可更新文件。若读盘完成后直接把旧结果写入缓存，就可能覆盖已经提交的新版本。因此，重新进入缓存前要检查事务版本和提交状态。

**淘汰次序**

设缓存只能保存 3 块，依次读取 10、11、12、10、13。第四次访问命中 10，LRU 将其移到队尾，队列变为 11、12、10。插入 13 时淘汰 11。FIFO 不调整命中项的位置，会淘汰最早进入的 10。

查找采用线性扫描，开销随缓存容量增长。当前容量较小，这一实现便于直接观察命中与淘汰顺序。扩大缓存后，查找代价需要单独测量。

### 5.4 物理重做日志

#### 5.4.1 日志布局与提交流程

创建目录、分配文件块等操作需要多个相关盘块共同生效。系统在数据区之后预留日志区，首块保存提交头，其后保存目标块修改后的完整内容。单次提交最多容纳 24 个不同的目标块。

![图 5-2　日志写入的持久化顺序](assets/wal.svg)

*图 5-2　日志写入的持久化顺序*

[easy-fs/src/journal.rs · 第 62～72 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/easy-fs/src/journal.rs#L62-L72)

```rust
    dev.write_blocks(&logged)
        .and_then(|()| dev.flush())
        .map_err(BeforeCommit)?;
    dev.write_block(self.start, &header)
        .and_then(|()| dev.flush())
        .map_err(NeedsRecovery)?;
    dev.write_blocks(changed)
        .and_then(|()| dev.flush())
        .map_err(NeedsRecovery)?;
    self.initialize(dev).map_err(NeedsRecovery)
}
```

第一阶段先把修改后的数据写入日志槽。第二阶段记录日志标识、目标块数量与目标块号。提交头持久化后，即使第三阶段只完成部分目标块写入，挂载恢复仍可根据日志完整重放。目标块全部持久化以后，第四阶段将提交头清零并刷盘。

一次 write_block 调用返回成功只说明设备请求完成。各阶段还需调用 flush 建立先后持久化的边界。若提前清除提交头，旧目标块与新目标块可能同时存在，而恢复过程已经无法取得重放依据。

#### 5.4.2 错误处理与崩溃恢复

日志数据写入阶段失败时，系统尚未尝试发布提交头，可以放弃本次暂存修改。开始写提交头之后，错误返回不能说明提交头一定没有落盘。此后任一阶段失败都需要进入恢复状态。

[easy-fs/src/durable/transactions.rs · 第 199～221 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/easy-fs/src/durable/transactions.rs#L199-L221)

```rust
    let blocks: Vec<_> = pending.iter().map(|(&id, block)| (id, **block)).collect();
    let committed = self.journal.commit(&*self.dev, &blocks);
    let mut group = self.writers.lock();
    let result = match committed {
        Ok(()) => {
            for (id, block) in blocks {
                self.remember(id, block);
            }
            Ok(())
        }
        Err(CommitError::BeforeCommit(err)) => Err(err),
        Err(CommitError::NeedsRecovery(_)) => {
            group.recovery_required = true;
            self.cache.lock().clear();
            Err(IoError::RecoveryRequired)
        }
    };
    *ticket.lock() = Some(result);
    group.epoch = group.epoch.wrapping_add(1);
    group.committing = false;
    group.ticket = None;
    result
}
```

系统进入恢复状态时清空已提交块缓存，阻止后续操作从可能不一致的目标区继续读写。恢复程序读取日志头，检查标识、块数、目标范围以及重复块号，确认日志能够完整解释后再开始修改目标区。

重放使用完整块覆盖。若恢复过程再次断电，下一次挂载仍能按同一份日志重复写入相同数据。所有目标块写入并刷盘后才清空提交头。重复执行恢复不会把同一次追加或计数修改重复计算。

#### 5.4.3 并发事务准备与合并提交

若每个小写请求都独立提交，多个线程会重复支付提交头写入和刷盘的开销。文件系统允许写者先在各自的 Changes 中准备修改，再把没有冲突的修改加入当前事务组。每组共享一个提交结果对象。

[easy-fs/src/durable/transactions.rs · 第 31～53 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/easy-fs/src/durable/transactions.rs#L31-L53)

```rust
impl Changes {
    fn snapshot(group: &WriteGroup, for_write: bool) -> Self {
        Self {
            epoch: group.epoch,
            prior: for_write.then(|| Arc::clone(&group.pending)),
            observed: RefCell::new(BTreeSet::new()),
            writes: Overlay::new(),
        }
    }

    fn still_current(&self, pending: &Overlay) -> bool {
        let prior = self.prior.as_ref().unwrap();
        self.observed
            .borrow()
            .iter()
            .chain(self.writes.keys())
            .all(|id| match (prior.get(id), pending.get(id)) {
                (None, None) => true,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            })
    }
}
```

准备过程中，prior 指向取得快照时已有的组内修改，observed 保存本次操作读过的块号，writes 保存本次写入的新块。合并前需要核对读集和写集。即使两个线程写入的文件不同，也可能共同修改同一分配位图。

检查版本发生变化时，线程重新取得快照并准备。若合并后目标块数超过日志容量，先完成已有事务组，再重试当前请求。第一个加入组的写者提供一次调度机会，其他写者可在提交开始前加入。最终由取得提交权的线程执行日志提交，组内其他写者读取同一个结果。

### 5.5 文件系统性能与可靠性测试

#### 5.5.1 缓存命中与实际设备访问

使用相同的 576 次读取请求，交替访问热点数据和冷数据。两种缓存策略下的块读取计数取自 QEMU 中的设备访问记录，统计范围包括数据块和索引节点所在盘块。

![图 5-3　相同访问序列下实际读取的设备块数（块）](assets/lrureads.svg)

*图 5-3　相同访问序列下实际读取的设备块数（块）*

LRU 减少了 80 次热点数据块读取和 20 次索引节点块读取，总数从 180 降至 80，降幅为 55.6%。另一个主机模拟盘测试共进行 36 次缓存访问，FIFO 命中率为 50.00%，LRU 命中率为 55.56%。两项测试使用不同访问序列，不能用主机命中率反推来宾设备读取次数。

#### 5.5.2 顺序预读与写入合并

ReadAhead 为每个打开文件保存上次读取的结束位置。当一次读取跨入新块，或连续两次读取恰好衔接至新块边界时，内核尝试经正常索引与缓存路径预取下一块。

**表 5-2　选做扩展的对照测量**

| 工作负载 | 基础方式 | 启用扩展 |
| --- | --- | --- |
| 顺序读取 | 1.486 MiB/s | 1.415 MiB/s |
| 多笔事务写入 | 139.86 次/秒 | 195.29 次/秒 |

预读在当前线程中同步执行。本轮额外读取没有带来吞吐提升。合并事务则使多笔修改共享一轮日志提交，减少了每笔写入分摊的持久化操作。

#### 5.5.3 日志成本与故障注入

固定更新两个不同的目标块，分别记录直接写入和启用日志时的块写入次数、刷盘次数及写入窗口耗时。直接写入只需写两个目标块并刷盘。预写日志还要保存两个日志块、写入提交头并最终清空提交头。

**表 5-3　两个目标块的更新成本**

| 实现方式 | 块写入次数 | 刷盘次数 | 耗时中位数 |
| --- | --- | --- | --- |
| 直接写入 | 2 | 1 | 5.887 ms |
| 预写日志 | 6 | 4 | 9.984 ms |

故障注入在主机模拟块设备上进行。模拟设备将已收到的写入与已持久化的状态分开保存，在每次 flush 生效之前和之后分别中断执行。重新挂载文件系统后，同时读取两个目标块，检查它们是否属于同一个版本。

**表 5-4　八个断电位置的恢复结果**

| 中断所在阶段 | 本次刷盘生效前 | 本次刷盘生效后 |
| --- | --- | --- |
| 日志数据 | 两个目标均为旧版 | 两个目标均为旧版 |
| 提交头 | 两个目标均为旧版 | 两个目标均为新版 |
| 目标块 | 两个目标均为新版 | 两个目标均为新版 |
| 清除提交头 | 两个目标均为新版 | 两个目标均为新版 |

八个位置均未观察到新旧版本混用。第二次刷盘是这组模拟条件下的版本分界。若实际设备不能按约定执行刷盘，或提交头所在扇区发生部分写入，则需要进一步的故障检测机制。

## 第 6 章 块设备与中断驱动

### 6.1 块设备请求的数据结构

文件系统通过同步接口等待本次操作结束，设备内部可以同时处理多项已发布请求。为使一个调用能够等待多个设备结果，内核将单项请求的存储空间与整个调用的完成状态分开管理。

[os/src/disk.rs · 第 48～69 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/disk.rs#L48-L69)

```rust
struct Completion {
    read_id: Option<u32>,
    remaining: usize,
    error: Option<IoError>,
    data: Block,
    waiter: WaitQueue,
}

type Request = (Box<BlockRequest>, Arc<UPSafeCell<Completion>>);

struct Driver {
    block: VirtIOBlk<'static, KernelHal>,
    in_flight: BTreeMap<u16, Request>,
    pending: VecDeque<Request>,
    reads: BTreeMap<u32, Arc<UPSafeCell<Completion>>>,
    use_interrupts: bool,
}

pub(crate) struct Disk {
    irq: u32,
    driver: UPSafeCell<Driver>,
}
```

pending 按接收顺序保存尚未提交给设备的请求。in_flight 保存已经发布但尚未回收的请求，用设备返回的描述符链头编号 token 作为键。reads 以盘块号为键，登记可以由多个读者共同等待的读请求。

Box 保证请求对象移动于不同容器之间时，其实际存储位置稳定。设备需要访问的请求头、数据和响应状态在请求完成之前不能释放。完成对象通过 Arc 在提交线程、驱动和其他等待线程之间共享。

同一批写入中的每个请求持有相同的完成对象，remaining 记录尚未结束的项数。读请求则通过 data 保存返回的盘块内容，避免多个等待读者分别访问已释放的设备缓冲区。

### 6.2 请求发布与中断完成

驱动通过 publish 将描述符链加入可用环，并记录 token。设备完成后把相应编号写入已用环。内核通过 PLIC 取得外部中断源编号，调用对应块设备的完成处理函数，最后向 PLIC 写回中断源编号。

![图 6-1　设备发布与中断完成](assets/irq.svg)

*图 6-1　设备发布与中断完成*

[os/src/disk.rs · 第 280～291 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/disk.rs#L280-L291)

```rust
pub(crate) fn service_interrupt() {
    let id = unsafe { read_volatile(PLIC_CLAIM) };
    if id == 0 {
        return;
    }
    if let Some(disk) = DISK.as_ref().filter(|disk| disk.irq == id) {
        disk.complete();
    }
    unsafe {
        write_volatile(PLIC_CLAIM, id);
    }
}
```

token 标识队列中的具体请求，PLIC 返回的编号标识产生中断的设备。一次外部中断可能对应多项完成请求，驱动需循环读取已用环。一次通知也可以发布多个请求，因此提交次数、通知次数和中断次数需要分别统计。

当处理机没有就绪线程时，调度循环仍须响应外部中断。否则，所有线程都因设备访问而睡眠时，已经完成的请求就得不到处理。调度器在空闲栈等待中断，并在恢复调度前处理到期事件。

#### 6.2.1 描述符不足时的排队

VirtIO 请求使用描述符描述设备可读或可写的内存区域。普通写请求包括请求头、数据和响应状态，共需 3 个描述符。队列共提供 16 个描述符，因此空队列最多同时容纳 5 个这样的请求。

[os/src/disk.rs · 第 233～264 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/disk.rs#L233-L264)

```rust
fn pump(&mut self) {
    let each = option_env!("UTCORE_IO_MODE") == Some("B");
    let mut published = 0;
    while let Some((request, _)) = self.pending.front() {
        let free = self.block.available_descriptors();
        if free < request.descriptors() {
            debug!(
                "[virtio] descriptor wait free={} pending={}",
                free,
                self.pending.len()
            );
            break;
        }
        let (mut request, completion) = self.pending.pop_front().unwrap();
        match unsafe { self.block.publish(&mut request) } {
            Ok(token) => {
                self.in_flight.insert(token, (request, completion));
                published += 1;
                if each {
                    self.block.notify();
                    debug!("[virtio] notify requests=1");
                }
            }
            Err(_) => self.finish(&completion, Err(IoError::Device)),
        }
    }
    // 任何已发布项必须在调用者阻塞之前得到设备通知。
    if !each && published != 0 {
        self.block.notify();
        debug!("[virtio] notify requests={}", published);
    }
}
```

驱动检查队首请求所需的描述符数。若当前资源不足，队首继续保留在 pending 中，驱动结束本轮发布。此前已成功发布的请求仍需通知设备。若先等待资源再通知，设备可能根本没有开始处理这批请求。

完成中断回收描述符后，再次调用 pump() 继续发布。与唤醒全部资源等待者并重新竞争的方式相比，请求顺序由待提交队列维护，内核可以直接利用刚归还的描述符。

#### 6.2.2 批量写入与通知合并

文件系统的一次事务由若干有先后关系的提交阶段组成。日志数据对应多个独立盘块，能够使用 write_blocks() 一次交给设备层。提交头必须在此前的日志内容已经持久化后才能写入，因此不同阶段之间不能任意合并。

![图 6-2　描述符分配及两次通知](assets/batch.svg)

*图 6-2　描述符分配及两次通知*

一次实际事件记录中，第 73～77 号事件连续发布 5 个写请求。此时仅余 1 个描述符，第 78 号事件记录资源不足，随后第 79 号事件通知设备。第 91～94 号事件发布剩余 4 项，第 95 号事件再次通知设备。

[os/src/disk.rs · 第 311～326 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/disk.rs#L311-L326)

```rust
fn write_blocks(&self, blocks: &[(u32, Block)]) -> Result<(), IoError> {
    if blocks.is_empty() {
        return Ok(());
    }
    let interrupts = self.driver.exclusive_access().use_interrupts;
    if !interrupts || option_env!("UTCORE_IO_MODE") == Some("A") {
        for (id, block) in blocks {
            self.write_block(*id, block)?;
        }
        return Ok(());
    }
    let requests = blocks
        .iter()
        .map(|(id, block)| Box::new(BlockRequest::write(*id, *block)));
    self.submit(requests, blocks.len(), None).map(|_| ())
}
```

批量大小由请求所需的描述符数和当前可用资源共同决定。图中的 5 项和 4 项来自该轮运行。若发生并发请求或较早的完成中断，单次发布的项数可能变化。验收时同时核对发布记录、设备通知和每个目标块最终写入的内容。

### 6.3 同块并发读取合并

多个线程可能在相近时刻访问同一未缓存盘块。第一个读请求已经发往设备，但数据尚未写入缓存，后续读取仍可能发生缓存未命中。驱动利用 reads 表登记正在读取的盘块，将这些读取合并到同一完成对象上。

[os/src/disk.rs · 第 130～145 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/disk.rs#L130-L145)

```rust
let mut driver = self.driver.exclusive_access();
let completion = if let Some(existing) = read_id.filter(|_| option_env!("UTCORE_IO_COALESCE") != Some("0")).and_then(|id| driver.reads.get(&id)) {
    debug!("[virtio] coalesced block={}", read_id.unwrap());
    Arc::clone(existing)
} else {
    let state = Completion {
        read_id,
        remaining: count,
        error: None,
        data: [0; 512],
        waiter: WaitQueue::new(),
    };
    let completion = Arc::new(unsafe { UPSafeCell::new(state) });
    if let Some(id) = read_id {
        driver.reads.insert(id, Arc::clone(&completion));
    }
```

首个读者创建 Completion，并将待完成项数设为 1。后续读者发现登记项后只取得同一对象的引用。无论有多少等待线程，设备实际承担的读取请求仍只有一项。

[os/src/disk.rs · 第 166～179 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/disk.rs#L166-L179)

```rust
loop {
    let mut state = completion.exclusive_access();
    if state.remaining == 0 {
        return if let Some(err) = state.error {
            Err(err)
        } else {
            Ok(state.data)
        };
    }
    state.waiter.register(0);
    drop(state);
    block_current_and_run_next();

}
```

完成对象同时表达结果和等待条件。若中断在调用者登记等待之前已经结束，线程可以直接取得结果。若尚未完成，线程先登记再阻塞，恢复运行后重新检查 remaining。读失败也必须通知全部等待者，避免只有第一个调用者能够返回。

#### 6.3.1 写后读一致性

假设盘块 7 中原先保存数值 17，写者将其改为 34。若写请求进入队列时已有读请求，驱动必须解除旧读登记。否则，写入后发起的读操作可能错误地复用写入前的旧结果。

![图 6-3　写入前后重叠的两个读请求](assets/race.svg)

*图 6-3　写入前后重叠的两个读请求*

仅在写入排队时解除登记仍然不够。读者 A 可在写请求入队后、写完成前新建读请求 R1。由于设备完成顺序可能变化，R1 的结果不一定包含写入后的新值。写完成时必须再次移除该盘块的读登记。

[os/src/disk.rs · 第 182～193 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/disk.rs#L182-L193)

```rust
fn complete(&self) {
    let mut driver = self.driver.exclusive_access();
    driver.block.ack_interrupt();
    while let Ok(token) = driver.block.pop_used() {
        let (request, completion) = driver
            .in_flight
            .remove(&token)
            .expect("unknown descriptor token");
        // 与写入重叠的读也可能取得旧值，写完成后的读者须重新读取。
        if let Some(id) = request.write_sector() {
            driver.reads.remove(&id);
        }
```

写完成后，读者 B 为同一盘块建立新请求 R2。若 R1 随后才完成，不能仅按块号删除登记，否则会把 R2 一并删除。完成路径使用 Arc::ptr_eq 核对当前登记的对象身份，再决定是否移除。撤销登记只影响后续合并，原有等待者仍持有自己的完成对象。

#### 6.3.2 批次中的部分失败

一个批次可以同时包含已成功完成、已交付设备以及仍在排队的请求。若其中一项失败，驱动既不能将整批立即视作成功，也不能直接释放设备仍然使用的请求内存。

[os/src/disk.rs · 第 208～231 行](https://github.com/Snowed-night/AhaCore/blob/02509c1/os/src/disk.rs#L208-L231)

```rust
fn finish(&mut self, completion: &Arc<UPSafeCell<Completion>>, result: Result<Block, IoError>) {
    let mut state = completion.exclusive_access();
    state.remaining -= 1;
    match result {
        Ok(data) => state.data = data,
        Err(err) if state.error.is_none() => {
            state.error = Some(err);
            let before = self.pending.len();
            self.pending
                .retain(|(_, item)| !Arc::ptr_eq(item, completion));
            state.remaining -= before - self.pending.len();
        }
        Err(_) => {}
    }
    if state.remaining == 0 {
        // 较早的读完成时，同一块可能已经有新的读请求。
        if let Some(id) = state.read_id {
            if self.reads.get(&id).is_some_and(|entry| Arc::ptr_eq(entry, completion)) {
                self.reads.remove(&id);
            }
        }
        state.waiter.wake_all();
    }
}
```

假定 9 项写入中已发布 5 项，剩余 4 项仍在等待。若首个完成的请求返回错误，remaining 先由 9 减为 8。随后删除同一批次未发布的 4 项，待完成数变为 4。其余 4 项仍须等设备返回后逐项回收。

当 remaining 降至零，驱动返回所记录的首个错误。已经成功写入的块不会因同批其他请求失败而自动撤销。文件系统根据错误所处的日志阶段决定是否需要恢复，驱动仅负责收齐完成状态并维护资源生命周期。

### 6.4 设备 I/O 性能测试

#### 6.4.1 同块并发读取

测试使不同线程分别打开文件，读取同一未缓存的数据块。固定设备提交模式，对比开启与关闭同块合并时的设备读请求数和全部读者完成读取所需的时间。

![图 6-4　同一冷块的并发读取总耗时（ms）](assets/readtime.svg)

*图 6-4　同一冷块的并发读取总耗时（ms）*

**表 6-1　目标块的设备读请求数**

| 读者数量 | 关闭合并 | 开启合并 | 减少比例 |
| --- | --- | --- | --- |
| 1 | 1 次 | 1 次 | 0% |
| 2 | 2 次 | 1 次 | 50% |
| 4 | 4 次 | 1 次 | 75% |

4 个读者并发运行时，设备请求由 4 次减少到 1 次，所有线程完成读取的耗时中位数由 2.568 ms 降至 2.505 ms。两组时间的四分位区间有重叠。该测量能够确认重复设备请求减少，端到端时间还受到线程调度和完成通知的影响。

#### 6.4.2 请求并发度与宿主运行条件

模式 A 逐块提交并等待完成，模式 B 允许多个请求同时在途但逐项通知，模式 C 在相同资源上限下合并设备通知。A 与 B 比较请求并发度，B 与 C 比较通知方式。

**表 6-2　32 KiB 写入负载的设备交互**

| 提交方式 | 通知次数 | 写入耗时 |
| --- | --- | --- |
| A 逐块等待 | 257 | 59.94 ms |
| B 逐项通知 | 257 | 73.62 ms |
| C 合并通知 | 145 | 99.07 ms |

在另一组混合负载中，模式 A 的峰值在途数为 1，模式 B 和 C 均为 5。在表中的写入负载下，合并通知减少了 112 次设备交互，本轮写入时间却有所增加。为检验宿主调度条件的影响，另用相同的三份测试内核与空盘进行 128 KiB 复核。

![图 6-5　128 KiB 写入窗口的耗时（ms）](assets/iotime.svg)

*图 6-5　128 KiB 写入窗口的耗时（ms）*

QEMU 来宾始终只有一个虚拟 CPU。宿主仅允许逻辑 CPU 6 时，A 的耗时最短；放宽至逻辑 CPU 6 和 8 时，C 的耗时最短。该结果说明不同宿主执行条件下三种模式的耗时排序会发生变化。

## 第 7 章 实验教学与评测平台

### 7.1 平台总体设计

AhaCore 将实验环境、实验指导和自动评测结合起来。每项实验由起始工程、参考实现、实验指导书、用户程序、评测脚本和评分配置组成。网页提供实验资料及提交入口，完整评测包支持在 Linux 或 WSL 中独立构建、运行和调试。

<p align="center"><img src="assets/portal.png" width="920" alt="图 7-1　AhaCore 实验工作台"></p>

*图 7-1　AhaCore 实验工作台*

工作台左侧按实验显示已核验进度，右侧给出当前实验的起始代码、最高功能分、性能榜得分和提交次数。实验标识与界面序号分别管理。平台使用 proc、mm、ipc、fs、io 识别五个实验，下载包和题目分支统一使用 lab1 至 lab5。

[AhaCore在线实验工作台](https://seclog.91666.icu:60000/?lab=proc)

**实验之间的继承关系**

以进程通信实验为例，其起始内核已经具有写时复制和页面置换能力。引入进程与线程控制块后，基础程序能够调度线程并通过管道交换数据。学生的改动集中在等待、传输和共享映射。评测除本章新增用例外，还检查已有的调度与内存隔离机制。

#### 7.1.1 评测程序与配置

评测包内的 UTtests/lab.json 记录实验标识、必需文件、可选文件、评分入口、测试权重和性能计分区间。评测脚本负责启动内核、运行工作负载并提取输出。评分模型按用例编号汇总状态和分值，界面据此展示判分明细。

![图 7-2　教学平台与评测执行流程](assets/judge.svg)

*图 7-2　教学平台与评测执行流程*

**表 7-1　各实验的测试项组成**

| 实验 | 必做功能 | 选做功能 | 性能采集 | 性能指标 |
| --- | --- | --- | --- | --- |
| 进程管理 | 13 | 0 | 3 | 5 |
| 内存管理 | 19 | 0 | 1 | 5 |
| 进程通信 | 14 | 0 | 5 | 5 |
| 文件系统 | 14 | 3 | 5 | 5 |
| 设备 I/O | 12 | 0 | 5 | 5 |

五个实验共有 94 条结果记录。其中 72 条必做、3 条选做，另外 19 条负责采集性能数据。一次性能采集可以提供多个指标。例如内存管理的同一套负载同时记录页面分配、复制和换入数据。

### 7.2 本地自测与分层提示

完整评测包内置用户程序、内核代码、固件和判分器。运行 make judge 时，评测机在独立的工作目录中构建被测版本。指定用例或关卡时只执行相应测试，完整评测才会更新 local_grade.json。

**表 7-2　以内存管理为例的本地操作**

| 命令或参数 | 运行行为 |
| --- | --- |
| make judge | 运行全部功能回归和性能采集 |
| --only MM_STAGE2 | 在 JUDGE_ARGS 中限定为写时复制测试 |
| --only MM_STAGE4.K4B | 单独检查 Clock 的第二次机会规则 |
| make judge-watch | 监听允许修改的源文件，根据改动选择相关测试 |
| make pack | 重新完整评测并生成 submit_mm.zip |

**失败用例的定位**

以 Clock 测试 K4B 为例，页面成功换出并不说明算法正确。FIFO 也可以腾出同样多的页帧。测试让部分页面在进入候选队列后再次被访问，再检查访问位的清除情况和热点页的换入次数。

第一级提示指出需要满足的置换规则，第二级提示定位清除访问位与移动队首的条件，第三级提示进一步说明需要跟踪的状态。监听模式下，在被测源文件中写入 //?2 K4B 并保存即可查看对应提示。

**成绩与源码的对应关系**

打包器按文件清单提取 Rust 源码，计算源码摘要和判分器版本摘要，再对成绩记录计算摘要。构建过程中若源文件发生变化，本轮结果不能继续用于打包。摘要用于核对提交内容和版本，实际功能与性能仍需由服务器独立执行验证。

#### 7.2.1 用例设计与错误定位

Clock 实验的第四关由四项测试组成。若只观察程序退出码，学生即使使用 FIFO，也可能读回全部写入的数据。为此，测试程序将数据正确性、置换次序、换出页继承和资源释放分别验证。

**表 7-3　Clock 页面置换测试项**

| 用例 | 分值 | 检查内容 | 演示记录 |
| --- | --- | --- | --- |
| K4A | 8 | 64 页阈值与换出、换入 | 通过 |
| K4B | 10 | 访问位与第二次机会 | 未通过 |
| K4C | 8 | 换出页的继承及数据隔离 | 通过 |
| K4D | 6 | 解除映射后回收页帧与交换槽 | 通过 |

表中的结果来自本地评测演示。其余三项通过，表明换页路径能够保存和恢复数据，并能完成继承与回收。K4B 未通过，说明本次访问序列下的候选页选择没有满足第二次机会规则。该记录不足以直接认定某一行代码有误。

**从测试结果回到实现**

程序先构造超过驻留阈值的匿名区间，重新读取热点页，再引入新的页面。内核记录清除访问位的次数和热点页的额外换入次数。若热点页刚被访问便遭换出，应检查编译选项、候选页轮转以及清除访问位的操作是否保留了其他权限位。

定位过程中可单独运行 MM_STAGE4.K4B，并保留同一访问序列作为回归输入。修复后再执行完整测试，确认未影响已有的写时复制与共享零页。局部测试结果仅用于定位，打包时重新全量验证。

### 7.3 在线复评与成绩管理

平台采用 FastAPI 提供课程、提交、排行与报告接口，使用 SQLite 保存提交记录和核验状态。评测工作进程按照队列次序取得作业，在隔离环境中将学生提交的源码覆盖到课程起始工程，运行指定镜像中的测试程序。

![图 7-3　提交、核验与成绩表更新](assets/progress.svg)

*图 7-3　提交、核验与成绩表更新*

首次提交、可能提高已核验功能最高分的提交、符合榜单或抽查条件的提交以及只含源码的压缩包进入复评队列。复评时逐项比较必做项状态与得分。若本地已通过的必做项在线失败，或功能分差达到判定阈值，平台保留差异记录并将其标记为复评不符。

排队中的本地满分可以在提交详情中查看，课程进度和榜单仍取已核验成绩。人工复评开始时保留原有有效排名，完成后在同一数据库事务内更新核验结果、功能榜与性能榜。功能最高分和性能最高分可来自不同提交。

**回归验证**

在隔离数据库中同时提交五份本地满分的参考答案，复评开始前课程累计分为 0。依次回放实际镜像的复评结果后，总分增加到 500。对内存管理再次发起复评时，原有总分保持不变。该测试检查状态转换和数据可见性，不用于比较处理机性能。

#### 7.3.1 功能评价与独立性能排行

每个实验的必做功能满分为 100 分。文件系统的三项选做合计 20 分，计入后功能分仍以 100 分为上限。性能榜要求必做项达到满分、性能采集有效且测量基线一致，避免由选做加分掩盖必做机制的缺失。

<p align="center"><img src="assets/scores.png" width="920" alt="图 7-4　进程管理实验的独立性能榜"></p>

*图 7-4　进程管理实验的独立性能榜*

每个实验选取五项性能指标，各占 20 分。设实测值为 x，线性区间的下限和上限分别为 L 与 H，函数 clamp 将计算结果限制在 0 至 1。吞吐量等数值越高越好的指标按正向公式计算，时延等数值越低越好的指标按反向公式计算。

**表 7-4　性能指标的线性折算**

| 指标方向 | 单项得分 | 满分条件 |
| --- | --- | --- |
| 越高越好 | 20 × clamp((x − L) / (H − L)) | x ≥ H |
| 越低越好 | 20 × clamp((H − x) / (H − L)) | x ≤ L |

图中第一名的提交的切换次数比约为 0.6782，区间为 0.35 至 1.15，按反向公式得到约 11.8 分，平台显示 11.79 分。五项得分 18.88、11.79、9.87、20.00 和 14.62 相加，得到 75.16 分。运行读数、单项得分与性能总分在界面上分别显示。

### 7.4 学情画像

学情画像将进程调度、内存管理、进程通信、文件系统与设备 I/O 分别作为一个能力维度。对于每个维度，平台从已核验的功能成绩和有效性能记录中提取证据，保留相应提交编号，便于回溯到具体用例。

<p align="center"><img src="assets/portrait.png" width="920" alt="图 7-5　五项实验的学情画像与复盘入口"></p>

*图 7-5　五项实验的学情画像与复盘入口*

若某项实验同时具备功能分 F 与性能分 P，该维度按 0.7F ＋ 0.3P 计算。若只有功能成绩，则使用功能分。没有有效记录的维度暂不参与平均。综合能力分为有效维度的算术平均值。

示例中，进程管理的功能分为 100，性能分为 75.16，折算后为 92.55。其余四个维度为 90、10、15 和 52，平均得到 51.91。该分值用于描述学习情况，不改变课程总分或独立性能榜。

下方复盘区域列出未通过的测试项和得分偏低的性能指标。用户可根据指标名称、实测值和目标区间定位需要进一步检查的模块。

### 7.5 智能助教与实验报告

<p align="center"><img src="assets/aha.png" width="135" alt="图 7-6　实验助手「阿哈」标识"></p>

*图 7-6　实验助手「阿哈」标识*

在实验指导书中选中文字后，学生可以把选中的原文与当前章节一并作为提问背景。在提交详情页发起提问时，平台还可关联本人提交的测试结果、相关源码差异和用例提示。不同入口使用同一套课程知识与实验标识。

![图 7-7　实验助手的上下文组织与答疑流程](assets/assistant.svg)

*图 7-7　实验助手的上下文组织与答疑流程*

例如，用户引用 Clock 的访问位说明并追问某次换出结果，助手可根据章节与 K4B 的检查条件，引导其比较扫描前后的访问位、队列顺序和换入次数。提示内容服务于定位问题，功能分和性能分均由独立判分程序计算。

**实验报告**

报告首页列出核验状态、功能结果和性能测量，附录给出各功能项的结果。生成 Word 报告时，系统依据评测结果、核验状态、评语和模板版本判断已有报告能否复用。生成过程中若状态变化，旧报告不再发布。自动分析不可用时保留原始实测表格与用例明细。

#### 7.5.1 上下文选择与结果追溯

同一问题可能出现在指导书、成绩详情、排行榜或学情画像中。指导书需要定位当前章节，成绩详情需要关联具体的失败项，排行榜需要解释同一项测量在不同实现之间的差异。因此，平台将实验标识、页面类型、引用内容与提交编号作为上下文选择条件。

**表 7-5　不同入口的上下文与反馈内容**

| 入口 | 主要依据 | 反馈内容 |
| --- | --- | --- |
| 在线指导书 | 选中文本、章节标题 | 解释术语、触发条件与相邻代码的作用 |
| 本人提交 | 失败编号、原因和代码差异 | 指出需要核对的状态与最小验证步骤 |
| 性能排行 | 实测值、优化方向、计分区间 | 解释分值并提供控制变量的对照建议 |
| 学情画像 | 薄弱模块、低分指标 | 定位相关实验与应复查的用例 |

**源码上下文**

助手先核对提交记录是否属于当前用户，再比较本次源码与对应实验起始包。输入材料按相关文件、用例标识和关键词组织。历史消息用于承接后续提问，不能代替当前提交中的实测数据。

**答疑与评测的边界**

在性能问题中，助手需要同时区分指标的原始读数、计分区间、优化方向与折算得分。以第 7.3.1 节的切换次数比为例，原始比值用于说明运行行为，折算分值只用于比较该指标在给定计分区间内的位置。报告中的测量表和性能图直接从评测数据生成，自动分析只用于补充正文。核验状态、榜单和成绩仍以评测记录为准。

## 第 8 章 系统测试与总结

### 8.1 测试环境与方法

内核功能测试首先对各实验起点和参考实现运行相同的用例，通过调度事件、映射状态、管道传输结果和设备计数检查关键机制。性能测试进一步固定工作负载，改变待比较的实现。跨内核测试则使用相同的测试逻辑，分别适配各教学内核的调用约定。

**表 8-1　单内核算法对照的测试条件**

| 项目 | 配置与方法 |
| --- | --- |
| 主机 | AMD Ryzen 9 7945HX，WSL2 Ubuntu |
| 虚拟平台 | QEMU virt 8.2.2，TCG，单个 RV64 虚拟 CPU |
| 构建环境 | Rust nightly-2024-05-02，RustSBI |
| 统计方法 | 各组 10 轮，使用中位数和第 25、第 75 百分位 |
| 控制条件 | 同组固定程序、CPU 绑定范围与输入，轮换执行顺序 |

**表 8-2　五个实验的起始工程与参考实现**

| 实验 | 起始功能分 | 参考功能分 | 本轮参考性能分 |
| --- | --- | --- | --- |
| 进程管理 | 36 | 100 | 74.49 |
| 内存管理 | 16 | 100 | 74.88 |
| 进程通信 | 10 | 100 | 69.21 |
| 文件系统 | 15 | 100 | 65.90 |
| 设备 I/O | 52 | 100 | 77.03 |

起始分取各完整包的功能测试，参考成绩取隔离评测记录，内存管理取最近一次人工复评结果。性能分由该次提交的五个指标折算，前文的十轮对照用于研究算法变化。两组数据的负载和统计方法分别保留。

### 8.2 跨内核性能对比

横向对照采用 AhaCore 教学内核、rCore 第五章与第九章内核以及 xv6-riscv。每种配置独立冷启动 10 次，内存设置为 128 MiB。测试程序读取来宾时钟，排除引导与串口打印时间。不同内核保留自身的调度策略和系统调用实现。

**表 8-3　进程创建与回收及管道传输**

| 内核 | 4 MiB 不改写 | 1 MiB 改写一半 | 管道吞吐量 |
| --- | --- | --- | --- |
| AhaCore | 1.087 ms | 1.995 ms | 44.55 MiB/s |
| rCore ch5 | 3.933 ms | 0.810 ms | 未参测 |
| rCore ch9 | 4.323 ms | 0.941 ms | 9.53 MiB/s |
| xv6-riscv | 19.467 ms | 5.400 ms | 1.06 MiB/s |

**进程创建与写入比例**

父进程预写 4 MiB 数据，子进程创建后直接退出。此时 AhaCore 可以共享大部分用户数据页。改用预写 1 MiB、子进程改写一半页面的负载后，AhaCore 耗时超过两个 rCore 版本。两组负载同时改变了数据规模和写入比例，因此另需利用固定规模的组内对照判断写时复制的成本。

在固定 1 MiB、采用相同调度策略的对照中，子进程不改写时，立即复制与 COW 的耗时分别为 1.086 和 0.364 ms；子进程写满数据区时，分别为 0.933 和 3.691 ms。后者承担了逐页触发异常并建立副本的额外开销。

**管道容量与吞吐量**

管道单次请求为 4 KiB，校验总量为 256 KiB。将 rCore ch9 的容量从 32 B 增至 512 B 后，吞吐量由 9.53 提高至 28.61 MiB/s。同为 512 B 时，AhaCore 的吞吐量约为其 1.56 倍。该对照排除了容量差异，仍包含调度和复制实现等多项差异。

### 8.3 设计迭代与问题分析

#### 8.3.1 内存分配与进程创建的边界

早期版本把写时复制与调度放在同一个实验中。引入匿名区间和交换槽后，创建进程时需要分别处理尚未建立页表项的区间、只读页、共享零页、私有驻留页和已经换出的页面。若仅遍历当前有效的叶页表项，将遗漏未访问区间和换出页。

五实验版本把写时复制移入内存管理实验。地址空间统一负责继承映射和页帧引用，进程模块只处理子进程资源、返回值和父子关系。后续的共享内存实验可以直接使用映射属性区分共享页与私有页。

#### 8.3.2 文件系统与设备层的职责划分

在每次单块写入后立即等待完成，即使设备支持多请求并发，单个写者也很难产生稳定的批量负载。为此，文件系统把同一日志阶段的独立目标块组织成一批，驱动依据描述符余量分次发布。通过保留默认逐块实现，可以在日志流程不变时分别比较三种设备提交策略。

#### 8.3.3 事件计数与应用耗时

减少无效调度、减少页帧复制和减少设备通知都可以在内核中直接计数。应用完成时间还包含调度等待、异常处理与设备排队。测试同时保存机制计数和实际耗时，并对影响较大的宿主绑定范围做复核。由此可分别判断预期机制是否生效，以及该机制在特定负载下是否产生可测量的收益。

#### 8.3.4 兼容性验证的范围

面向国赛 RV64 测例的 Linux ABI 适配在独立分支完成。该分支额外提供用户程序装载和系统调用兼容能力。其本地分批判分结果与课程功能分、独立性能分分别记录，教学内核的设计与测试以五个实验分支为准。

### 8.4 工作总结与后续设计

本项目在同一套 RISC-V 教学内核上实现了调度、虚拟内存、进程间通信、文件系统与设备管理五个实验。各实验共用内核资源管理和事件采集机制，具有独立的起始版本、参考版本和验证条件。教学平台将源码修改、测试项、性能读数与提交记录关联起来。

**表 8-4　后续设计方向**

| 模块 | 当前限制 | 后续设计 |
| --- | --- | --- |
| 进程调度 | 各层配额与提升周期预先确定 | 依据就绪队列长度和等待时间调整调度参数，比较响应时间与切换成本 |
| 内存管理 | 各进程使用相同的驻留阈值 | 依据近期工作集和缺页频率调整进程的驻留预算 |
| 进程通信 | 共享页读写顺序由应用维护 | 在共享内存中组织有边界的消息队列，记录长度、发送者与提交状态 |
| 文件系统 | 同步预读的额外访问可能占用当前线程时间 | 按顺序访问的连续程度控制预读窗口，统计预读命中和无效读盘 |
| 设备 I/O | 大批写入可能延长小读请求的等待时间 | 在保留刷盘顺序和同块依赖的前提下，为读请求预留描述符并限制最长等待时间 |

功能扩展仍以可重复的实验为基础。以动态驻留预算为例，两进程分别访问 96 页和 32 页的工作集。在物理页帧总量相同的条件下，先比较固定配额与动态配额的换入次数，再交换两进程的访问规模，观察配额重新分配所需的时间，以及原有热点页面被换出的比例。

### 8.5 版本与参考资料

本文的 Rust 代码段取自 AhaCore 完整教学内核的参考提交 02509c1。代码框左侧标注源文件行号，路径从仓库根目录起算。调度和内存在接入多线程后继续沿用前序实验的算法，文中以最终的线程级调度路径说明跨模块关系。

**表 8-5　算法复测所用版本**

| 参考分支 | 复测提交 | 对照配置 |
| --- | --- | --- |
| lab1_answer | 5d809c2 | RR、Stride、MLFQ |
| lab2_answer | e8cf593 | 立即复制、COW、FIFO、Clock |
| lab3_answer | 8de6359 | 轮询与阻塞、管道与共享内存 |
| lab4_answer | 3be0cc1 | FIFO、LRU、日志与扩展 |
| lab5_answer | 687f27f | 设备模式 A、B、C 及读合并 |

跨内核测试采用另一组冻结版本，其中教学内核为 a65837e。平台交互与学情画像依据实验教学平台版本 b3e9fcb。工作台、排行榜和画像均为演示环境的界面记录，来自不同操作阶段。

**参考资料**

[1] LearningOS，rCore-Tutorial-Guide，第五至第九章。开发基线 1480adc，用户程序子模块 a059366。

[2] rCore-Tutorial-Book-v3。参考页表切换、线程同步、文件系统与设备中断的实现。

[3] Arpaci-Dusseau，Operating Systems: Three Easy Pieces。参考多级反馈队列、虚拟内存和文件系统一致性章节。

[4] rcore-os，virtio-drivers，版本 4ee80e5。参考块设备队列、描述符与完成通知。

[5] MIT，xv6-riscv，版本 fa2ddcb。作为教学内核横向测试的对照实现。

[内核实验逐轮数据与复测条件](https://github.com/Snowed-night/AhaCore/tree/main/docs/内核测试/lab-benchmarks)

[跨内核对照报告与复现材料](https://github.com/Snowed-night/AhaCore/tree/main/docs/内核测试/benchmarks)


[实验设计记录](../实验设计记录/README.md) · [实验指导书](../实验指导书/README.md) · [实验评测机](../实验评测机/README.md) · [性能实测](../内核测试/lab-benchmarks/README.md) · [上游来源](../核心工作与上游来源/README.md)
