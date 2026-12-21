# AhaCore 本地评测机与完整起点命令手册

本文档汇总五个实验（Lab 1～Lab 5）的**完整起点与本地判分包**说明、本地评测机常用命令、`//?` 源码注释提示触发器、打包提交流程以及常见问题排查。所有参数与示例均对应 `UTtests/judge` 实际实现。

---

## 一、五个实验的起点包与判分包对照

所有压缩包均位于仓库 [tools/local-judge/starters/](../../tools/local-judge/starters/)，也可从评测平台工作台一键下载。每个实验提供两种包：

- **`*-judge.zip`（推荐，完整起点 + 本地判分器）**：解压即可运行 `make judge`、`make judge-watch`、`make pack`（已内置锁定的 `user/` 子模块、`UTtests/`、`os/`、`bootloader/` 与 `Makefile`）。
- **`*.zip`（精简起点）**：仅包含该实验白名单内的学生源码起点文件，适合覆盖到已有完整工作区。

| 实验编号 | 平台 `key` | 课程分支 | 完整起点 + 本地判分包 | 精简起点包 | 底层评分脚本（`local.script`） | 计分口径 |
| --- | --- | --- | --- | --- | --- | --- |
| Lab 1 · 进程管理 | `proc` | `lab1` | `lab1-judge.zip` | `lab1.zip` | `UTtests/grade_lab1.py` | 必做机评 100 分 + 独立性能分（5×20） |
| Lab 2 · 内存管理 | `mm` | `lab2` | `mm-judge.zip` | `mm.zip` | `UTtests/grade_lab2_mm.py` | 必做机评 100 分 + 独立性能分（5×20） |
| Lab 3 · 进程通信 | `ipc` | `lab3` | `lab2-judge.zip` | `lab2.zip` | `UTtests/grade_lab2.py` | 必做机评 100 分 + 独立性能分（5×20） |
| Lab 4 · 文件系统 | `fs` | `lab4` | `lab3-judge.zip` | `lab3.zip` | `UTtests/grade_lab3.py` | 必做机评 100 分（选做 +20 封顶 100）+ 独立性能分（5×20） |
| Lab 5 · 块设备 I/O | `io` | `lab5` | `lab4-judge.zip` | `lab4.zip` | `UTtests/grade_lab4.py` | 必做机评 100 分 + 独立性能分（5×20） |

> 说明：Lab 3～5 为兼容历史构建脚本与平台哈希白名单，内部 `local.script` 仍保留 `grade_lab2.py` / `grade_lab3.py` / `grade_lab4.py`，同时各分支已补齐与新版指导书编号一致的转发入口 `UTtests/grade_lab{3,4,5}.py`。完整性校验值见 [tools/local-judge/starters/SHA256SUMS.txt](../../tools/local-judge/starters/SHA256SUMS.txt)。

---

## 二、环境准备与首次运行

在 Linux、WSL2 或课程 Docker 容器内解压对应实验的 `*-judge.zip`，进入根目录后执行：

```bash
# 查看校验（可选）
sha256sum -c SHA256SUMS.txt

# 解压并进入工作区（以 Lab 1 为例）
unzip lab1-judge.zip -d ahacore-lab1
cd ahacore-lab1

# 运行一次完整本地评测
make judge
```

> 评测机内部自动设置 `CARGO_NET_OFFLINE=true` 与 `PYTHONDONTWRITEBYTECODE=1`，并清空外部 `CARGO_TARGET_DIR` / `MAKEFLAGS` / `MFLAGS`，在隔离工作目录中构建与运行。

---

## 三、核心 `make` 命令

`Makefile` 内置了三个面向学生的标准目标：

| 命令 | 等价 Python 调用 | 用途 |
| --- | --- | --- |
| `make judge` | `python3 -B -m UTtests.judge --lab auto $(JUDGE_ARGS)` | 执行一次完整评测，在根目录写入 `local_grade.json` |
| `make judge-watch` | `python3 -B -m UTtests.judge --lab auto --watch` | 监听允许修改的 `.rs` 源码文件，保存后自动防抖触发增量评测与 `//?` 提示 |
| `make pack` | `python3 -B -m UTtests.judge --lab auto --pack` | 执行完整评测并生成绑定源码 SHA-256 的提交包 `submit_<key>.zip` |

