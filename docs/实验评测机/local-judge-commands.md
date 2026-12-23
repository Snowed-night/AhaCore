# AhaCore 本地评测指南

使用旧版评测包完成的提交仍可上传到对应实验。切换到新版时，先核对 `UTtests/lab.json` 中的 `key`，再将自己的源码复制到新解压的目录。请勿直接覆盖旧目录。

[实验指导书](../实验指导书/README.md) · [各关测试套件](README.md#本地评测与提交) · [Git 分支回归命令](../内核测试/README.md#分支回归测试)

## 一、选择评测包

从 `main` 分支的 [starters/](../../tools/local-judge/starters/) 或 [AhaCore 评测平台](https://seclog.91666.icu:60000/?lab=proc) 下载对应实验的**完整评测包**。完整包 `labN-judge.zip` 和精简包 `labN.zip` 的编号与 `labN` 分支一致。

| 实验 | 完整评测包 | 第 1 关套件 | 平台提交 |
| --- | --- | --- | --- |
| [Lab 1 进程管理](../实验指导书/lab1.md) | [lab1-judge.zip](../../tools/local-judge/starters/lab1-judge.zip) | `MLFQ_STAGE1` | [提交](https://seclog.91666.icu:60000/?lab=proc) `submit_proc.zip` |
| [Lab 2 内存管理](../实验指导书/lab2.md) | [lab2-judge.zip](../../tools/local-judge/starters/lab2-judge.zip) | `MM_STAGE1` | [提交](https://seclog.91666.icu:60000/?lab=mm) `submit_mm.zip` |
| [Lab 3 进程通信](../实验指导书/lab3.md) | [lab3-judge.zip](../../tools/local-judge/starters/lab3-judge.zip) | `IPC_STAGE1` | [提交](https://seclog.91666.icu:60000/?lab=ipc) `submit_ipc.zip` |
| [Lab 4 文件系统](../实验指导书/lab4.md) | [lab4-judge.zip](../../tools/local-judge/starters/lab4-judge.zip) | `FS_STAGE1` | [提交](https://seclog.91666.icu:60000/?lab=fs) `submit_fs.zip` |
| [Lab 5 块设备 I/O](../实验指导书/lab5.md) | [lab5-judge.zip](../../tools/local-judge/starters/lab5-judge.zip) | `IO_STAGE1` | [提交](https://seclog.91666.icu:60000/?lab=io) `submit_io.zip` |

完整评测包已包含用户程序 `user/`、内核、评分脚本和实验配置 `UTtests/lab.json`，无需初始化 Git 子模块。精简包（如 `lab2.zip`）只含允许修改的起始源码。使用 Git 分支开发时，按配置中的 `required_files`、`optional_files` 保留相对路径，将修改同步到完整评测包，保留包内原有的评分脚本和配置。

## 二、环境准备与首次运行

推荐使用 Linux 或 WSL2，安装 Git、Make、unzip、Python 3、Rustup 和 QEMU RISC-V。本次验证使用 Python 3.12 和 QEMU 8.2.2。以下以 Lab 2 为例，从包含 `lab2-judge.zip` 的目录开始。若同时下载了 [SHA256SUMS.txt](../../tools/local-judge/starters/SHA256SUMS.txt)，解压前可执行 `grep '  lab2-judge.zip$' SHA256SUMS.txt | sha256sum -c -` 校验单个包。

```bash
unzip lab2-judge.zip -d ahacore-lab2
cd ahacore-lab2
cargo +nightly-2024-05-02 install cargo-binutils --version 0.4.0 --locked
```

评测时 Cargo 使用离线模式。首次运行前在解压目录联网缓存依赖。已配置相同工具链和依赖的课程环境可跳过安装与下载。

```bash
cargo fetch --locked --manifest-path os/Cargo.toml
cargo fetch --manifest-path user/Cargo.toml
# Lab 4、Lab 5 还需要文件系统与镜像工具
if [ -f easy-fs-fuse/Cargo.toml ]; then
    cargo fetch --manifest-path easy-fs/Cargo.toml
    cargo fetch --manifest-path easy-fs-fuse/Cargo.toml
fi
make judge
```

## 三、测试、调试与打包

| 命令 | 作用 |
| --- | --- |
| `make judge` | 完整评测，更新根目录的 `local_grade.json` |
| `make judge-watch` | 保存受测 Rust 源码后自动运行关联测试。按 `a` 全量评测，按 `q` 退出 |
| `make pack` | 重新完整评测，校验源码并生成 `submit_<key>.zip` |

以下命令均在 Lab 2 完整评测包中执行。其他实验可按[套件表](README.md#本地评测与提交)替换用例或套件名。

```bash
# 第 2 关写时复制
make judge JUDGE_ARGS="--only MM_STAGE2"
# 仅检查两个用例，另存本次结果
make judge JUDGE_ARGS="--only C1A C2A --json out/cow.json"
# 查看 C1A 的第 2 级提示
make judge JUDGE_ARGS="--hint C1A --hint-level 2"
# 第 4 关 Clock 页面置换
make judge JUDGE_ARGS="--only MM_STAGE4"
```

`--only` 接受套件名、完整用例 ID 或短 ID，多个参数用空格分隔。局部评测不会覆盖上次完整评测的 `local_grade.json`。导出的局部结果标记为 `is_full_run: false`。

### 判读结果

先检查每项的 `PASS`（通过）、`FAIL`（失败）或 `SKIP`（跳过），再查看功能分和性能指标。命令正常退出或生成提交包只表示评测流程完成。

每个实验必做功能满分 100 分。Lab 4 另设链接、预读、批量事务提交三项选做，分别为 8、6、6 分，计入后功能分上限仍为 100 分。性能分单独计算，5 项指标各 20 分。本地性能分供调试参考，平台成绩以复评结果为准。

## 四、命令行参数

`make judge` 调用 `python3 -B -m UTtests.judge --lab auto`，通过 `JUDGE_ARGS` 传入下列参数。`make judge-watch` 和 `make pack` 分别对应 `--watch` 和 `--pack`。

```text
python3 -B -m UTtests.judge [--lab {auto,<key>}]
                            [--watch | --only ITEM [ITEM ...] | --hint ITEM | --all]
                            [--hint-level {1,2,3}]
                            [--pack]
                            [--json PATH]
```

| 参数 | 类型 / 可选值 | 默认值 | 说明 |
| --- | --- | --- | --- |
| `--lab` | `auto` 或当前包内 `UTtests/lab.json` 的 `key` | `auto` | 自动读取当前实验配置；若显式传入则校验与当前目录匹配 |
| `--watch` | 标志（与 `--only` / `--hint` / `--all` 互斥） | 关闭 | 进入保存监听模式：每 `0.4s` 轮询允许修改的 `.rs` 文件，`0.5s` 防抖后仅运行受影响的测试项 |
| `--only ITEM [ITEM ...]` | 一个或多个用例/套件名 | 全部用例 | 增量评测。支持大小写不敏感匹配：完整 ID、`套件.子项` 的短 ID（如 `C1A`）或套件名（如 `MM_STAGE2`） |
| `--hint ITEM` | 单个用例/套件名 | 无 | 打印该用例的渐进式提示（来源 `UTtests/hints/<key>.json`），不修改源码 |
| `--hint-level` | `1` / `2` / `3` | `1` | 提示层级：`L1` 方向引导，`L2` 关键检查点，`L3` 更细定位思路 |
| `--all` | 标志 | 关闭 | 显式运行全部用例（与不加模式参数等价） |
| `--pack` | 标志 | 关闭 | 评测完成后打包 `submit_<key>.zip`。**不能**与 `--only`、`--watch`、`--hint` 同用 |
| `--json PATH` | 文件路径 | 无 | 将本次评测 JSON 写到指定路径。仅适用于完整评测和 `--only`，完整评测同时更新 `local_grade.json` |

### 退出码

- `0`：评测、提示或打包正常完成（注意：即使有用例 `FAIL`，只要内核成功构建并跑完，退出码仍为 `0`）。
- `2`：参数错误、编译/运行基础设施失败、源码在评测期间发生变动或打包校验失败，错误信息会输出到 `stderr`（含末 35 行错误日志摘要）。

---

## 五、源码注释触发器（`//?`）

启动 `make judge-watch` 后，在允许修改的 `.rs` 文件中新增以下行注释并保存。下表以 Lab 2 为例。

| 写法 | 含义 |
| --- | --- |
| `//?` | 根据当前文件的失败记录逐级查看提示 |
| `//? C1A` | 查看指定用例 `C1A` 的 L1 提示 |
| `//?2 C1A` | 查看指定用例 `C1A` 的 L2 提示 |
| `//?3 MM_STAGE2.C1A` | 使用完整用例 ID 查看 L3 提示 |

> 说明：
> - 解析器 `UTtests/judge/comment_trigger.py` 会跳过字符串字面量、原始字符串和块注释，只在真正的 `//` 行注释开头识别 `//?` 命令。
> - `make pack` 会原样保留合法的 `//?` 注释；如需提交前清理，删去这些注释后重新执行 `make pack` 即可。

---

## 六、打包与平台提交流程

评测机按 `UTtests/lab.json` 收集允许提交的 `.rs` 文件。单个文件上限为 512 KiB，最多 128 个文件，合计不超过 6 MiB。新增模块前先核对允许的路径。

1. 运行 `make pack`（内部会自动做一次完整评测并生成根目录 `local_grade.json`）。
2. 工具会计算以下校验值并写入 `local_grade.json`：
   - `source_sha256`：所有受控源码文件集合的 SHA-256
   - `grader_sha256`：当前实验评分脚本（`local.script`）的 SHA-256
   - `grade_json_sha256`：分值与结果结构的 SHA-256
3. 生成的提交包路径为 `./submit_<key>.zip`（含受控源码文件 + `local_grade.json`）。
4. 登录 [AhaCore 评测平台](https://seclog.91666.icu:60000/?lab=proc)，选择相应实验，上传 `submit_<key>.zip`；平台校验提交内容并复评。
5. **实验报告无需本地上传**：在平台提交详情页可一键生成并下载排版后的 Word（`.docx`）实验报告。

---

## 七、常见问题排查

| 现象 | 原因 | 处理方法 |
| --- | --- | --- |
| `No rule to make target` 或找不到 `UTtests.judge` | 当前目录没有完整评测机 | 在完整包解压目录检查 `Makefile` 和 `UTtests/lab.json` |
| Cargo 报错包含 `--offline` | 缺少构建依赖 | 在同一用户环境中按第二节联网执行 `cargo fetch` |
| 单独测试性能时显示 `0 / 0` | 性能项不占功能分 | 在 `JUDGE_ARGS` 中追加 `--json out/perf.json`，查看 `items` 中的 `status` 和 `metrics` |
| `not_reported 这一项没有报告结果，先查同组更早的输出` | 同组更早的用例或内核启动提前 panic / 退出 / 超时，导致后续用例未打印结果标记 | 先看该套件第一条失败用例及末 35 行日志摘要，排查 panic、死循环或挂死 |
| `打包需要完整评测，请使用 make pack。` | `--pack` 与 `--only` / `--watch` / `--hint` 同时使用 | 去掉互斥参数，直接执行 `make pack` |
| `评测期间源码有修改，请重新评测最新版本。` | 评测过程中保存了允许修改的 `.rs` 文件 | 等待编辑结束后重新运行 `make judge` 或 `make pack` |
| `成绩与源码不匹配，请重新评测。` | `local_grade.json` 生成后源码再次被修改 | 重新运行 `make pack` 更新成绩与校验哈希 |
| `找不到用例或套件 XXX` | 输入的短 ID 或前缀不在当前实验的 `score_model` 中 | 查看报错末尾列出的可选项目名，或直接运行 `make judge` 查看完整 ID |
| 平台提示 `grader_sha256` 不匹配 | 手动修改了 `UTtests/` 下的评分脚本 | 请使用未改动 `UTtests/` 的官方 `*-judge.zip` 重新评测并打包 |

---

## 八、相关文件索引

- 本地评测机源码快照：[tools/local-judge/UTtests/judge/](../../tools/local-judge/UTtests/judge/)
- 渐进提示题库：[tools/local-judge/UTtests/hints/](../../tools/local-judge/UTtests/hints/)
- 起点与判分包打包脚本：[tools/local-judge/build_starters.py](../../tools/local-judge/build_starters.py)
- 平台 5 实验配置：[tools/local-judge/labs/](../../tools/local-judge/labs/)
- 起点与判分包下载目录：[tools/local-judge/starters/](../../tools/local-judge/starters/)
