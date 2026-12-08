# Lab 1 多级反馈队列

`lab1` 提供可启动的 AhaCore 基线和用户态测例。依次完成下面三个任务，每完成一关就运行对应检查。

| 任务 | 修改位置 | 验收 |
| --- | --- | --- |
| 1. 多级就绪队列 | `os/src/task/mlfq.rs`、`manager.rs`、`task.rs` 和 `mod.rs` | 新进程进入 Q0，同层按队列顺序运行。 |
| 2. 累计用时与降级 | `os/src/task/processor.rs`、`task/mod.rs` 和 `os/src/trap/mod.rs` | Q0、Q1、Q2 的配额为 10、20、40 ms。主动让出后保留余额，配额耗尽时按规则降级。 |
| 3. 抢占与周期性提升 | `os/src/task/mlfq.rs`、`manager.rs` 和 `mod.rs` | 被抢占的任务回原层队首并保留余额。约每 200 ms 检查一次全局提升。 |

初始化用户程序子模块后，在仓库根目录运行：

```bash
git submodule update --init
python3 UTtests/test_lab1.py --stage 1
python3 UTtests/test_lab1.py --stage 2
python3 UTtests/test_lab1.py --stage 3
```

第 1 关脚本检查同层执行顺序。第 2、3 关脚本以 `LOG=DEBUG` 构建，通过调度日志检查降级、抢占和提升。各事件分别输出 `[mlfq] demote pid=... from=... to=...`、`[mlfq] preempt pid=... level=... remaining_us=...`、`[mlfq] boost pid=... from=...`。

完成后可在 `lab1_answer` 逐关对照参考实现。交互任务的阻塞与唤醒作为后续任务。

写时复制作为进程管理实验的第一关。先在 `mm/memory_set.rs` 处理共享页帧与父子页表权限，再在 `trap/mod.rs` 处理 COW 写缺页。最后将控制台读取、时间查询、退出码写回接入相同的可写页检查。运行 `python3 UTtests/test_cow.py`，验证父子进程隔离、再次 fork、跨页写回与解除匿名映射。上表三个调度任务对应完整实验的第 2 至 4 关。
