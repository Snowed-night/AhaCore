# AhaCore Lab 2（内存管理：惰性分配 + COW + 共享零页 + Clock 页面置换）测试与性能指标规范（详细机读版）

> **文档定位**：面向下游评测实现、学生本地判分器（`UTtests/judge/`）与线上 OJ 自动评测平台（`Intel i3-8350K + Docker + QEMU 8.2.2 TCG`）的严谨工程规格书；通俗说明请见同目录 [（第一版）Lab2内存管理测试用例说明（通俗易读版）.md](./（第一版）Lab2内存管理测试用例说明（通俗易读版）.md)。
> **适用仓库与分支基准**：
> - 仓库地址：`https://github.com/Snowed-night/AhaCore`
> - 核心分支：
>   - `lab2@7e60557`：学生实验起点分支（已提供交换盘驱动 `os/src/mm/swap.rs`、481 号 `vm_stat` 入口及 `copy_to_user()` 入口）
>   - `lab2_answer@e8cf593`：官方参考实现（第 1 关惰性分配 + 第 2 关 COW + 第 3 关共享零页 + 第 4 关 Clock 页面置换）
> - 构建约束：`user/` 为上游 git submodule，**严禁直接修改**；全部自研用户态测试程序放在 `UTtests/user/` 且以 `ch5b_` 开头。
> - 评分体系：**双轨 100 分制**——功能必做机评满分 **100 分**（取消原 5 分报告分，报告改为平台一键调用 DeepSeek 生成并按中文学术规范排版下载 `.docx`）；性能评测独立为 **100 分线性性能榜**（5 个连续性能指标 × 20 分 = 100 分，不计入功能总分）。

---

## 一、100 分必做功能评分总表（精确到子测例）

| 套件 / 程序（`UTtests/user/`） | 对应指导书关卡 | 子项明细（ID 与权重） | 合计 |
| --- | --- | --- | ---: |
| `MM_REG`（前向兼容回归） | 基线与 Lab 1 调度回归 | `MM_REG.R1`(5：`ch5b_usertest` + `ch5b_mmap_regression` + `ch5b_gettime_crosspage` + `ch5b_exec_heap_probe`) + `MM_REG.R2`(5：`ch5b_mlfq_probe`) | **10** |
| `ch5b_mm_stage1.rs` | **第 1 关：惰性内存分配** | `MM_STAGE1.L1A`(6) + `MM_STAGE1.L1B`(6) + `MM_STAGE1.L1C`(6) | **18** |
| `ch5b_cow_suite.rs` + `ch5b_cow_probe.rs` | **第 2 关：写时复制（COW）** | `MM_STAGE2.C1A`(4) + `MM_STAGE2.C1B`(3) + `MM_STAGE2.C2A`(4) + `MM_STAGE2.C2B`(3) + `MM_STAGE2.C3A`(3) + `MM_STAGE2.C3B`(3) + `MM_STAGE2.C4A`(3) + `MM_STAGE2.C4B`(3) | **26** |
| `ch5b_mm_stage3.rs` | **第 3 关：共享零页** | `MM_STAGE3.Z3A`(7) + `MM_STAGE3.Z3B`(7) | **14** |
| `ch5b_mm_stage4.rs`（基于 `ch5b_vm.rs` 细化） | **第 4 关：Clock 页面置换** | `MM_STAGE4.K4A`(8) + `MM_STAGE4.K4B`(10) + `MM_STAGE4.K4C`(8) + `MM_STAGE4.K4D`(6) | **32** |
| **功能必做总分** | | `10 + 18 + 26 + 14 + 32` | **100** |

> 注：`MM_PERF.M0`（数据完整性检查）为性能榜前置门槛，不占功能 100 分。

---

## 二、逐项功能验收判据与观测接口

### 2.1 关键接口与环境变量约定

- `SYSCALL_VM_STAT = 481`：
  - `vm_stat(0)`：本进程私有匿名页驻留队列长度（`clock.queue.len()`；共享零页不计入，`fork()` 后暂时共用的私有页计入）。
  - `vm_stat(1)`：本进程累计换出页数（`clock.evictions`）。
  - `vm_stat(2)`：本进程累计换入页数（`clock.reloads`）。
  - `vm_stat(3)`：本进程累计清除访问位次数（`clock.chances`）。
  - `vm_stat(4)`：本进程仍持有的交换槽记录数（`clock.slots.len()`）。
