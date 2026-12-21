# AhaCore 本地评测机与完整起点归档

本目录集中存放与学生本地评测机及完整起点包构建相关的非内核文件，与 `os/`、`easy-fs/` 解耦，方便独立审阅与回溯。

## 目录结构

```text
tools/local-judge/
├── build_starters.py          # 从实验分支白名单与 judge_commit 打包 *.zip 与 *-judge.zip
├── labs/                      # 5 个实验的平台配置（proc/mm/ipc/fs/io.json）
├── UTtests/
│   ├── judge/                 # 本地评测机核心源码（CLI、watch、hint、renderer、packer、workspace）
│   └── hints/                 # 5 个实验的分层渐进提示题库（L1/L2/L3）
└── starters/
    ├── SHA256SUMS.txt         # 10 个压缩包的 SHA-256 校验值
    ├── lab1.zip / lab1-judge.zip   # Lab 1 · 进程管理（proc）
    ├── mm.zip   / mm-judge.zip     # Lab 2 · 内存管理（mm）
    ├── lab2.zip / lab2-judge.zip   # Lab 3 · 进程通信（ipc）
    ├── lab3.zip / lab3-judge.zip   # Lab 4 · 文件系统（fs）
    └── lab4.zip / lab4-judge.zip   # Lab 5 · 块设备 I/O（io）
```

## 使用文档

完整的命令说明、参数表、`//?` 注释提示语法、打包与排查步骤见：
[docs/testing/local-judge-commands.md](../../docs/testing/local-judge-commands.md)

## 说明

- `UTtests/judge/` 在 5 个课程分支上保持逐字节一致（tree hash `ae93bcdf47b48dc80fcc6cab33c2e70ca38b934b`）。
- 本目录不包含任何密钥、API Token、数据库文件或线上部署凭据。
