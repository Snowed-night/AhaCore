# Lab 2　内存管理

[实验总览](../../README.md) · [题目代码](https://github.com/Snowed-night/AhaCore/tree/lab2) · [参考实现](https://github.com/Snowed-night/AhaCore/tree/lab2_answer) · [测试记录](testing.md)

**申请 1,024 页，只读其中 512 页，再写一页，需要多少私有数据页？** 基线在申请时分配全部页帧。本实验把地址区间、页表项和物理页帧分开管理。

| 操作 | 该区间的私有驻留数据页 | 处理条件 |
| --- | ---: | --- |
| 建立私有匿名映射 | 0 | 只记录区间及权限 |
| 逐页读取前 512 页 | 0 | 各虚拟页映射到同一个只读零页 |
| 写入其中一页 | 1 | 该页改用独立页帧，其他页仍读到零 |

这里单独统计私有数据页。页表本身也占用物理内存。接下来再考虑 `fork()` 后的数据隔离，以及驻留页超过置换阈值时如何保留最近访问的页面。

## 一、实验准备

| 题目分支 | 参考分支 | 实验内容 |
| --- | --- | --- |
| `lab2` | `lab2_answer` | 惰性分配、写时复制（COW）、共享零页、Clock 页面置换 |

以下内核路径相对于 `os/src/`。测试在仓库根目录运行。

```bash
git switch lab2
git submodule update --init
```

### 已完成的适配

- `mmap()` 已检查地址范围和权限，按页分配物理页帧。题目分支的 `fork()` 调用 `from_existed_user()` 立即复制用户页。配置文件中沿用的 COW 模式标识并不代表该路径已启用写时复制。
- `sys_read()`、`sys_get_time()` 和 `sys_waitpid()` 已通过 `MemorySet::copy_to_user()` 写回用户内存。
- `mm/swap.rs` 已提供同步交换盘。交换槽 `Slot` 通过 `store()` 写出一页、`load()` 读回一页，最后一个引用释放时归还交换槽。

## 二、实验内容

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
        1. 检查地址范围。长度为 0 时直接成功。
        2. 任一页未登记时返回 false。
        3. 调用 release_anonymous() 释放驻留页，再调用 regions.remove() 更新区间。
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
    fn fork(); // 修改：默认调用 fork_cow()，COW_MODE=eager 时调用 fork_eager()，失败时返回 None。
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

## 三、实验验收

```bash
python3 UTtests/test_cow.py
python3 UTtests/test_vm.py
python3 UTtests/test_vm.py --fifo
```

检查 `COW_TEST PASS`、`LAZY ZERO PASS` 和 `VM_TEST PASS`。同一访问序列下，热点页额外换入次数 `hot_reloads` 在 Clock 组为 0，FIFO 组为 1。