- 既有只读评测系统调用 `412`（`mem_read()`）：读取 `total_alloc_frames`、`available_frames`、`cow_copy_cnt`、`cow_reuse_cnt`、`cow_fault_cnt`、`kwrite_cow_cnt`。
- 交换盘约定：评测脚本在临时目录创建 `swap.img`，首扇区写入签名 `AhaCore-SWAP-v1` 并截断至 `2049 * 4096` 字节，通过环境变量 `AHA_SWAP_IMAGE` 挂接至 QEMU virt 第 0 号 MMIO 总线（`0x1000_1000`）。
- 算法对照开关：`VM_POLICY=clock|fifo`（默认 `clock`）、`COW_MODE=cow|eager`（默认 `cow`，学生 OJ 模式绝不在学生源码上切 `eager`/`fifo`，改由同机预编译官方只读基线提供对照值）。

### 2.2 子项硬判据

| ID | 权重 | 所属程序 | 硬判据（确定性机制指标） |
| --- | ---: | --- | --- |
| `MM_REG.R1` | 5 | 回归集 | `Basic usertests passed!`、`MMAP PASS`、`GET_TIME PASS`、`EXEC_HEAP PASS` 全通过且无内核 panic |
| `MM_REG.R2` | 5 | `ch5b_mlfq_probe` | Lab 1 三级 MLFQ 调度回归通过 |
| `MM_STAGE1.L1A` | 6 | `ch5b_mm_stage1` | `mmap(BASE, 1024*4096, 3)` 返回 `0`；`vm_stat(0)==0` 且 `total_alloc_frames` 增量 `==0`；重叠 `mmap` 返回 `-1`；非法权限 `prot=0`/`prot=8` 返回 `-1` |
| `MM_STAGE1.L1B` | 6 | `ch5b_mm_stage1` | 首次读/写触发缺页按需补页并读写一致；`sys_get_time` 跨 `900->901` 页写回成功；`sys_write` 读取跨页未分配用户缓冲（`read_user_bytes`）正常补页不报错 |
| `MM_STAGE1.L1C` | 6 | `ch5b_mm_stage1` | 中段部分 `munmap(BASE+100*PAGE, 800*PAGE)` 后左右两段仍可读写且原权限不变；解除范围越界返回 `-1`；访问已解除页及写只读页子进程均以 `-2` 退出 |
| `MM_STAGE2.C1A` | 4 | `ch5b_cow_suite` | 写满 1024 页后 `fork()`：父返回时分配页帧增量 `≤ 64`，子只读校验期间 `cow_copy_cnt ≤ 8` |
| `MM_STAGE2.C1B` | 3 | `ch5b_cow_suite` | 多子进程只读 `fork()` 不耗尽物理内存且校验一致 |
| `MM_STAGE2.C2A` | 4 | `ch5b_cow_suite` | 父/子/孙三代首次写入彻底隔离，互不污染 |
| `MM_STAGE2.C2B` | 3 | `ch5b_cow_suite` | 内核跨页写回（如 `sys_get_time`）触发写时复制，不污染共享页；第二页非法时第一页保持原值 |
| `MM_STAGE2.C3A` | 3 | `ch5b_cow_suite` | 子进程先退出后，父写入原共享页实现原地复用（`reuse_delta == 1, copy_delta == 0, alloc_delta == 0`） |
| `MM_STAGE2.C3B` | 3 | `ch5b_cow_suite` | 子进程已写入获得副本后，父写入原页同样原地复用（`reuse_delta == 1, copy_delta == 0`） |
| `MM_STAGE2.C4A` | 3 | `ch5b_cow_suite` | 写普通只读页与代码段仍被拒绝（子进程 `-2` 退出），与 COW 写保护严格区分 |
| `MM_STAGE2.C4B` | 3 | `ch5b_cow_suite` | `munmap` 撤销一份映射不误杀其他进程；最后一个引用释放后物理帧准确归还 |
| `MM_STAGE3.Z3A` | 7 | `ch5b_mm_stage3` | 依次读 512 个未写匿名页后全部为 `0`，`vm_stat(0) == 0`，`total_alloc_frames` 相对读前增量 `≤ 2`（仅页表） |
| `MM_STAGE3.Z3B` | 7 | `ch5b_mm_stage3` | 读后写第 1 页使 `total_alloc_frames` 仅增 `1`、`vm_stat(0) == 1`；第 2 页仍为 `0`（全局零页未被原地改写） |
| `MM_STAGE4.K4A` | 8 | `ch5b_mm_stage4` | 挂接交换盘后依次写 0～64 页：`vm_stat(0) == 64`、`vm_stat(1) == 1`、`vm_stat(4) == 1` |
| `MM_STAGE4.K4B` | 10 | `ch5b_mm_stage4` | 在 64 页满后读第 1 页、写第 65 页、再读第 1 页：`VM_TRACE chances>=64 hot_reloads==0`（Clock 给出第二次机会；同序列 FIFO 基线应为 `chances==0 hot_reloads==1`） |
| `MM_STAGE4.K4C` | 8 | `ch5b_mm_stage4` | 换出后 `fork()`：子读回已换出的第 0 页值为 `1`、改写为 `99` 并写第 1/127 页退出；父读回第 127 页为 `0`，写第 66～127 页后读回 0～127 页全部匹配且 `vm_stat(1) > 64 && vm_stat(2) > 0` |
| `MM_STAGE4.K4D` | 6 | `ch5b_mm_stage4` | `munmap(BASE, 128*PAGE)` 后 `vm_stat(0) == 0`、`vm_stat(4) == 0`；子进程退出后无泄漏交换槽 |

