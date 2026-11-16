# 修正 get_time 的 tick 换算

上游 `ch5` 基线在 [`config.rs`](../os/src/config.rs) 里把 `CLOCK_FREQ` 写成 `12_500_000`，但 QEMU `-machine virt` 的 timebase 实际是 10 MHz：用 `qemu-system-riscv64 -machine virt,dumpdtb=virt.dtb` 导出设备树后可以看到 `timebase-frequency = <0x989680>`，也就是 `10_000_000`。`time` CSR 和 SBI 的 `set_timer` 都以这个频率计数，按 12.5 MHz 换算会让内核时间走快 25%——真实过去 2 秒，`sys_get_time` 只报告约 1.6 秒。同一个常量还决定时间片长度 `CLOCK_FREQ / TICKS_PER_SEC`，偏差会同时让 100 Hz 的调度变成 125 Hz。

修复分两处。`CLOCK_FREQ` 改为 `10_000_000`；[`timer.rs`](../os/src/timer.rs) 的换算由「先乘后除」改为「先除后乘」，因为 10 MHz 下每毫秒恰好 10000 tick、每微秒恰好 10 tick，整除没有精度损失，而 `tick * 1_000_000` 在开机约 21 天后会溢出 `usize`。同时加了两个编译期断言，`CLOCK_FREQ` 不满足整除关系时直接编译失败，避免除零。

判据不能只看内核自报的时间——换算错了它自己也会自圆其说。自有探针 [`ch5b_gettime_probe`](../UTtests/user/ch5b_gettime_probe.rs) 按内核时间忙等 2 秒，并在开始时打印 `GETTIME_BEGIN`、结束时打印 `GETTIME_END`；[`test_get_time.py`](../UTtests/test_get_time.py) 用宿主机的 `time.monotonic()` 夹住这两行，用真实耗时做判据。探针还会验证空指针返回 `-1`（而不是让内核 panic）、`usec` 始终小于 `1e6`、以及时间不会倒退。

另一个探针 [`ch5b_gettime_crosspage`](../UTtests/user/ch5b_gettime_crosspage.rs) 覆盖本 PR 的跨页写回：把 `TimeVal` 的起点放在页内偏移 4088，前 8 字节（`sec`）在页尾、后 8 字节（`usec`）在下一页开头。`copy_to_user` 若只按第一页算长度，`usec` 就会丢；探针同时检查结构体前后各一个字节仍为 0，确认写回没有溢出到边界外。

| 内核版本 | `ch5b_usertest` | 宿主测得的 2 秒忙等耗时 |
| --- | --- | --- |
| 上游 `ch5`（12.5 MHz） | 通过 | 约 1.60 s |
| `CLOCK_FREQ = 10 MHz` | 通过 | 2.00 s 左右，容差 ±0.15 s |

在仓库根目录执行：

```sh
python3 UTtests/test_get_time.py
```

脚本按顺序跑 `ch5b_usertest`（回归）、`ch5b_gettime_probe`（计时 + 参数校验）、`ch5b_gettime_crosspage`（跨页写回），任一失败即非零退出。

手动观察时用 `make run UT_TESTS=1` 启动，在 `>>` 提示符后分别输入 `ch5b_gettime_probe` 和 `ch5b_gettime_crosspage`，前者对比 `GETTIME_END` 前后你在终端上看到的真实间隔。
