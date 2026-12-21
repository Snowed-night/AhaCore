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

下载 [lab2-judge.zip](../../tools/local-judge/starters/lab2-judge.zip)，按[本地评测指南](../testing/local-judge-commands.md)准备依赖。在解压目录完成实验，测试与提交命令见第五节。

如使用 Git 开发，按[构建说明](../../README.md#实验环境)准备环境，在 Linux 或 WSL2 中获取 `lab2` 分支。

```bash
git clone --branch lab2 https://github.com/Snowed-night/AhaCore.git
cd AhaCore
git submodule update --init --recursive
```

---

## 四、实验内容

### 第 1 关　惰性分配

#### 1.1 登记匿名映射区间

**新增文件** `mm/vm.rs`

```rust
// 新增：用 BTreeMap 按起始虚拟页号保存区间右端点和原始权限，左闭右开。
struct Regions;

impl Regions {
    fn add(pages, flags);     // 新增：登记非空区间。
    fn flags(page);           // 新增：查找包含该页的区间，返回原始权限。
    fn overlaps(start, end);  // 新增：检查待映射区间是否与已有区间重叠。

    // 新增：解除全部或部分映射。
    fn remove(pages) {
        1. 找出与待解除范围相交的区间。
        2. 移除原区间，保留范围左侧和右侧的有效部分。
        3. 两侧沿用原区间的权限。
    }
}
```

**修改文件** `mm/mod.rs`

```rust
mod vm; // 新增：接入匿名映射区间管理。
```

**修改文件** `mm/memory_set.rs`

```rust
mod anonymous; // 新增：接入匿名页管理。

struct MemorySet {
    regions, // 新增：已登记的匿名映射区间。
}

impl MemorySet {
    fn new_bare();           // 修改：初始化 regions。
    fn append_to();          // 修改：扩展用户堆前检查与匿名区间的冲突。
    fn from_existed_user();  // 修改：继承 regions，只复制已驻留的页面。
    fn recycle_data_pages(); // 修改：回收数据页时清空 regions。
    // 移除：try_map_anonymous_page() 和 unmap_anonymous_pages()。
}
```

**新增文件** `mm/memory_set/anonymous.rs`

```rust
impl MemorySet {
    fn mmap(); // 修改：调用 map_anonymous()，传入空的映射类型标志。

    // 新增：登记私有匿名映射。
    fn map_anonymous(start, len, prot, kind) {
        1. 检查权限 prot、起始地址、长度和申请页数。
        2. 调用 overlaps_mapping() 检查已登记区间和有效页表项。
        3. 合并用户权限与映射类型标志 kind，调用 regions.add() 登记区间。
    }

    // 修改：解除映射前先检查整个区间。
    fn munmap(start, len) {
        4. 检查地址范围。长度为 0 时直接成功。
        5. 任一页未登记时返回 false。
        6. 调用 release_anonymous() 释放驻留页，再调用 regions.remove() 更新区间。
    }

    fn release_anonymous(pages); // 新增：逐页清除已有映射，回收空页表并移除页帧句柄。
}
```

#### 1.2 首次访问与缺页处理

**修改文件** `mm/memory_set/anonymous.rs`

```rust
impl MemorySet {
    // 新增：按虚拟页号 vpn 和访问权限 access 建页。
    fn populate(vpn, access) {
        1. 查询区间权限。地址未登记、权限不足或页面已驻留时返回 None。
        2. 分配清零的页帧，按原权限建立映射，设置访问位 A。
        3. 将页帧句柄存入匿名驻留页集合 anonymous_pages，返回物理页号。
    }

    fn resolve_fault(addr, access); // 新增：检查用户地址，缺少有效映射时调用 populate()。
}
```

**修改文件** `trap/mod.rs`

```rust
// 移除：通用错误分支中的读缺页、写缺页和取指缺页。
// 修改：按缺页类型处理用户访问。
fn trap_handler() {
    1. 读缺页 LoadPageFault 检查读权限位 R，写缺页 StorePageFault 检查写权限位 W，取指缺页 InstructionPageFault 检查执行权限位 X。
    2. 从寄存器 stval 取缺页地址，调用 resolve_fault()。
    3. 成功时保留 sepc 中的原指令地址以重试，失败时以 -2 退出。
}
```

#### 1.3 内核访问用户缓冲区

**修改文件** `mm/page_table.rs`

```rust
// 新增：取得可读的用户页表项。
fn readable_page(table, addr) {
    1. 检查地址范围，查询页表项。
    2. 映射无效时确认页表属于当前进程，按读权限处理缺页，再次查表。
    3. 检查有效位 V、用户访问位 U 和读权限位 R，补设 A，返回页表项。
}

fn read_user_bytes(); // 新增：逐页调用 readable_page()，将数据复制到内核缓冲区。
fn read_user_cstr();  // 修改：逐页调用 readable_page()，读到字符串结束符为止。
```

**修改文件** `mm/mod.rs`

```rust
// 修改：将页表标志 PTEFlags 导出至内核其他模块。
// 新增：导出用户缓冲区读取接口 read_user_bytes()。
```

**修改文件** `syscall/fs.rs`

```rust
// 移除：通过 translated_byte_buffer() 取得全部用户缓冲区切片。
// 修改：分段调用 read_user_bytes()，成功后输出本段数据。
fn sys_write();
```

**修改文件** `mm/memory_set/anonymous.rs`

```rust
// 新增：取得可写用户页的物理页号。
fn ensure_user_writable(vpn) {
    1. 映射无效时按写权限调用 populate()。
    2. 检查 U 和写权限位 W，权限不足时返回 None。
    3. 补设 A，返回物理页号。
}
```

**修改文件** `mm/memory_set.rs`

```rust
// 修改：逐页调用 ensure_user_writable()，所有目标页都可写后再复制数据。
fn copy_to_user();
```

### 第 2 关　写时复制

#### 2.1 页表标记与页帧引用

**修改文件** `mm/page_table.rs`

```rust
// 修改：页表项标志 PTEFlags 的底层类型由 u8 改为 u16。
// 新增：用页表项的软件保留位标记写时复制页 COW 和共享页 SHARED。
const COW = 1 << 8;
const SHARED = 1 << 9;

// 修改：flags() 取页表项低 10 位，再调用 from_bits_truncate()。
fn flags();

// 新增：根页表分配失败时返回 None。
fn try_new();
// 修改：调用 try_new()，分配失败时 panic。
fn new();
// 新增：按虚拟页号 vpn 找到叶页表项，更新物理页号 ppn 和标志 flags。
fn replace_leaf(vpn, ppn, flags);
```

**修改文件** `mm/memory_set.rs`

```rust
// 地址空间。
struct MemorySet {
    anonymous_pages, // 修改：匿名页的页帧表改用引用计数指针 Arc。
}

// 映射区。
struct MapArea {
    data_frames, // 修改：映射区的页帧表改用 Arc。
}

impl MapArea {
    fn map_one();   // 修改：存入 Arc 句柄，转换权限值为 u16。
    fn unmap_one(); // 修改：先清除映射，再移除页帧句柄。
}
```

**修改文件** `mm/memory_set/anonymous.rs`

```rust
fn map_anonymous(); // 修改：转换权限值为 u16 后构造 PTEFlags。
fn populate();      // 修改：向 anonymous_pages 存入 Arc 句柄。
```

#### 2.2 建立父子映射

**修改文件** `mm/memory_set.rs`

```rust
// 移除：from_existed_user()。
fn fork_eager(); // 新增：立即复制已驻留的用户页，供对照测试使用。
fn fork_flags(); // 新增：根据原页表标志生成父子映射权限。

// 新增：按写时复制建立子进程的地址空间。
fn fork_cow() {
    1. 为子进程分配页表，映射跳板页 trampoline，继承匿名映射区间。
    2. 单独复制陷阱上下文 TrapContext。已驻留的用户页共享页帧。
    3. 私有可写页清除写权限位 W，设置 COW。只读页、已有 COW 页和 SHARED 页保留标志。
    4. 子页表建立成功后再更新父页表。分配或映射失败时返回 None。
}
```

**修改文件** `task/task.rs`

```rust
// 任务控制块。
impl TaskControlBlock {
    fn fork(); // 修改：调用 fork_cow()，失败时返回 None。
}
```

#### 2.3 处理写缺页与用户缓冲区写回

**修改文件** `mm/memory_set/anonymous.rs`

```rust
// 修改：区分未建页和写时复制。
fn ensure_user_writable(vpn) {
    1. 映射无效时按写权限调用 populate()。有效用户页已有 W 时直接返回物理页号。
    2. 同时缺少 W 和 COW 时返回 None。
    3. COW 页仍被共享时复制一页并替换句柄。分配失败时返回 None。
    4. 仅剩当前映射持有页帧时原地复用。
    5. 更新叶页表项，恢复 W，设置 A，清除 COW，返回物理页号。
}

// 修改：已有映射发生写缺页时，检查 COW 并调用 ensure_user_writable()。
fn resolve_fault();
```

**修改文件** `mm/page_table.rs`

```rust
// 移除：原 copy_to_user()。同时从 mm/mod.rs 移除对应导出。
```

运行 `python3 UTtests/test_cow.py`。检查父子内存隔离、再次 `fork()`、跨页写回和匿名映射回收。

### 第 3 关　共享零页

**修改文件** `mm/memory_set/anonymous.rs`

```rust
// 新增：全局零页，内核始终持有一个引用。
static ref ZERO_PAGE;
fn init_zero_page(); // 新增：分配并初始化零页。

// 修改：按首次访问类型选择页帧。
fn populate(vpn, access) {
    1. 首次读取时引用 ZERO_PAGE，调用 fork_flags() 设置只读映射。
    2. 原区间可写时设置 COW，原区间只读时保持只读。
    3. 首次写入或取指时直接分配独立页帧。
}

// 修改：写入带 COW 标志的零页时，分配已清零的新页帧，省略整页复制。
fn ensure_user_writable();

// 修改：零页分离单独处理，普通 COW 写缺页由 observe_cow_fault() 统计。
fn resolve_fault();
```

**修改文件** `mm/mod.rs`

```rust
// 修改：页帧分配器初始化后调用 init_zero_page()。
fn init();
```

申请 1024 页，读取前 512 页，检查私有驻留页数仍为 0。写入其中一页后，检查只增加一个数据页帧。

### 第 4 关　Clock 页面置换

#### 4.1 驻留队列与页面选择

**新增文件** `mm/clock.rs`

```rust
const LIMIT = 64; // 新增：每个进程的驻留页置换阈值。

struct Clock {
    queue,     // 新增：驻留页队列，队首为时钟指针所指的虚拟页号。
    slots,     // 新增：按虚拟页号保存交换槽引用。
    evictions, // 新增：换出次数。
    reloads,   // 新增：换入次数。
    chances,   // 新增：清除访问位 A 的次数。
}

impl Clock {
    // 新增：为新的私有页腾出空间。
    fn make_room() {
        1. 队列长度小于 LIMIT 或未启用交换盘时直接返回。
        2. 检查队首页。页帧仍被共享或固定时移至队尾，继续扫描。
        3. 若 A = 1，清除 A，累计 chances，将该页移至队尾。先进先出（FIFO）对照组跳过此步。
        4. 调用 Slot::store() 写出整页。失败时保留原映射并返回 None。
        5. 登记交换槽，解除映射，释放页帧，移除队首并累计 evictions。
        6. 最多扫描两圈。全部候选页都无法置换时允许暂时超过阈值。
    }

    fn fork(); // 新增：继承队列顺序和交换槽引用，子进程的计数从 0 开始。
}
```

**修改文件** `mm/mod.rs`

```rust
mod clock; // 新增：接入 Clock 页面置换。
```

**修改文件** `mm/memory_set.rs`

```rust
struct MemorySet {
    clock, // 新增：当前地址空间的驻留队列和交换槽记录。
}

impl MemorySet {
    fn new_bare();           // 修改：初始化 clock。
    fn fork_cow();           // 修改：调用 clock.fork()，已换出页保留交换槽引用。
    fn fork_eager();         // 修改：继承交换槽引用，将立即复制的匿名页加入驻留队列。
    fn recycle_data_pages(); // 修改：清空驻留队列，释放交换槽引用。
}
```

#### 4.2 页面换入与回收

**修改文件** `mm/memory_set/anonymous.rs`

```rust
// 新增：先调用 make_room()，再分配物理页帧。
fn private_frame();

// 修改：优先恢复已换出的页面。
fn populate(vpn, access) {
    1. 检查区间权限，按 vpn 查找交换槽。
    2. 已换出时调用 private_frame() 分配页帧，再调用 Slot::load() 恢复数据。
    3. 无交换槽时按首次访问规则建页。读取或映射失败时释放新页帧，保留已有交换槽引用。
    4. 映射成功后登记页帧，私有页加入队尾。全局零页不入队。
    5. 换入成功后移除本进程的交换槽引用，累计 reloads。
}

fn ensure_user_writable(); // 修改：零页分离时调用 private_frame()，将新页加入队尾。
fn release_anonymous();    // 修改：移除区间内的驻留记录，释放页帧和交换槽引用。
fn vm_stat(key);           // 修改：参数 0～4 依次返回队列长度、换出、换入、清除 A 的次数和在用槽数。
```

**修改文件** `mm/memory_set.rs`

```rust
// 修改：跨页写回时固定已检查的匿名页。
fn copy_to_user() {
    1. 逐页检查写权限，保存物理页号、页内偏移和长度。
    2. 每检查完一个匿名页，保留其 Arc 句柄，防止后续换入淘汰该页。
    3. 全部检查通过后逐段写回，释放临时句柄。
}
```
### 第 5 关　动态分配驻留页（选做）

**问题**　系统有 128 个页帧可分给两个进程。A 反复访问 96 页，B 只用 32 页。若各自的 Clock 阈值仍为 64 页，为何仍有空闲页帧时 A 就开始换页？

**思路**　进程近期常用的页面集合称为工作集。能否根据工作集大小或缺页频率调整各进程的驻留页数？当两个进程的内存需求互换时，怎样收回并重新分配页帧？

## 五、实验测试

### 5.1 本地自测

在 **`lab2-judge.zip` 解压目录**运行 `make judge` 完整评测。分关测试命令如下。

```bash
make judge JUDGE_ARGS="--only MM_STAGE1"    # 第 1 关
make judge JUDGE_ARGS="--only MM_STAGE2"    # 第 2 关
make judge JUDGE_ARGS="--only MM_STAGE3"    # 第 3 关
make judge JUDGE_ARGS="--only MM_STAGE4"    # 第 4 关
make judge JUDGE_ARGS="--only MM_REG"    # 原有功能回归
```

单独检查 `C1A` 时，执行 `make judge JUDGE_ARGS="--only C1A"`。查询提示使用 `make judge JUDGE_ARGS="--hint C1A --hint-level 2"`。

在 **Git 分支根目录**可直接运行原生脚本，检查各关的内核行为。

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

在完整评测包中执行 `make judge JUDGE_ARGS="--only MM_PERF --json out/perf.json"`，在 `out/perf.json` 的 `items` 中查看性能记录。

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

下表列出必做功能分。性能分单独计算，5 项指标各 20 分，以平台复评结果为准。

| 测试项 | 分数 | 说明 |
| --- | ---: | --- |
| 原有功能回归（`MM_REG`） | 10 | 原有用户程序、映射、时钟与 Lab 1 调度回归 |
| 第 1 关：惰性分配（L1A～L1C） | 18 | 零预分配登记、跨页读写补页、局部解除与越界保护 |
| 第 2 关：写时复制（C1A～C4B） | 26 | 物理帧共享、写分离隔离、原地复用与只读保护 |
| 第 3 关：共享零页（Z3A、Z3B） | 14 | 只读共享全局零页、写分离不污染零页 |
| 第 4 关：Clock 页面置换（K4A～K4D） | 32 | 换出阈值、二次机会、换出后 `fork` 与槽位回收 |
| **总分** | **100** | |

### 5.4 提交方法

使用 Git 开发时，先按完整评测包内 `UTtests/lab.json` 的文件清单将修改同步到完整评测包。在解压目录执行 `make pack`，系统会重新完整评测并生成 `submit_mm.zip`。检查 `local_grade.json` 后，将该 ZIP 上传至 [Lab 2 · 内存管理 评测页面](https://seclog.91666.icu:60000/?lab=mm)。实验报告可在提交详情页生成并下载。

## 六、思考

1. 查不到有效页表项时，怎样分清这页从未使用、已被换出，还是根本没有申请？
2. `fork()` 后，父子进程共用一个交换槽。子进程先换入并修改数据，能否立即把原槽分给别人？为什么？
3. **从 Lab2 到 Lab3。** 把图 1 中的私有页换成父子进程交换数据的共享页。子进程写入 `9` 后，父进程也要读到 `9`。创建子进程时，这一页的写权限应怎样处理？

## 七、扩展阅读

- [docs/lab2.md](https://github.com/Snowed-night/AhaCore/blob/7e605571cf0a7268ff457a2f50068c2300229948/docs/lab2.md)（内存管理实验要求） · [os/src/mm/frame_allocator.rs](https://github.com/Snowed-night/AhaCore/blob/7e605571cf0a7268ff457a2f50068c2300229948/os/src/mm/frame_allocator.rs)（页帧分配与清零） · [UTtests/test_vm.py](https://github.com/Snowed-night/AhaCore/blob/7e605571cf0a7268ff457a2f50068c2300229948/UTtests/test_vm.py)（虚拟内存测试脚本）

本指导书基于 [rCore-Tutorial-Guide 第五章练习](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)，并参考了 *周旭、刘真《计算机操作系统（第二版）》*。