通过 `JUDGE_ARGS` 可以向 `make judge` 透传任意命令行参数，例如：

```bash
# 仅跑指定用例或套件（增量评测，不生成可打包的完整成绩）
make judge JUDGE_ARGS="--only C1A C2A"

# 查询某条用例的 L1 / L2 / L3 渐进提示
make judge JUDGE_ARGS="--hint C1A --hint-level 1"
make judge JUDGE_ARGS="--hint C1A --hint-level 2"
make judge JUDGE_ARGS="--hint C1A --hint-level 3"

# 将本地评测结果另存到指定 JSON 路径
make judge JUDGE_ARGS="--json out/my_grade.json"
```

---

## 四、`python3 -B -m UTtests.judge` 完整参数说明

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
| `--only ITEM [ITEM ...]` | 一个或多个用例/套件名 | 全部用例 | 增量评测。支持大小写不敏感匹配：完整 ID、`套件.子项` 后缀（如 `C1A`）或套件前缀（如 `COW_SUITE`） |
| `--hint ITEM` | 单个用例/套件名 | 无 | 打印该用例的渐进式提示（来源 `UTtests/hints/<key>.json`），不修改源码 |
| `--hint-level` | `1` / `2` / `3` | `1` | 提示层级：`L1` 方向引导，`L2` 关键检查点，`L3` 更细定位思路 |
| `--all` | 标志 | 关闭 | 显式运行全部用例（与不加模式参数等价） |
| `--pack` | 标志 | 关闭 | 评测完成后打包 `submit_<key>.zip`。**不能**与 `--only`、`--watch`、`--hint` 同用 |
| `--json PATH` | 文件路径 | 无 | 额外将本次评测 JSON 写到指定路径（完整评测始终会写入根目录 `local_grade.json`） |

### 退出码

- `0`：评测、提示或打包正常完成（注意：即使有用例 `FAIL`，只要内核成功构建并跑完，退出码仍为 `0`）。
- `2`：参数错误、编译/运行基础设施失败、源码在评测期间发生变动或打包校验失败，错误信息会输出到 `stderr`（含末 35 行错误日志摘要）。

---

## 五、源码注释触发器（`//?`）

在 `make judge-watch` 监听模式下，或在编辑器保存允许修改的 `.rs` 文件时，可在**真正的 Rust 行注释开头**写 `//?` 来直接查看提示，不会影响编译（它本身是合法 Rust 注释）：

| 写法 | 含义 |
| --- | --- |
| `//?` | 查看最近失败项的 L1 提示 |
| `//?1` / `//?2` / `//?3` | 指定提示层级（L1 / L2 / L3） |
| `//? C1A` | 查看指定用例 `C1A` 的 L1 提示 |
| `//?2 C1A` | 查看指定用例 `C1A` 的 L2 提示 |
| `//?3 COW_SUITE.C1A` | 使用完整用例 ID 查看 L3 提示 |

> 说明：
> - 解析器 `UTtests/judge/comment_trigger.py` 会跳过字符串字面量、原始字符串和块注释，只在真正的 `//` 行注释开头识别 `//?` 命令。
> - `make pack` 会原样保留合法的 `//?` 注释；如需提交前清理，删去这些注释后重新执行 `make pack` 即可。

---

## 六、打包与平台提交流程

1. 运行 `make pack`（内部会自动做一次完整评测并生成根目录 `local_grade.json`）。
2. 工具会计算以下校验值并写入 `local_grade.json`：
   - `source_sha256`：所有受控源码文件集合的 SHA-256
   - `grader_sha256`：当前实验评分脚本（`local.script`）的 SHA-256
   - `grade_json_sha256`：分值与结果结构的 SHA-256
3. 生成的提交包路径为 `./submit_<key>.zip`（含受控源码文件 + `local_grade.json`）。
4. 登录评测平台，进入对应实验上传 `submit_<key>.zip`；平台会执行反作弊校验与同机复评。
5. **实验报告无需本地上传**：在平台提交详情页可一键生成并下载排版后的 Word（`.docx`）实验报告。

---

## 七、常见问题排查

| 现象 | 原因 | 处理方法 |
| --- | --- | --- |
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
