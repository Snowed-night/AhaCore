# 文件系统：多级目录、块缓存与预写日志实验

**“断电可能落在任意两次写盘之间，文件系统能守住的，只有提交头落盘那一刻的边界。”**

## 一、实验简介

本实验在 AhaCore 的单级文件系统上实现树形目录、LRU 块缓存和物理重做日志。磁盘布局沿用 [rCore Tutorial 第六章](https://learningos.cn/rCore-Tutorial-Guide/chapter6/index.html) 的 easy-fs。文件共享、顺序预读和批量事务提交为选做内容。

- **目标**：按路径查找文件，按最近访问次序淘汰缓存块，断电重启后恢复已提交的修改
- **前置**：索引节点与混合索引结构、位图管理、目录项格式、块设备读写与刷盘（`flush`）、`SleepRwLock`
- **验收**　在自己的 `lab4` 分支上分关验证目录查找、缓存淘汰和断电恢复。

## 二、多级目录、块缓存与预写日志

### 核心规则

**多级目录**　目录把文件名与索引节点联系起来。单级目录使用一张目录表，树形目录把文件组织在不同目录中。查找绝对路径从根开始，查找相对路径从当前目录开始。把不同的目录项指向同一索引节点可形成硬链接，符号链接则保存目标路径（两者为选做）。

**块缓冲与 LRU**　近期读过的盘块留在内存中，下次命中时可直接取用。缓存满时，LRU 淘汰最长时间没有访问的盘块。

**本实验的预写日志**　新建目录等操作往往同时修改多个盘块。先把整批修改写入日志，再按“写提交头 → 写目标块 → 清提交头”的顺序落盘，每阶段都刷盘。重启时若仍有有效提交头，就重放整批日志。

### 例子

**例 1（路径解析与 LRU 淘汰）**：当前目录为 `/data`，打开 `./nested/../nested/record` 时如何逐段定位？若缓存简化为 3 块，依次访问 `10 → 11 → 12 → 10 → 13`，第 5 次访问 `13` 时 FIFO 与 LRU 各淘汰哪一块？

![多级目录路径解析与 LRU 块缓存对比](../assets/01-dir-tree-lru-cache.svg)

*图 1　左图为相对路径的逐段解析轨迹；右图对比满容量淘汰时 FIFO 与 LRU 的差异。*

再访 `10` 时，FIFO 保持原顺序，随后被 `13` 挤出刚用过的 `10`；LRU 把 `10` 移至队尾，淘汰最久未用的 `11`。

**例 2（日志提交的四个刷盘边界）**：盘块 `1`、`2` 原为 `(11, 12)`，现通过一笔事务改为 `(21, 22)`。在 4 次 `flush()` 处分别模拟断电，重启恢复后两块的值各是什么？

**思考**：第 2 次 `flush()` 落盘前与落盘后，恢复结果为何不同？

![物理重做日志磁盘布局与四阶段刷盘提交边界](../assets/02-wal-four-flushes.svg)

*图 2　日志区位于数据区末尾，第 2 次 `flush`（提交头落盘）是新旧版本的原子分界线。*

| 断电所处阶段 | 本次 `flush` 未落盘 | 本次 `flush` 已落盘 | 提交返回 |
| --- | --- | --- | --- |
| ① 写日志槽 | 旧版 `(11, 12)` | 旧版 `(11, 12)` | `BeforeCommit` |
| ② 写提交头 | 旧版 `(11, 12)` | 重放新版 `(21, 22)` | `NeedsRecovery` |
| ③ 写目标块 | 目标块可能只更新了一部分，重启重放新版 `(21, 22)` | 目标块已是新版，但提交头仍在，重启仍重放一次 `(21, 22)` | `NeedsRecovery` |
| ④ 清提交头 | 目标块已是新版，提交头仍在，重启仍重放一次 `(21, 22)` | 新版 `(21, 22)`，提交头已清，无需重放 | `NeedsRecovery` |

## 三、实验要求

在 [AhaCore 仓库（lab4 分支）](https://github.com/Snowed-night/AhaCore/tree/2f4136b81df612390c21c2ebb45b70aeeb31eeee) 完成实验，本文所有源码与测试路径均从仓库根目录出发。题目已支持根目录读写与刷盘，先看 `easy-fs/src/durable.rs` 中的 [lookup()](https://github.com/Snowed-night/AhaCore/blob/2f4136b81df612390c21c2ebb45b70aeeb31eeee/easy-fs/src/durable.rs#L256)、[read_block()](https://github.com/Snowed-night/AhaCore/blob/2f4136b81df612390c21c2ebb45b70aeeb31eeee/easy-fs/src/durable.rs#L80) 和 [commit()](https://github.com/Snowed-night/AhaCore/blob/2f4136b81df612390c21c2ebb45b70aeeb31eeee/easy-fs/src/durable.rs#L101)。

| 常量 / 系统调用 | 取值或约定 | 说明 |
| --- | --- | --- |
| `BLOCK_SZ` / `CACHE_CAPACITY` | 512 字节 / 16 块 | 磁盘块大小与内存 LRU 块缓存容量 |
| `LOG_CAPACITY` | 24 块 | 单次日志提交最多记录的脏块数量（不含提交头块） |
| `SYSCALL_MKDIRAT` / `SYSCALL_CHDIR` | 34 / 49 | 必做第 1 关：创建目录与切换当前工作目录 |
| `SYSCALL_UNLINKAT` / `SYSCALL_SYMLINKAT` / `SYSCALL_LINKAT` | 35 / 36 / 37 | 选做第 4 关：删除目录项、建符号链接、建硬链接（`AT_FDCWD = -100`） |

- **用户缓冲区**　`OpenFile::read()/write()` 已接入 Lab2 的缺页、换入与 COW 检查。
- **双盘区分**　工作盘存文件（512 B 块，LRU 缓存），交换盘存换出页（4 KiB 页，Clock 置换）。

下载 [lab3-judge.zip](../../tools/local-judge/starters/lab3-judge.zip)，按[本地评测指南](../testing/local-judge-commands.md)准备依赖。在解压目录完成实验，测试与提交命令见第五节。

如使用 Git 开发，按[构建说明](../../README.md#实验环境)准备环境，在 Linux 或 WSL2 中获取 `lab4` 分支。最后一条命令检查根目录文件的写入与读回。

```bash
git clone --branch lab4 https://github.com/Snowed-night/AhaCore.git
cd AhaCore
git submodule update --init --recursive
python3 UTtests/test_flat_fs.py
```

---

## 四、实验内容

### 第 1 关　多级目录

#### 1.1 路径查找与目录创建

**修改文件** `easy-fs/src/durable.rs`

```rust
impl DurableFs {
    // 移除：只在根目录查找单个文件名的限制。
    // 修改：按路径分量逐级查找。
    fn lookup(cwd, path) {
        1. 绝对路径从根目录开始，相对路径从 cwd 开始。
        2. 跳过空分量。每次查找前确认当前索引节点是目录。
        3. 遇到 . 留在原目录，根目录的 .. 仍指向根目录。其余分量在当前目录中查找。
        4. 路径以 / 结尾时，要求最终节点为目录。返回找到的索引节点号。
    }

    // 修改：允许在指定父目录下创建子目录，dir 表示是否创建目录。
    fn create(parent, name, dir) {
        1. 检查名称是否合法，以及父目录是否已有同名项。
        2. 分配索引节点。创建目录时写入指向自身的 . 和指向父目录的 ..。
        3. 将新节点和父目录项的改动放入同一批暂存块，再提交。
    }
}
```

#### 1.2 接入目录操作

**修改文件** `os/src/fs/durable.rs`

```rust
fn mkdir(addr); // 修改：拆分父路径和名称，持写锁查找父目录并创建子目录。
fn chdir(addr); // 修改：查找目标，确认是目录后更新 cwd。
```

检查绝对路径、相对路径、`.`、`..` 和多级目录。

### 第 2 关　LRU 块缓存

**修改文件** `easy-fs/src/durable.rs`

```rust
// cache 为块缓存队列，队首最久未访问，队尾最近访问。
impl DurableFs {
    // 移除：缓存命中时保留原队列位置的处理。
    // 修改：使读取命中的块成为最近访问项。changes 保存暂存块，id 为块号。
    fn read_block(changes, id) {
        1. 先按 id 查找 changes。
        2. 命中缓存时把该项移到队尾，返回块数据。
        3. 未命中时释放缓存锁，读取设备，再用 remember() 加入缓存。
    }

    fn remember(id, block); // 沿用：更新或加入缓存，容量满时淘汰队首。
}
```

填满 16 项缓存后再读队首，然后读取新块。原队首应保留，原第二项应被淘汰。

### 第 3 关　日志提交与恢复

#### 3.1 写入和重放日志

**新增文件** `easy-fs/src/journal.rs`

```rust
const LOG_CAPACITY = 24; // 新增：提交头之后可存放的日志数据块数。

struct Journal {
    start, // 新增：日志起始块号，该块存放提交头。
}

// 新增：区分提交头尚未写入和需要恢复的错误。
enum CommitError {
    BeforeCommit,  // 目标块仍保留旧数据。
    NeedsRecovery, // 提交头可能已持久化，须在重新挂载时检查。
}

impl Journal {
    fn new(start);  // 新增：记录日志起始块。
    fn initialize(); // 新增：清零提交头并刷盘。

    // 新增：按顺序持久化一批已经暂存的块。
    fn commit(changed) {
        1. 空批次直接成功。检查块数、目标块号和重复项，再生成提交头。
        2. 用 write_blocks() 写日志数据，再调用 flush()。
        3. 写入含标识、块数和目标块号的提交头，再刷盘。
        4. 用 write_blocks() 写目标块，再刷盘。
        5. 清零提交头并刷盘。第 3 步起的错误按 NeedsRecovery 返回。
    }

    // 新增：挂载时恢复已提交的事务。
    fn recover() {
        6. 读取提交头。全零时无需恢复，格式或目标块号无效时返回错误。
        7. 读取日志数据，按提交头记录的块号写回目标块，再刷盘。
        8. 清零提交头并刷盘。恢复期间再次中断时，下次挂载可以重放。
    }
}
```

**修改文件** `easy-fs/src/lib.rs`

```rust
mod journal; // 新增：接入日志模块。
// 移除：原 LOG_CAPACITY 常量。
// 新增：从 journal 导出 Journal、CommitError 和 LOG_CAPACITY。
```

#### 3.2 接入文件系统

**修改文件** `easy-fs/src/durable.rs`

```rust
struct DurableFs {
    journal,           // 新增：重做日志。
    recovery_required, // 新增：本次挂载是否已遇到必须恢复的错误。
}

impl DurableFs {
    fn mount();      // 修改：按数据区末尾定位日志，在挂载时先恢复。
    fn read_block(); // 修改：需要恢复时返回 RecoveryRequired。

    // 修改：由日志提交暂存块。
    fn commit(changes) {
        1. 将按块号保存的暂存块交给 Journal::commit()。
        2. 成功时用新数据更新缓存。
        3. 返回 BeforeCommit 时丢弃暂存块。
        4. 返回 NeedsRecovery 时设置恢复标记、清空缓存并返回 RecoveryRequired。
    }
}
```

### 第 4 关　文件系统功能扩展（选做）

#### 4.1 硬链接与符号链接

**修改文件** `easy-fs/src/layout.rs`

```rust
enum DiskInodeType {
    Symlink, // 新增：符号链接。
}

struct DiskInode {
    // 移除：原类型字段 type_。
    kind,            // 新增：低 8 位保存节点类型。
    links_minus_one, // 新增：高 24 位保存链接数减一。
}
```

**修改文件** `easy-fs/src/durable.rs`

```rust
mod links; // 新增：接入路径查找和链接管理。

struct Inode {
    kind,  // 修改：记录文件、目录或符号链接。
    links, // 新增：指向当前索引节点的硬链接数。
}

impl DurableFs {
    fn inode();     // 修改：从类型字中取出节点类型和链接数。
    fn put_inode(); // 修改：将节点类型和链接数写回同一字段。
    fn mount();     // 修改：日志恢复后调用 recover_unlinked() 回收无链接的文件。
}
```

**新增文件** `easy-fs/src/durable/links.rs`

```rust
const MAX_FOLLOWS = 16; // 新增：单次路径解析最多跟随 16 次符号链接。

impl DurableFs {
    // 修改：将原路径查找移入本文件，支持符号链接。
    fn path_end(cwd, path, follow_last) {
        1. 逐级查找路径。末级为符号链接、路径不以 / 结尾且 follow_last 为 false 时，保留链接本身。
        2. 读取目标路径。绝对目标从根目录开始，相对目标从链接所在目录开始。
        3. 将目标路径分量放到剩余分量之前继续查找，超过 MAX_FOLLOWS 时返回错误。
    }

    fn open_or_create(); // 新增：跟随末级符号链接，目标不存在时在目标目录创建文件。
    fn link();           // 新增：拒绝目录，在同一事务中添加目录项并增加链接数。
    fn symlink();        // 新增：分配独立索引节点，写入长度为 1～255 字节的目标路径。
    fn pin_file();       // 新增：返回打开文件的引用句柄，登记对应的弱引用。

    // 新增：删除目录项并更新链接数。
    fn unlink(parent, name) {
        4. 查找目录项，拒绝删除目录。
        5. 在同一事务中清空目录项，将链接数减一。
        6. 提交成功且链接数为 0 时登记待回收节点，再调用 reap_closed()。
    }

    fn reap_closed();      // 新增：回收已无打开引用的零链接文件，每笔事务最多释放 8 个数据块。
    fn recover_unlinked(); // 新增：重启后检查已分配的索引节点，回收零链接文件。
}
```

**修改文件** `os/src/fs/mod.rs`

```rust
trait File {
    fn is_disk_file(); // 新增：默认返回 false，磁盘文件返回 true。
}
```

**修改文件** `os/src/fs/durable.rs`

```rust
struct OpenFile {
    _pin, // 新增：保存 pin_file() 返回的句柄。
}

fn open();        // 修改：在同一次加锁期间完成路径查找和 pin_file()。
fn add_link();    // 修改：按链接类型调用 link() 或 symlink()。
fn unlink();      // 修改：解析父目录和文件名，调用文件系统的 unlink()。
fn reap_closed(); // 修改：调用文件系统的 reap_closed()。
```

**修改文件** `os/src/syscall/fs.rs`

```rust
fn sys_close(); // 修改：释放磁盘文件句柄后调用 reap_closed()。
```

#### 4.2 顺序访问预读

**新增文件** `easy-fs/src/read_ahead.rs`

```rust
struct ReadAhead {
    previous_end, // 新增：上次读取结束处的文件偏移。
}

impl ReadAhead {
    // 新增：顺序跨块读取时预读下一逻辑块。
    fn read_at() {
        1. 调用文件系统的 read_at()。读到文件末尾时返回 0。
        2. 更新 previous_end，判断本次是否跨块，或紧接上次末尾进入新块。
        3. 顺序跨块且读满缓冲区时，按下一逻辑块的起始偏移预读一个字节。
        4. 忽略预读错误，返回本次实际读取的字节数。
    }
}
```

**修改文件** `easy-fs/src/lib.rs`

```rust
mod read_ahead; // 新增：接入预读模块，导出 ReadAhead。
```

**修改文件** `os/src/fs/durable.rs`

```rust
struct FileCursor {
    offset,     // 新增：当前文件偏移。
    read_ahead, // 新增：当前打开文件的预读状态。
}

struct OpenFile {
    cursor, // 修改：用 FileCursor 统一管理偏移和预读状态。
}

fn read(); // 修改：调用 read_ahead.read_at()，按实际读出长度推进偏移。
```

#### 4.3 批量事务提交

**修改文件** `easy-fs/src/durable.rs`

```rust
mod transactions; // 新增：将缓存读取与事务处理移入该模块。

struct DurableFs {
    writers,    // 新增：当前事务组 WriteGroup。
    yield_task, // 新增：让出 CPU 的函数。
    // 移除：原 recovery_required 字段，改由 WriteGroup 保存。
}

impl DurableFs {
    fn mount_with_yield(); // 新增：挂载并恢复日志，保存 yield_task。
    fn write_at();         // 修改：通过 transaction() 提交文件修改。
}
```

**新增文件** `easy-fs/src/durable/transactions.rs`

```rust
struct WriteGroup {
    epoch,             // 新增：每批提交结束后递增的版本号。
    pending,           // 新增：本批待写入的块，按块号合并。
    ticket,            // 新增：同一批写者共用的提交结果句柄。
    committing,        // 新增：是否正在提交。
    recovery_required, // 新增：是否需要重新挂载并恢复日志。
}

impl DurableFs {
    // 新增：合并同一批次的写入。
    fn transaction(prepare) {
        1. 取得写快照，调用 prepare() 生成本次修改。
        2. 正在提交、版本变化或读写的块已被其他写者修改时，重新准备。
        3. 合并后超过 LOG_CAPACITY 时，先提交当前批次，再重试。
        4. 合并待写块并取得 ticket。首个写者释放锁后主动让出一次 CPU。
        5. 调用 finish_group()，等待本批提交完成。
    }

    // 修改：将原 commit() 改为按批次提交。
    fn finish_group(ticket) {
        6. 由一个写者取出本批修改，释放锁后调用 Journal::commit()。
        7. 其余写者释放锁并让出 CPU，等待同一份结果。
        8. 成功时更新缓存，失败时按第 3 关的规则处理。
        9. 将结果写入 ticket，递增版本号并结束本批提交。
    }

    fn read_view(); // 新增：读取期间发生提交时重试，保证读取同一已提交版本。
}
```

**修改文件** `os/src/fs/durable.rs`

```rust
fn write(); // 修改：在文件系统读锁下调用 write_at()，允许不同文件的写入合并提交。
```

## 五、实验测试

### 5.1 本地自测

在 **`lab3-judge.zip` 解压目录**运行 `make judge` 完整评测。分关测试命令如下。

```bash
make judge JUDGE_ARGS="--only FS_STAGE1"    # 第 1 关
make judge JUDGE_ARGS="--only FS_STAGE2"    # 第 2 关
make judge JUDGE_ARGS="--only FS_STAGE3"    # 第 3 关
make judge JUDGE_ARGS="--only EXT4"         # 第 4 关（选做）
make judge JUDGE_ARGS="--only LAB3_REG"    # 原有功能回归
```

单独检查 `D1A` 时，执行 `make judge JUDGE_ARGS="--only D1A"`。查询提示使用 `make judge JUDGE_ARGS="--hint D1A --hint-level 2"`。

在 **Git 分支根目录**可直接运行原生脚本，检查各关的内核行为。

| 测试阶段 | 运行命令 | 检查内容 |
| --- | --- | --- |
| 开始前 | `python3 UTtests/test_flat_fs.py` | 检查初始根目录读写与重启读回 |
| 第 1 关 | `python3 UTtests/test_fs.py --stage 1` | 路径查找、异常路径、跨块持久化和并发目录访问 |
| 第 2 关 | `python3 UTtests/test_fs.py --stage 2` | 热点块命中、淘汰顺序和事务缓存一致性 |
| 第 3 关 | `python3 UTtests/test_fs.py --stage 3` | 四阶段刷盘、各断电边界的恢复结果及恢复态隔离 |
| 第 3 关 | `cargo test --offline --manifest-path easy-fs/Cargo.toml --test journal_recovery` | 在主机上单独验证日志恢复 |
| 完成必做关卡后 | `python3 UTtests/test_fs.py` | 写入文件后重启，确认数据能读回 |

### 5.2 性能测试

在完整评测包中执行 `make judge JUDGE_ARGS="--only LAB3_PERF --json out/perf.json"`，在 `out/perf.json` 的 `items` 中查看性能记录。

用同一组热、冷文件交替读写，记录缓存命中时少读了几个盘块。覆写时分别记录写块和刷盘次数。脚本还统计路径查找时间、大文件写入与重启读回的吞吐量。有对照数据时，再比较 FIFO 与 LRU、直接写回与预写日志。

### 5.3 平台评分

下表列出必做功能分。性能分单独计算，5 项指标各 20 分，以平台复评结果为准。第 4 关的链接、预读和批量事务提交分别加 8、6、6 分，功能分最高 100 分。

| 测试项 | 分数 | 说明 |
| --- | ---: | --- |
| 原有功能回归（`LAB3_REG`） | 15 | 调度与 COW、通信、根目录读写和重启 |
| 多级目录与路径检查（D1A、D1B） | 15 | 路径解析、当前目录继承与异常路径 |
| 跨块持久化与并发目录（D1C、D1D） | 13 | 跨块和多块目录读回、并发访问 |
| LRU 块缓存（L2A～L2C） | 27 | 淘汰次序、热点块和事务缓存一致性 |
| WAL 恢复（J3A、J3B） | 17 | 断电恢复、重复重放与非法提交头 |
| 恢复态与刷盘次序（J3C、J3D） | 13 | 恢复前限制访问、四阶段刷盘 |
| **总分** | **100** | |

### 5.4 提交方法

使用 Git 开发时，先按完整评测包内 `UTtests/lab.json` 的文件清单将修改同步到完整评测包。在解压目录执行 `make pack`，系统会重新完整评测并生成 `submit_fs.zip`。检查 `local_grade.json` 后，将该 ZIP 上传至 [Lab 4 · 文件系统 评测页面](https://seclog.91666.icu:60000/?lab=fs)。实验报告可在提交详情页生成并下载。

## 六、思考

1. 在第 3 关的 `Journal::commit()` 中，第 2 次 `flush`（提交头刷盘）报错返回时，磁盘上提交头可能已经落盘也可能未落盘。为什么不能将其当成 `BeforeCommit` 允许系统继续写入，而必须设置 `recovery_required` 并清空缓存？
2. 在选做 4.1 中，删除一个仍被进程打开的文件的最后一个目录项后，为什么必须延迟到关闭最后一个文件描述符（或系统重启挂载）时才回收它的 inode 和数据块？
3. **从 Lab4 到 Lab5。** 文件系统已经能把同一阶段的多个盘块交给 `write_blocks()`，底层仍逐块写入、逐块等待。能否在第一块写完之前提交后面的请求？若同时有两个线程读取同一盘块，设备需要读几次？

## 七、扩展阅读

- [rCore-Tutorial-Guide 第六章：文件系统与 I/O 重定向](https://learningos.cn/rCore-Tutorial-Guide/chapter6/index.html)
- [OSTEP 第 42 章：崩溃一致性：FSCK 与日志](https://pages.cs.wisc.edu/~remzi/OSTEP/file-journaling.pdf)

本指导书基于 [rCore-Tutorial-Guide 第五章练习](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)，并参考了 *周旭、刘真《计算机操作系统（第二版）》*。
