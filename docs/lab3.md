## Lab 3 文件系统

题目分支提供 flat easy-fs、同步 VirtIO、块设备错误返回、刷盘、可睡眠读写锁和镜像工具。运行 `python3 UTtests/test_flat_fs.py` 验证环境。

1. 在 `easy-fs/src/durable.rs` 实现逐级路径查找和目录创建，再在 `os/src/fs/durable.rs` 与系统调用层接入 `mkdir`、`chdir`。验证绝对路径、相对路径、`.`、`..` 及多级目录。
2. 将 FIFO 缓存改为 LRU。命中时更新访问顺序，用重复访问与缓存满的序列检查淘汰对象。
3. 给暂存块添加物理重做日志。先写日志并刷盘，再写提交头并刷盘，随后安装目标块，最后清除提交头。每个阶段分别验收写入失败和重启恢复。

参考答案运行 `cargo test --manifest-path easy-fs/Cargo.toml` 和 `python3 UTtests/test_fs.py`。测试后端模拟易失写缓存，QEMU 用例验证实际磁盘镜像的写入与重新启动。
