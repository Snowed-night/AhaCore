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

首次获取代码时，在 Linux 或 WSL 中执行以下命令。最后一行用题目自带的测试检查根目录下的文件能否写入、读出。后续命令也在仓库根目录运行。[构建说明](https://github.com/Snowed-night/AhaCore#readme)

```bash
git clone --branch lab4 https://github.com/Snowed-night/AhaCore.git
cd AhaCore
git submodule update --init
python3 UTtests/test_flat_fs.py
```

---

## 四、实验内容

### 第 1 关　多级目录

**功能**　在各级目录创建文件或子目录，支持切换当前目录和逐级查找路径。

#### 1.1 逐级路径解析与目录创建

**修改文件**　`easy-fs/src/durable.rs`

```rust
impl DurableFs {
    pub fn lookup(&self, cwd: u32, path: &str) -> Result<u32, IoError> {
        // 1. 拒空路径；绝对从根、相对从 cwd 出发。
        // 2. 逐段确认是目录，处理 . 和 ..（根的 .. 为根）。
        // 3. 末尾带 / 时要求目标为目录。
    }

    pub fn create(&mut self, parent: u32, name: &str, dir: bool) -> Result<u32, IoError> {
        // 1. 校验名称、父节点类型及重名。
        // 2. 分配 inode；目录须写入 . 和 ..。
        // 3. 新节点与父目录改动同次提交。
    }
}
```

#### 1.2 创建目录与切换当前工作目录

**修改文件**　`os/src/fs/durable.rs`

[mkdirat / chdir](https://github.com/Snowed-night/AhaCore/blob/2f4136b81df612390c21c2ebb45b70aeeb31eeee/os/src/syscall/mod.rs#L109) 已分发。补全 [mkdir() 和 chdir()](https://github.com/Snowed-night/AhaCore/blob/2f4136b81df612390c21c2ebb45b70aeeb31eeee/os/src/fs/durable.rs#L115)，沿用 `parent_name()` 与读写锁：

```rust
pub(crate) fn mkdir(addr: usize) -> isize {
    // 1. 读路径并拆出父路径和末级名称。
    // 2. 写锁下查找父目录并创建子目录，成功返回 0，失败返回 -1。
}

pub(crate) fn chdir(addr: usize) -> isize {
    // 1. 读路径，读锁下查找目标并确认是目录。
    // 2. 成功后更新 cwd；失败保留原 cwd 并返回 -1。
}
```

### 第 2 关　LRU 块缓存

**功能**　缓存仍为 16 块，改为淘汰最久未访问的盘块。

#### 2.1 命中更新缓存顺序

**修改文件**　`easy-fs/src/durable.rs`

改 `read_block()` 命中分支，沿用 `remember()`；解除 `os/src/main.rs` 中 `FS_CACHE=lru` 的限制，默认 LRU，保留 FIFO 对照。

```rust
fn read_block(&self, changes: &Changes, id: u32) -> Result<Block, IoError> {
    // 1. 先查事务暂存块。
    // 2. 命中时同一次加锁内移到队尾（FIFO 对照保留原位）。
    // 3. 未命中先放锁再读盘，成功后调 remember()。
}
```

### 第 3 关　物理重做日志与崩溃恢复

**功能**　先记录整批修改，再写目标块。重新挂载时用提交头判断是否要重放。

#### 3.1 实现物理重做日志模块

**新增文件**　`easy-fs/src/journal.rs`　**修改文件**　`easy-fs/src/lib.rs`

日志区起于 `layout.end`：首块存魔数 `0x3154_5557`、块数和目标块号，后接最多 24 槽；初始化清空提交头并刷盘。在 `lib.rs` 导出日志类型与 `LOG_CAPACITY`。

```rust
pub struct Journal {
    start: u32, // 提交头块号
}

pub enum CommitError {
    BeforeCommit(IoError),
    NeedsRecovery(IoError),
}

impl Journal {
    pub fn commit(&self, dev: &dyn BlockIo, changed: &[(u32, Block)]) -> Result<(), CommitError> {
        // 1. 空批次直接返回；校验块数、目标块号和重复项。
        // 2. 写日志槽并刷盘（失败返回 BeforeCommit）。
        // 3. 依次写提交头、目标块、清提交头，每步刷盘（失败返回 NeedsRecovery）。
    }

    pub fn recover(&self, dev: &dyn BlockIo) -> Result<bool, IoError> {
        // 1. 读提交头，全零返回 Ok(false)。
        // 2. 校验魔数、块数与目标块号（拒重复），读齐槽后写回目标块并刷盘。
        // 3. 清提交头并刷盘，返回 Ok(true)。
    }
}
```

#### 3.2 接入日志提交与挂载恢复

**修改文件**　`easy-fs/src/durable.rs`

`DurableFs` 增 `journal` 与 `recovery_required`；`mount()` 从 `layout.end` 恢复成功后才开放访问。提交成功更新缓存；`BeforeCommit` 直接报错，`NeedsRecovery` 清缓存并使后续读写返回 `IoError::RecoveryRequired`，直到重新挂载。

完成后解除 `os/src/main.rs` 中 `FS_WAL=on` 的限制，默认启用日志，保留 `FS_WAL=off` 对照。

### 第 4 关　文件系统功能扩展（选做）

**功能**　硬链接与符号链接、顺序预读和批量事务可分别选做。

**自测**　运行 `python3 UTtests/grade_lab4.py --only EXT4.E1` 检查文件链接。顺序预读和批量事务分别把参数改为 `EXT4.E2`、`EXT4.E3`。文件链接的重启读回也可用 `python3 UTtests/test_fs.py --extensions` 检查。

可先思考：为 `record` 建硬链接 `saved` 和符号链接 `latest` 后删除 `record`，通过 `saved` 仍可读数据，而打开 `latest` 会失败。

![硬链接与符号链接的结构差异](../assets/03-hard-vs-symlink.svg)

*图 3　硬链接共享同一索引节点，符号链接通过独立 inode 按路径名间接引用目标。*

#### 4.1 硬链接与符号链接

**新增文件**　`easy-fs/src/durable/links.rs`

**修改文件**　`easy-fs/src/layout.rs`、`easy-fs/src/durable.rs`、`os/src/fs/mod.rs`、`os/src/fs/durable.rs`、`os/src/syscall/fs.rs`

实现 `link()`、`symlink()` 和 `unlink()`。硬链接共享索引节点，符号链接保存目标路径，解析时最多跟随 16 次。用 `pin_file()` 和 `reap_closed()` 管理打开引用，在最后一个链接和打开引用都释放后回收文件。旧格式索引节点仍能读取。

#### 4.2 顺序访问预读

**新增文件**　`easy-fs/src/read_ahead.rs`

**修改文件**　`easy-fs/src/lib.rs`、`os/src/fs/durable.rs`

用 `FileCursor` 记录文件偏移和预读状态。读满缓冲区并顺序跨入新块时，预读下一逻辑块。

#### 4.3 批量事务提交

**新增文件**　`easy-fs/src/durable/transactions.rs`

**修改文件**　`easy-fs/src/durable.rs`、`os/src/fs/durable.rs`

让多个写者共用一次日志提交。通过 `mount_with_yield()` 接入让出 CPU 的函数，由 `transaction()` 组织批次。

```rust
pub(super) fn transaction<R>(
    &self,
    prepare: impl Fn(&mut Changes) -> Result<R, IoError>,
) -> Result<R, IoError> {
    // 1. 从快照准备修改。需要恢复时返回错误，快照失效时重试。
    // 2. 合并可放入同一日志的盘块。超出容量时先提交已有批次。
    // 3. 首个写者释放锁后让出一次 CPU，再由一个写者提交，全组共享结果。
}
```

**提示**　读盘返回后，确认批次未在提交且版本未变化，再更新缓存。提交失败按第 3 关处理。

### 第 5 关　Linux 文件接口与稀疏大文件（选做）

**功能**　支持按目录描述符访问文件、改名和截断，检查目录搜索权限。用三级索引支持稀疏大文件，只为实际写入的数据分配盘块。

**自测**　在参考分支运行 `cargo test --manifest-path easy-fs/Cargo.toml --test linux`，检查 64 MiB 偏移写入、空洞读零、重新挂载与截断回收。目录权限另用不同有效身份访问同一路径验证。

## 五、实验测试

### 5.1 本地自测

以下命令在仓库根目录运行。

| 测试阶段 | 运行命令 | 检查内容 |
| --- | --- | --- |
| 开始前 | `python3 UTtests/test_flat_fs.py` | 检查初始根目录读写与重启读回 |
| 第 1 关 | `python3 UTtests/test_fs.py --stage 1` | 路径查找、异常路径、跨块持久化和并发目录访问 |
| 第 2 关 | `python3 UTtests/test_fs.py --stage 2` | 热点块命中、淘汰顺序和事务缓存一致性 |
| 第 3 关 | `python3 UTtests/test_fs.py --stage 3` | 四阶段刷盘、各断电边界的恢复结果及恢复态隔离 |
| 第 3 关 | `cargo test --offline --manifest-path easy-fs/Cargo.toml --test journal_recovery` | 在主机上单独验证日志恢复 |
| 完成必做关卡后 | `python3 UTtests/test_fs.py` | 写入文件后重启，确认数据能读回 |

### 5.2 性能测试

用同一组热、冷文件交替读写，记录缓存命中时少读了几个盘块。覆写时分别记录写块和刷盘次数。脚本还统计路径查找时间、大文件写入与重启读回的吞吐量。有对照数据时，再比较 FIFO 与 LRU、直接写回与预写日志。

### 5.3 平台评分

```bash
python3 UTtests/grade_lab4.py
```

以下为平台分值；本地脚本仅作自测，输出分值以脚本为准。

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

通过测评平台自动评测。使用学号注册并登录后，选择 **Lab 4 · 文件系统**，按照注意事项使用平台给出的 ZIP 提交或用 Git 开发并打包提交。实验报告无需手动上传，评测完成后可在平台提交详情页一键生成并排版下载 Word 版报告。

## 六、思考

1. 在第 3 关的 `Journal::commit()` 中，第 2 次 `flush`（提交头刷盘）报错返回时，磁盘上提交头可能已经落盘也可能未落盘。为什么不能将其当成 `BeforeCommit` 允许系统继续写入，而必须设置 `recovery_required` 并清空缓存？
2. 在选做 4.1 中，删除一个仍被进程打开的文件的最后一个目录项后，为什么必须延迟到关闭最后一个文件描述符（或系统重启挂载）时才回收它的 inode 和数据块？
3. **从 Lab4 到 Lab5。** 文件系统已经能把同一阶段的多个盘块交给 `write_blocks()`，底层仍逐块写入、逐块等待。能否在第一块写完之前提交后面的请求？若同时有两个线程读取同一盘块，设备需要读几次？

## 七、扩展阅读

- [rCore-Tutorial-Guide 第六章：文件系统与 I/O 重定向](https://learningos.cn/rCore-Tutorial-Guide/chapter6/index.html)
- [OSTEP 第 42 章：崩溃一致性：FSCK 与日志](https://pages.cs.wisc.edu/~remzi/OSTEP/file-journaling.pdf)

本指导书基于 [rCore-Tutorial-Guide 第五章练习](https://learningos.cn/rCore-Tutorial-Guide/chapter5/4exercise.html)，并参考了 *周旭、刘真《计算机操作系统（第二版）》*。

第 4 关和第 5 关的参考代码分别见 [lab4_answer 分支的 easy-fs/src 目录](https://github.com/Snowed-night/AhaCore/tree/lab4_answer/easy-fs/src) 和 [oscomp-rv64-lab5 分支的 easy-fs/src 目录](https://github.com/Snowed-night/AhaCore/tree/oscomp-rv64-lab5/easy-fs/src)。
