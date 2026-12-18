# Lab 4　文件系统

[实验总览](../../README.md) · [题目代码](https://github.com/Snowed-night/AhaCore/tree/lab4) · [参考实现](https://github.com/Snowed-night/AhaCore/tree/lab4_answer) · [测试记录](testing.md)

**断电前已更新文件内容，目录项却还未写回，重启后应看到哪一版？** 本实验把一次修改涉及的目录项、索引节点和数据块组成事务，通过重做日志恢复到完整版本。

目录按树形组织，文件数据块采用混合索引。下图将缓存容量缩小到 3 块，便于比较先进先出（FIFO）和最近最少使用（LRU）两种淘汰策略。参考实现的缓存容量为 16 块。

![路径解析与缓存淘汰顺序](assets/01-dir-tree-lru-cache.svg)

## 一、实验准备

| 题目分支   | 参考分支          | 实验内容                         |
| ------ | ------------- | ---------------------------- |
| `lab4` | `lab4_answer` | 多级目录、最近最少使用（LRU）缓存、预写日志（WAL） |

文件路径相对于仓库根目录。切换到题目分支后，先验证根目录文件读写。

```bash
git switch lab4
git submodule update --init
python3 UTtests/test_flat_fs.py
```

### 已完成的适配

- 已接入 easy-fs 磁盘布局、镜像工具、根目录文件读写和可睡眠读写锁。进程已保存当前工作目录的索引节点号 `cwd`，`fork()` 继承该字段。`mkdir()`、`chdir()` 及链接操作的系统调用已接入分发。
- 块设备接口 `BlockIo` 已提供同步读写、逐块执行的 `write_blocks()` 和刷盘 `flush()`。镜像在文件系统数据区之后预留日志空间。

## 二、实验内容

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

**修改文件** `os/src/main.rs`

```rust
// 移除：实现 LRU 后，移除禁止 FS_CACHE=lru 的编译检查。
```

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

**修改文件** `os/src/main.rs`

```rust
// 移除：实现日志提交与恢复后，移除禁止 FS_WAL=on 的编译检查。
```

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
        1. 读取提交头。全零时无需恢复，格式或目标块号无效时返回错误。
        2. 读取日志数据，按提交头记录的块号写回目标块，再刷盘。
        3. 清零提交头并刷盘。恢复期间再次中断时，下次挂载可以重放。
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

![删除原文件名后两种链接的访问结果](assets/03-hard-vs-symlink.svg)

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
        1. 查找目录项，拒绝删除目录。
        2. 在同一事务中清空目录项，将链接数减一。
        3. 提交成功且链接数为 0 时登记待回收节点，再调用 reap_closed()。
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
        1. 由一个写者取出本批修改，释放锁后调用 Journal::commit()。
        2. 其余写者释放锁并让出 CPU，等待同一份结果。
        3. 成功时更新缓存，失败时按第 3 关的规则处理。
        4. 将结果写入 ticket，递增版本号并结束本批提交。
    }

    fn read_view(); // 新增：读取期间发生提交时重试，保证读取同一已提交版本。
}
```

**修改文件** `os/src/fs/durable.rs`

```rust
fn write(); // 修改：在文件系统读锁下调用 write_at()，允许不同文件的写入合并提交。
```

## 三、实验验收

参考分支提供以下测试。

```bash
cargo test --manifest-path easy-fs/Cargo.toml
python3 UTtests/test_fs.py
python3 UTtests/test_fs.py --extensions
```

| 测试 | 检查内容 |
| --- | --- |
| 日志恢复 | 在四次刷盘处注入故障，分别模拟刷盘报错且数据已持久化、报错且未持久化。恢复后目标块应全部属于同一版本。再次恢复不重复重放。 |
| QEMU 文件读写 | 创建目录并写入跨块文件，再启动一次 QEMU，读取相同路径并逐字节校验。 |
| 文件系统功能扩展 | 检查链接与盘块回收、顺序预读、合并提交和断电恢复。 |
