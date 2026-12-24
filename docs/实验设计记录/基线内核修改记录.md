# 修复 exec 后的用户堆边界

上游 LearningOS `ch5`（`1480adc`）的 `TaskControlBlock::exec()` 会替换当前进程的地址空间和 Trap 上下文，但没有把 `heap_bottom` 和 `program_brk` 同步到新程序的 `user_sp`。在这套内核里，`MemorySet::from_elf()` 用新程序的初始用户栈顶 `user_sp` 作为空堆的起点。若新旧布局不同，后续 `sbrk()` 可能按旧的 `heap_bottom` 找不到新地址空间里的堆区域，返回 `-1`。程序本身已成功启动。

修复在 [`TaskControlBlock::exec()`](../../os/src/task/task.rs) 中。替换地址空间时，将堆起点 `heap_bottom` 和当前堆末端 `program_brk` 都设为新的 `user_sp`，与 `TaskControlBlock::new()` 的初始化一致。`fork()` 仍复制父进程的堆边界，子进程执行 `exec()` 后才切换到新程序的边界。

上游基础测例确实覆盖了 `fork + exec + sbrk`。在本次 QEMU 构建中，上游 `ch4b_sbrk` 的初始堆起点和保留的旧值都恰好是 `0xc000`，所以基础测例能通过。自有探针将 ELF 的 `.bss` 增大 32 KiB，让新旧布局产生差异。

在仓库根目录执行 `python3 UTtests/test_exec_heap.py`。构建脚本临时加入 [用户态探针](../../UTtests/user/ch5b_exec_heap_probe.rs)，编译结束后移除临时源码。自动测试在 QEMU shell 中依次运行 `ch5b_usertest` 和 `ch5b_exec_heap_probe`，验证后者通过 `fork + exec` 启动后能读取堆末端、扩展一页并读写该页。两组测试都要求退出码为 0。

| 内核版本 | 课程基础测例 | 堆探针 |
| --- | --- | --- |
| 上游 `ch5` | 通过 | `sbrk(0)` 和 `sbrk(4096)` 都返回 `-1`，探针退出码为 1 |
| 重置堆边界后 | 通过 | 初始堆末端为 `0x14000`，扩展一页后为 `0x15000`，新页可读写，探针退出码为 0 |

需要手动观察时，在 WSL 终端从仓库根目录启动带自有测例的内核。

```sh
make run UT_TESTS=1
```

在 QEMU 的 `>>` 提示符后输入 `ch5b_exec_heap_probe`。退出 QEMU 时按 `Ctrl+A`，再按 `X`。
