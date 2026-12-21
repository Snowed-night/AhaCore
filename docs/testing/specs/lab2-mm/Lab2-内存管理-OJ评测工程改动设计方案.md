# AhaCore Lab 2（内存管理）OJ 评测工程改动设计方案

> 依据：`（第一版）Lab2内存管理测试用例与性能指标规范 详细机读版.md`
> 仓库：`https://github.com/Snowed-night/AhaCore`（`lab2@7e60557` / `lab2_answer@e8cf593`）
> 目标机：`qsnas`（PVE CT101，Debian 12，Docker，cpuset 1，复用 `oj-toolchain:8.2.2` 基础层）

## 1. 设计原则

1. **不破坏上游 `user/` 子模块与原学生分支接口**：所有新增测试用户程序放在 `UTtests/user/`（以 `ch5b_` 开头），不修改 `lab2` 与 `lab2_answer` 中 `os/src/mm/swap.rs` 和 `481 vm_stat` 的语义。
2. **复用 Lab 1 已有 COW 套件**：直接沿用仓库 `lab2` / `lab2_answer` 已自带的 `ch5b_cow_suite.rs`、`ch5b_cow_probe.rs` 与 `412` 旁路帧计数接口，把 `COW_SUITE.*` 映射为 `MM_STAGE2.*`。
3. **单核断网容器 + 临时交换盘**：评分脚本 `UTtests/grade_lab2_mm.py` 每次启动按需在临时目录生成 `2049 * 4096` 字节 `swap.img`（首扇区写入 `AhaCore-SWAP-v1`）并通过 `AHA_SWAP_IMAGE` 环境变量传入 `qemu.py`，测试结束后自动销毁。
4. **双轨 100 分兼容**：输出标准 JSON（`mandatory_score: 0..100`、`perf_board` 含 `m1..m5` 原始值及 `baseline_id`），同时被本地判分器 `UTtests/judge/` 与线上平台 `score_model.py` / `performance.py` 统一消费。

## 2. 新增 / 改造文件清单

| 文件 | 操作 | 说明 |
| --- | --- | --- |
| `UTtests/user/ch5b_mm_stage1.rs` | 新增 | 测 `L1A`、`L1B`、`L1C`（惰性登记、跨页读写补页、部分 `munmap` 与 `-2` 越界退出） |
| `UTtests/user/ch5b_mm_stage3.rs` | 新增 | 测 `Z3A`、`Z3B`（512 页共享零页读零增量、写分离仅增 1 帧不污染零页） |
| `UTtests/user/ch5b_mm_stage4.rs` | 新增 | 基于 `ch5b_vm.rs` 拆分上报 `K4A`～`K4D` 独立 `[PASS]/[FAIL]/[METRIC]` |
| `UTtests/user/ch5b_mm_perf.rs` | 新增 | 采集 `M1`～`M5` 原始指标（含 96 页冷热混合工作集吞吐与换入数） |
| `UTtests/grade_lab2_mm.py` | 新增 | 100 分必做 + 5 点线性性能原始采集，支持 `--only`、`--oj --baseline-json`、`--local-baselines`、`--seed` |
| `oj/run_oj_grade_lab2_mm.sh` | 新增 | 只读底座 + 白名单源码覆写 + 单核断网执行 `grade_lab2_mm.py` |
| `UTtests/baselines/baseline_lab2_mm.json` | 新增 | 同机 `qsnas` 预编译 `COW_MODE=eager` 与 `VM_POLICY=fifo` 官方对照基线 |
| `UTtests/hints/mm.json` | 更新 | 覆盖全部 19 项必做子项 + 5 性能项的三级渐进中文提示 |

## 3. 提交白名单

必需文件：
- `os/src/mm/vm.rs`
- `os/src/mm/clock.rs`
- `os/src/mm/memory_set.rs`
- `os/src/mm/memory_set/anonymous.rs`
- `os/src/mm/mod.rs`
- `os/src/mm/page_table.rs`
- `os/src/syscall/fs.rs`
- `os/src/task/task.rs`
- `os/src/trap/mod.rs`

可选文件：
- `os/src/mm/swap.rs`
- `os/src/mm/frame_allocator.rs`

## 4. Docker 镜像与构建

以 `oj-toolchain:8.2.2` 为基础层构建 `oj-grader-lab2-mm:8.2.4`，预置：
- `lab2_answer` 只读仓库快照与固定 `user` submodule（不含 `lab2_answer` 的 `os/src/mm/` 解题文件，防泄漏）；
- 同机预编译 `eager` 与 `fifo` 对照内核 ELF（供 `baseline_lab2_mm.json` 校验，学生源码始终只以默认配置编译）；
- `UTtests/grade_lab2_mm.py`、`score_model.py`、`performance.py`、`lab.json` 及 `oj/run_oj_grade_lab2_mm.sh`。