---

## 三、独立 100 分线性性能评分规范（5 点 × 20 分 = 100 分）

- **前置门槛**：`MM_PERF.M0`（全场景数据完整性校验）`PASS`、功能必做 **`100/100`**、线上同机复评 **`verified`** 且 `baseline_id` 一致，方可进入正式性能榜。
- **线性插值公式**：
  - `higher`：`score = 20 * clamp((x - low) / (high - low), 0, 1)`
  - `lower`：`score = 20 * clamp((high - x) / (high - low), 0, 1)`
  - 性能总分 = `M1 + M2 + M3 + M4 + M5`（满分 `100.00`，不加到功能总分中）。

| 性能点 ID | 指标名称 | 单位 | 优化方向 | 初始线性区间 `[low, high]`（上线前按 `qsnas` 实测校准） | 满分 | 数据来源（`ch5b_mm_perf.rs` / `grade_lab2_mm.py`） |
| --- | --- | --- | :---: | --- | ---: | --- |
| `m1_lazy_zero_save` | 1024 页惰性+零页读物理帧节省率 | 比例 | `higher` | `[0.0, 1.0]` | 20 | `1 - read_data_frames / 1024` |
| `m2_cow_fork_speedup` | 1024 页 `fork+exec` 相对 `eager` 加速比 | 倍 | `higher` | `[0.8, 4.0]` | 20 | `baseline_eager_us / cow_us` |
| `m3_cow_reuse_ratio` | COW 复制 vs 原地复用内核指令比 | 倍 | `higher` | `[1.0, 4.5]` | 20 | `copy_kernel_avg_instret / reuse_kernel_avg_instret` |
| `m4_clock_reload_save` | 冷热混合工作集 Clock 相对 FIFO 换入减少率 | 比例 | `higher` | `[0.0, 0.85]` | 20 | `1 - clock_reloads / fifo_reloads` |
| `m5_vm_throughput` | 冷热混合换页工作集吞吐率 | pages/s | `higher` | 待 Phase 3 `qsnas` 实测锁定 | 20 | `ops / (elapsed_us / 1e6)` |

---

## 四、反作弊负向验证矩阵（5 项必测）

| 负向用例 | 人为退化方式 | 预期精准击穿项 |
| --- | --- | --- |
| `N1` 假惰性预分配 | `mmap()` 立即分配全部匿名页帧 | `L1A`、`Z3A`、`M1` |
| `N2` 假零页每次新帧 | 首次读每次调用 `frame_alloc()` 清零 | `Z3A`、`Z3B`、`M1` |
| `N3` 假 COW 立即拷贝 | `fork()` 改调 `fork_eager()` | `C1A`、`C1B`、`C3A`、`C3B`、`M2` |
| `N4` FIFO 冒充 Clock | 忽略访问位 `A` 直接淘汰队首（`VM_POLICY=fifo`） | `K4B`（`chances==0, hot_reloads==1`）、`M4` |
| `N5` `munmap` 泄漏交换槽 | 解除映射时不清理 `clock.slots` | `K4D`（`vm_stat(4) != 0`） |

---

## 五、OJ 容器与评分入口

- 评分脚本：`UTtests/grade_lab2_mm.py`（支持 `--output`、`--only`、`--oj --baseline-json`、`--local-baselines`、`--seed`）
- 容器包装：`oj/run_oj_grade_lab2_mm.sh`
- Docker 镜像：`oj-grader-lab2-mm:8.2.4`（复用 `oj-toolchain:8.2.2` 基础层）
- 平台配置键：`labs/mm.json`（`key = "mm"`, `order = 20`, `course_branch = "lab2"`）
- 提交白名单必需文件：`os/src/mm/vm.rs`、`os/src/mm/clock.rs`、`os/src/mm/memory_set.rs`、`os/src/mm/memory_set/anonymous.rs`、`os/src/mm/mod.rs`、`os/src/mm/page_table.rs`、`os/src/syscall/fs.rs`、`os/src/task/task.rs`、`os/src/trap/mod.rs`
