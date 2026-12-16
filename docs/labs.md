## 本地实验分支

每个题目分支从上一实验的参考实现接入基础设施。每个答案分支包含相应的学生任务及测试入口。最终内核位于 `lab5_answer`。

| 实验 | 题目分支 | 答案分支 | 验收 |
| --- | --- | --- | --- |
| 进程管理 | `lab1` | `lab1_answer` | `python3 UTtests/test_lab1.py` |
| [内存管理](lab2.md) | `lab2` | `lab2_answer` | `python3 UTtests/test_cow.py` 和 `python3 UTtests/test_vm.py` |
| 进程通信 | `lab3` | `lab3_answer` | `python3 UTtests/test_ipc.py` |
| [文件系统](lab4.md) | `lab4` | `lab4_answer` | 题目基线用 `test_flat_fs.py`，答案用 `python3 UTtests/test_fs.py`，加 `--extensions` 可验收第六关。主机测试用 `cargo test --manifest-path easy-fs/Cargo.toml`。 |
| 块设备 I/O | `lab5` | `lab5_answer` | `python3 UTtests/test_io.py` |

在仓库根目录运行测试，环境使用单核 QEMU virt、Rust nightly-2024-05-02 及 cargo-binutils。文件系统测试使用临时镜像。WAL 的故障恢复用例使用带易失缓存的内存块设备，对每个刷盘边界分别注入已持久化和未持久化的错误。QEMU 用例验证真实 VirtIO 模拟设备的刷盘和重启读回。

文件系统在内存中暂存事务块，提交期间保留该批块的内容。缓存保存已完成的读写结果。Lab5 在驱动层合并同一块的在途读取，恢复与普通文件访问沿用同一块设备接口。

## 上游来源

- Lab3 的线程、同步和管道接口参考 [LearningOS ch8](https://github.com/LearningOS/rCore-Tutorial-Code-2024A/tree/1436f35d2caf29cd537c8687e065d4692306e22d)。
- easy-fs 与镜像工具来自 [LearningOS ch6](https://github.com/LearningOS/rCore-Tutorial-Code-2024A/tree/0d0c8f1f5b9242ba802e3ed73e5b09e20bb7ce01)。
- VirtIO 队列和传输层使用 [rcore-os/virtio-drivers 4ee80e5](https://github.com/rcore-os/virtio-drivers/tree/4ee80e5)，随附上游许可证。
