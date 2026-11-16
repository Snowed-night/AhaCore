# 拒绝无效的程序名指针

上游 `ch5` 的 [`translated_str`](../os/src/mm/page_table.rs) 在翻译用户地址时直接 `unwrap()`：用户传进来的路径指针落在未映射的页上，内核就 panic，而实验书要求这种输入返回 `-1`。`spawn` 和 `exec` 都直接把用户给的指针交给它，两条路径都会被打死。

修复新增了可失败的 [`read_user_cstr`](../os/src/mm/page_table.rs)：逐页检查 `V|U|R` 权限，把可读字节拷进内核缓冲，遇到 `\0` 结束；长度超过上限或任一页不可读都返回 `None`，由系统调用转成 `-1`。上限 `MAX_PATH_LEN`（256 字节）定义在 [`process.rs`](../os/src/syscall/process.rs)，远大于任何内置程序名，同时避免没有结束符的字符串把整片地址空间读一遍。`spawn` 与 `exec` 都改用这个接口，`translated_str` 保留但标注为不可用于用户指针（现在已无调用者）。

| 场景 | 上游 `ch5` | 修正后 |
| --- | --- | --- |
| `spawn(NULL)` | 内核 panic | 返回 `-1` |
| `spawn(未映射地址)` | 内核 panic | 返回 `-1` |
| `spawn(可读但 256 字节内无结束符)` | 顺着地址一直读，直到跨到未映射页 panic | 返回 `-1` |
| `exec(NULL)` | 内核 panic | 返回 `-1` |
| `spawn("ch5b_exit")` | 正常返回子进程 pid | 正常返回子进程 pid |

自有探针 [`ch5b_spawn_ptr_probe`](../UTtests/user/ch5b_spawn_ptr_probe.rs) 覆盖上面五行：前四行要求返回 `-1`，最后一行要求 `wait()` 拿到同一个 pid 且退出码为 0——只检查前四行的话，「一律返回 `-1`」也能蒙过去。

在仓库根目录执行：

```sh
python3 UTtests/test_spawn_ptr.py
```

手动观察时用 `make run UT_TESTS=1` 启动，在 `>>` 提示符后输入 `ch5b_spawn_ptr_probe`，看到 `SPAWN_PTR PASS` 即通过。
