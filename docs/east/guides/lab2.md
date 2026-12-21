# 内存管理：请求分页、写时复制与页面置换实验

**“进程申请了 1 024 页，只写了其中一页，要给它分配多少个物理块？”**

## 一、实验简介

本实验在 AhaCore 中实现惰性分配、写时复制（COW）、共享零页和时钟（Clock）页面置换，沿用 Lab1 的多级反馈队列调度。

- **目标**　按需分配物理页帧，减少创建子进程时的复制开销，内存不足时能换出页面并恢复原有数据
- **前置**　分页存储管理、页表与快表（TLB）、异常处理、`fork()` 与 `Arc`
- **验收**　检查按需建页和父子内存隔离，记录匿名页的驻留情况，比较 FIFO 与 Clock 的换入次数

## 二、请求分页、写时复制与页面置换

原来的 `mmap()` 申请 1 024 页，就立即分配 4 MiB 的物理内存。若进程只用其中一页，可以先登记虚拟地址范围，等访问时再建立映射。

### 核心规则

**分页与缺页处理**

- **地址变换**　虚拟地址分为页号和页内位移。页表把页号换成物理块号，页内位移保持不变。本实验的页长为 4 KiB，Sv39 用虚页号的三段索引逐级查表。
- **处理缺页**　无有效映射时，核对地址和权限后按需建页或从交换盘换入；已有有效映射但写入触发写保护时，区分写时复制与非法写入。更新页表后，重新执行原指令。

**本实验的共享方式**

- **写时复制**　`fork()` 后父子各用一张页表，先共用私有页帧。原来可写的私有页加写保护并标记 `COW`。写入时，仍有其他引用就复制，否则恢复本映射的写权限。
- **共享零页**　首次读新匿名页时，可把多个虚页映射到同一个只读零页。首次写入可写区间时，为写入的虚页分配独立页帧。

**页面置换**

- **局部置换**　从当前进程的驻留页中选择淘汰页。FIFO 优先淘汰最早调入的页。
- **时钟置换（Clock）**　把驻留页组织成循环队列（代码里用 `VecDeque` 队首充当当前查询指针，跳过时出队再放回队尾）。遇到访问位 `A` 为 1 的页，就清零并继续查找；遇到 `A` 为 0 且可换出的页，便选中它，本实验不对脏页位 `D` 做区分，淘汰时统一写回交换槽。

### 例子

**例 1（父子进程写同一虚页）**　父进程在一个私有可写页中存入 `7`，随即调用 `fork()`。子进程把它改为 `9`。父进程再读这个位置，得到多少？若子进程随后退出，父进程再写一次，还需要复制吗？

![父进程写入 7，创建子进程后共享页框，子进程写入 9 后分离](../assets/01-cow.svg)

*图 1　父子进程访问同一虚拟地址。子进程写入后，两张页表分别指向物理块甲、乙。*

子进程写入前，两张页表都指向物理块甲。写入时，内核给子进程分配物理块乙，先复制整页，再让原写指令把乙中的 `7` 改成 `9`。父进程仍从甲中读到 **7**。此时甲只剩父进程引用，父进程再写时恢复写权限即可。

**例 2（刚访问过的页会被淘汰吗）**　把驻留页数简化为 3，按页号依次写入 0、1、2、3，再读 1、写 4、读 1。各页都可换出。最后一次读 1，哪种算法还要读盘？

![同一页面走向下 FIFO 淘汰页 1，Clock 给页 1 第二次机会并淘汰页 2](../assets/02-clock.svg)

*图 2　左端为下一次检查的位置。Clock 各格右上角的数字是访问位 A。*

- **写 3**　两种算法都淘汰页 0。Clock 先绕一圈，把 0、1、2 的访问位清零，回到页 0 时才选中它。
- **读 1、写 4**　页 1 刚被访问，`A` 又变为 1。FIFO 淘汰最早调入的页 1。Clock 清除页 1 的访问位，接着选中 `A` 为 0 的页 2。
- **再读 1**　FIFO 要从交换盘把页 1 读回来，Clock 直接命中。第五节把驻留页数改为 64，观察同样的过程。

## 三、实验要求

在 [AhaCore 仓库（lab2 分支）](https://github.com/Snowed-night/AhaCore/tree/7e605571cf0a7268ff457a2f50068c2300229948) 完成实验，本文所有源码与测试路径均从仓库根目录出发。先看以下函数：

- `os/src/mm/memory_set.rs`：[MemorySet::mmap()](https://github.com/Snowed-night/AhaCore/blob/7e605571cf0a7268ff457a2f50068c2300229948/os/src/mm/memory_set.rs#L78)、[from_existed_user()](https://github.com/Snowed-night/AhaCore/blob/7e605571cf0a7268ff457a2f50068c2300229948/os/src/mm/memory_set.rs#L332)
- `os/src/task/task.rs`：[fork()](https://github.com/Snowed-night/AhaCore/blob/7e605571cf0a7268ff457a2f50068c2300229948/os/src/task/task.rs#L188)

题目已提供 `os/src/mm/swap.rs`（[交换盘与交换槽](https://github.com/Snowed-night/AhaCore/blob/7e605571cf0a7268ff457a2f50068c2300229948/os/src/mm/swap.rs)）和 `copy_to_user()` 写回入口。

| 项目 | 取值或约定 |
| --- | --- |
| 页面大小 | 4 KiB，起始地址按页对齐，长度向上取整到页 |
| 匿名映射 | `mmap(start, len, prot)` 的读、写、执行权限分别用 1、2、4 表示，`munmap(start, len)` 可解除其中一段 |
| 置换范围 | 挂载交换盘后，每个进程以 64 个私有匿名驻留页为置换阈值 |
| 交换盘 | 2 048 个交换槽，每槽存一页，占 8 个 512 字节扇区 |
| 统计接口 | 481 号系统调用 `vm_stat`，按第一个参数选择统计项 |

首次获取代码时，在 Linux 或 WSL 中执行以下命令。后续测试均在仓库根目录运行。[构建说明](https://github.com/Snowed-night/AhaCore#readme)

```bash
git clone --branch lab2 https://github.com/Snowed-night/AhaCore.git
cd AhaCore
git submodule update --init --recursive
```

---

## 四、实验内容

### 第 1 关　惰性内存分配

**功能**　申请时先登记地址区间，访问时再分配页帧，并支持部分解除映射。

#### 1.1 登记与撤销匿名区间

**新增文件**　`os/src/mm/vm.rs`、`os/src/mm/memory_set/anonymous.rs`　**修改文件**　`os/src/mm/memory_set.rs`、`os/src/mm/mod.rs`

`Regions` 存左闭右开区间及权限，`anonymous_pages` 存已映射页帧，分别在 `mm`、`memory_set` 声明模块。

```rust
pub(super) struct Regions(BTreeMap<VirtPageNum, (VirtPageNum, PTEFlags)>);

impl Regions {
    pub(super) fn flags(&self, page: VirtPageNum) -> Option<PTEFlags> {
        // 1. 找起始页号不大于 page 的末区间；小于右端点返回权限，否则 None。
    }

    pub(super) fn remove(&mut self, pages: VPNRange) {
        // 1. 移除相交区间，按原权限写回剩余左右片段。
    }
}
```

- **修改**　`mmap()` 只登记区间和权限（未建页区间也算占用）；`munmap()` 只回收已建页，中间解除保留两段原权限；本关 `fork()` 继承全部匿名区间，只复制已建页。
- **移除**　删除 `try_map_anonymous_page()` 和 `unmap_anonymous_pages()`。

#### 1.2 处理缺页异常

**修改文件**　`os/src/trap/mod.rs`、`os/src/mm/memory_set/anonymous.rs`、`os/src/mm/page_table.rs`

`trap_handler()` 将 `stval` 地址和权限交给 `resolve_fault()`；成功保持 `sepc` 并刷快表重试，失败以 `-2` 退出。

```rust
pub(crate) fn resolve_fault(&mut self, addr: usize, access: PTEFlags) -> bool {
    // 1. 核对用户地址和区间权限，无效或越权返回 false。
    // 2. 无映射时调 populate() 建清零页，保存页帧引用并返回 true。
}
```

#### 1.3 读写用户缓冲区

**修改文件**　`os/src/mm/page_table.rs`、`os/src/mm/memory_set.rs`、`os/src/syscall/fs.rs`、`os/src/mm/mod.rs`

新增 `read_user_bytes()`，修改 `read_user_cstr()`：逐页查读权限，缺页先确认当前进程页表再补页，读后置 `A` 供 `sys_write()` 分段取数据。内核写回仍走 `MemorySet::copy_to_user()`。

**提示**　用 `ch5b_mmap_regression` 检查重叠、局部解除和越界。

### 第 2 关　写时复制

**功能**　让父子进程先共用私有页帧，写入时再分离。

#### 2.1 页表标记与页帧引用

**修改文件**　`os/src/mm/page_table.rs`、`os/src/mm/memory_set.rs`

扩展 `PTEFlags` 和 `flags()`（保留低 10 位），第 8、9 位分别记 `COW` 和 `SHARED`（后者供 Lab3 使用）；`PageTable` 增 `try_new()`、`replace_leaf()`。映射区和匿名页改用 `Arc<FrameTracker>`，末引用释放才回收。

#### 2.2 建立父子映射

**修改文件**　`os/src/mm/memory_set.rs`、`os/src/task/task.rs`、`os/src/mm/page_table.rs`

`fork()` 默认走 `fork_cow()`，保留 `fork_eager()` 供 `COW_MODE=eager` 对照。

```rust
pub(crate) fn fork_cow(&mut self) -> Option<Self> {
    // 1. 建子页表，映射跳板页，继承匿名区间并独立复制陷阱上下文。
    // 2. 共用用户页帧；私有可写页去 W 并置 COW，只读和共享页保留原权限。
    // 3. 子映射建完再改父页表；失败返回 None，父页表不变。
}
```

**提示**　陷阱上下文不能共用，否则父子从 `fork()` 返回的 PID 和 `0` 会互相覆盖。

#### 2.3 处理写缺页与内核写回

**修改文件**　`os/src/mm/memory_set/anonymous.rs`、`os/src/mm/memory_set.rs`、`os/src/mm/page_table.rs`

用户写缺页和内核写回共用 `ensure_user_writable()`。

```rust
pub(super) fn ensure_user_writable(&mut self, vpn: VirtPageNum) -> Option<PhysPageNum> {
    // 1. 无有效映射时按写权限补页。
    // 2. 查 U；有 W 补记 A 返回，既无 W 也无 COW 则失败。
    // 3. COW 页多引用就复制，单引用复用；分配失败保留原映射。
    // 4. 更新页表项：恢复 W、置 A、清 COW。
}
```

**移除**　删除 `page_table.rs` 旧的独立 `copy_to_user()` 及 `os/src/mm/mod.rs` 导出，统一走 `MemorySet::copy_to_user()`。

**提示**　普通 COW 写缺页调用 `observe_cow_fault()` 统计。跨页写回（如 `sys_get_time()`）时，第二页不可写则第一页也保持不变。

### 第 3 关　共享零页

**功能**　让首次读取的匿名页共用一个零页，写入时只为目标页分配私有页帧。

#### 3.1 建立全局零页

**修改文件**　`os/src/mm/mod.rs`、`os/src/mm/memory_set/anonymous.rs`

页帧分配器初始化后分配一份只读全零页，在建页流程中补入读分支。

```rust
fn populate(&mut self, vpn: VirtPageNum, access: PTEFlags) -> Option<PhysPageNum> {
    // 1. 查区间权限，拒绝越权或重复建页。
    // 2. 首次读借用只读零页，原可写区间标 COW。
    // 3. 首次写或取指分配清零私有页，映射成功才登记。
}
```

#### 3.2 写入时分配私有页

**修改文件**　`os/src/mm/memory_set/anonymous.rs`

首次写或取指直接分配清零私有页；先读后写走第 2 关写保护分离，零页本身始终只读。`vm_stat(0)` 排除仍指向零页的映射。

**提示**　无 `W` 位可能是只读页、COW 页或零页，先看原区间可写性，再看映射页帧。

### 第 4 关　Clock 页面置换

**功能**　为新的匿名页腾出内存。以后访问被换出的页时，能恢复原来的数据。

#### 4.1 选择淘汰页

**新增文件**　`os/src/mm/clock.rs`　**修改文件**　`os/src/mm/mod.rs`、`os/src/mm/memory_set.rs`、`os/src/mm/memory_set/anonymous.rs`

每进程用一份 `Clock` 管理私有匿名驻留页（首次分配或换入排队尾，队首为指针；零页和共享页不入队）。用户访存与内核代读写都置 `A`。

```rust
const LIMIT: usize = 64;

pub(super) struct Clock {
    pub(super) queue: VecDeque<VirtPageNum>,
    pub(super) slots: BTreeMap<VirtPageNum, Arc<swap::Slot>>,
    pub(super) evictions: usize,
    pub(super) reloads: usize,
    pub(super) chances: usize,
}

impl Clock {
    pub(super) fn make_room(
        &mut self,
        table: &mut PageTable,
        frames: &mut BTreeMap<VirtPageNum, Arc<FrameTracker>>,
    ) -> Option<()> {
        // 1. 无交换盘或驻留不足 64 页直接返回。
        // 2. 队首扫最多两圈；共用或临时固定的页移到队尾。
        // 3. Clock 遇 A=1 清零、记数、移尾；FIFO 跳过此步。
        // 4. 选中后先写交换槽，失败保留映射和页帧。
        // 5. 成功登记槽位，再撤销映射、释放页帧、移出并记数。
        // 6. 两圈无候选时允许暂时超过 64 页。
    }
}
```

题目用 `vm_fifo` 切换 FIFO 对照，按第五节补齐 `vm_stat()`。

#### 4.2 换入与跨页写回

**修改文件**　`os/src/mm/memory_set/anonymous.rs`、`os/src/mm/memory_set.rs`、`os/src/mm/page_table.rs`

私有页分配、换入和零页分离都经 `private_frame()`：

```rust
fn private_frame(&mut self) -> Option<FrameTracker> {
    // 1. 先调 self.clock.make_room()，需要时腾出驻留页。
    // 2. 再调 frame_alloc() 分配新页帧。
}
```

`populate()` 先查交换槽再用零页；已换出页经 `Slot::load()` 读回，映射成功后移除槽记录，失败释放新页帧并保留原槽。

```rust
pub(crate) fn copy_to_user(&mut self, start: usize, bytes: &[u8]) -> bool {
    // 1. 逐页经 ensure_user_writable() 取可写页帧并暂存匿名页引用，任一页失败返回 false。
    // 2. 全通过后按页帧号、偏移和长度分段复制，再释放临时引用。
}
```

#### 4.3 继承与回收

**修改文件**　`os/src/mm/clock.rs`、`os/src/mm/memory_set.rs`、`os/src/mm/memory_set/anonymous.rs`

`fork()` 复制驻留次序并共享已换出槽引用，子进程三项置换计数归 0；任一方换入改写不影响另一方。`munmap()` 清理区间、映射、队列项和槽引用，退出时 `recycle_data_pages()` 释放其余引用，末引用释放自动归还槽位。

### 第 5 关　文件映射与地址空间限额（选做）

**功能**　支持文件的私有映射和共享映射，并用 `RLIMIT_AS` 限制进程可占用的虚拟地址空间。

**自测**　按[复跑说明](https://github.com/Snowed-night/AhaCore/tree/oscomp-rv64-lab5/oscomp#镜像脚本和独立诊断)运行诊断探针，检查限额下扩大映射失败、原址等长替换成功。文件映射另用小程序验证，私有映射写入后原文件应保持原值，共享映射经 `msync()` 后应能从文件读到新值。

## 五、实验测试

### 5.1 本地自测

以下命令在仓库根目录运行。

| 测试阶段 | 运行命令 | 检查内容 |
| --- | --- | --- |
| 第 1 关 | `make run BASE=2 UT_TESTS=1`，再在内核的 `>>` 提示符输入 `ch5b_mmap_regression` | 检查匿名映射、重叠申请、局部解除和越界处理 |
| 第 2 关 | `python3 UTtests/test_cow.py` | 父子写入隔离、跨页写回、单引用复用、只读保护和页帧回收 |
| 第 3、4 关 | `python3 UTtests/test_vm.py` | 依次检查惰性分配、零页共享、换出与换入、换出后 `fork()` 和解除映射 |
| 第 4 关 | `python3 UTtests/test_vm.py --fifo` | 沿用同一访问序列，对比 FIFO 与 Clock 的额外换入次数 |

两次 `test_vm.py` 都会临时挂载独立的交换盘，测试结束后自动清理。

- **写时复制**　检查各程序的 `PASS` 提示，最后一项为 `ch5b_cow_suite: PASS`。串口中的对应标记为 `COW_TEST PASS` 和 `[PASS] COW_SUITE`。写私有页不影响其他进程，写普通只读页仍以 `-2` 退出。
- **页面置换**　两次运行均应出现 `ch5b_vm: PASS`，且 `VM_TRACE` 满足第 5.2 节表中的判据。串口打印 `LAZY ZERO PASS` 后，再进入页面置换测例，完成后打印 `VM_TEST PASS`。测试还会让子进程读回已换出的第 0 页并改写，父进程应能读回原值。
- **资源回收**　最后解除全部 128 页映射后，`stat(0)` 和 `stat(4)` 都应为 0。要进一步判断退出后交换槽是否归还，可在本地观察最后一个 `Slot` 引用释放前后的空闲槽数。

脚本默认只打印各程序的通过情况和置换轨迹；逐次分配量、引用和回收情况见程序断言或自行记录。

### 5.2 性能测试

[UTtests/user/ch5b_vm.rs](https://github.com/Snowed-night/AhaCore/blob/7e605571cf0a7268ff457a2f50068c2300229948/UTtests/user/ch5b_vm.rs) 用 `stat(key)` 调用 `vm_stat`。题目中 `stat(0)` 返回已经分配的匿名页数，另外四项起初都返回 0。实现各关时同步更新统计。

| 参数 | 完成实验后的含义 |
| ---: | --- |
| 0 | 本进程私有匿名页的驻留队列长度。零页不计入，`fork()` 后暂时共用的私有页仍计入 |
| 1 | 本进程累计换出页数 |
| 2 | 本进程累计换入页数 |
| 3 | 本进程累计清除访问位的次数 |
| 4 | 本进程仍持有的交换槽记录数，父子进程可引用同一槽 |

**（1）申请了多少页，实际分配了多少页？**

按程序中的先后次序填写下表。`stat(0)` 只记上述驻留页。`mem_read().total_alloc_frames` 统计累计分配的页帧数，页表本身也要占用页帧。

| 操作 | 程序检查的 `stat(0)` | 页帧分配量的检查 | 观察记录 |
| --- | ---: | --- | --- |
| 申请 1 024 页，尚未访问 | 0 | 与申请前相同 | |
| 依次读第 0～511 页 | 0 | 相对申请前新增不超过 2 个页帧，供页表使用 | |
| 在第 1 页写入 23 | 1 | 比读完时多分配 1 个页帧 | |
| 从第 900 页的倒数第 4 个字节开始写回时间 | 3 | 写回跨到第 901 页 | |
| 先解除中间 800 页，再解除左右两段 | 0 | 本段映射全部解除 | |

表中数值由用户程序逐项检查。若要记录具体读数，可在自己的观察程序中按相同顺序调用 `stat(0)` 和 `mem_read()`，分别记下操作前后的值。比较原版与改造版时，保持申请地址、页数和访问顺序相同。原版在 `mmap()` 返回时就已分配 1 024 个匿名页帧。

**（2）创建子进程时复制了多少页？**

`UTtests/user/ch5b_cow_suite.rs` 的 [C1A](https://github.com/Snowed-night/AhaCore/blob/7e605571cf0a7268ff457a2f50068c2300229948/UTtests/user/ch5b_cow_suite.rs#L469) 先写满 1 024 页，再调用 `fork()`。父进程返回时，累计分配的页帧数增量应不超过 64，子进程只读校验后，写时复制次数应不超过 8。页表和陷阱上下文也要占用页帧，不能把新增页帧数直接当成复制的数据页数。

再看 C3A 和 C3B。子进程已经退出或已取得自己的副本时，父进程写原页应使原地复用次数增加 1，复制次数和累计分配量不变。

**（3）同一页再次被访问时，要不要读盘？**

依次写第 0～64 页，程序检查驻留 64 页、换出 1 页。接着读第 1 页、写第 65 页、再读第 1 页。对照图 2，把两次运行打印的 `VM_TRACE` 填入下表。

| 置换算法 | `chances` 实测 | `hot_reloads` 实测 | 脚本判据 |
| --- | ---: | ---: | --- |
| Clock | | | 清除访问位至少 64 次，热点页换入 0 次 |
| FIFO | | | 清除访问位 0 次，热点页换入 1 次 |

到打印时，程序还没有换入过其他页，因此这里能用 `stat(2)` 表示热点页额外换入的次数。换一个访问序列时，应取观察前后的换入次数之差。

### 5.3 平台评分

以下为平台分值；仓库目前无统一的 Lab 2 机评脚本，本地以上述命令自测。

| 测试项 | 分数 | 说明 |
| --- | ---: | --- |
| 原有功能回归（`MM_REG`） | 10 | 原有用户程序、映射、时钟与 Lab 1 调度回归 |
| 第 1 关：惰性分配（L1A～L1C） | 18 | 零预分配登记、跨页读写补页、局部解除与越界保护 |
| 第 2 关：写时复制（C1A～C4B） | 26 | 物理帧共享、写分离隔离、原地复用与只读保护 |
| 第 3 关：共享零页（Z3A、Z3B） | 14 | 只读共享全局零页、写分离不污染零页 |
| 第 4 关：Clock 页面置换（K4A～K4D） | 32 | 换出阈值、二次机会、换出后 `fork` 与槽位回收 |
| **总分** | **100** | |

### 5.4 提交方法

通过测评平台自动评测。使用学号注册并登录后，选择 **Lab 2 · 内存管理**，按照注意事项使用平台给出的 ZIP 提交或用 Git 开发并打包提交。实验报告无需手动上传，评测完成后可在平台提交详情页一键生成并排版下载 Word 版报告。

## 六、思考

1. 查不到有效页表项时，怎样分清这页从未使用、已被换出，还是根本没有申请？
2. `fork()` 后，父子进程共用一个交换槽。子进程先换入并修改数据，能否立即把原槽分给别人？为什么？
3. **从 Lab2 到 Lab3。** 把图 1 中的私有页换成父子进程交换数据的共享页。子进程写入 `9` 后，父进程也要读到 `9`。创建子进程时，这一页的写权限应怎样处理？

## 七、扩展阅读

- [docs/lab2.md](https://github.com/Snowed-night/AhaCore/blob/7e605571cf0a7268ff457a2f50068c2300229948/docs/lab2.md)（内存管理实验要求） · [os/src/mm/frame_allocator.rs](https://github.com/Snowed-night/AhaCore/blob/7e605571cf0a7268ff457a2f50068c2300229948/os/src/mm/frame_allocator.rs)（页帧分配与清零） · [UTtests/test_vm.py](https://github.com/Snowed-night/AhaCore/blob/7e605571cf0a7268ff457a2f50068c2300229948/UTtests/test_vm.py)（虚拟内存测试脚本）

本指导书基于 [rCore-Tutorial-Guide 第五章练习](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)，并参考了 *周旭、刘真《计算机操作系统（第二版）》*。

选做参考代码见 [oscomp-rv64-lab5 分支的 os/src 目录](https://github.com/Snowed-night/AhaCore/tree/oscomp-rv64-lab5/os/src)。
