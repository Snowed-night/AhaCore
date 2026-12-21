# AhaCore 本地评测机与完整起点归档

本目录集中存放与学生本地评测机及完整起点包构建相关的非内核文件，与 `os/`、`easy-fs/` 解耦，方便独立审阅与回溯。

学生请下载 [starters/](starters/) 中对应的 `*-judge.zip`，按[本地评测指南](../../docs/testing/local-judge-commands.md)准备依赖。在解压后的根目录执行 `make judge`、`make judge-watch` 或 `make pack`。本目录只保存评测机源码、配置和发布包，不能在此直接运行评测。

## 目录结构

```text
tools/local-judge/
├── build_starters.py          # 从实验分支白名单与 judge_commit 打包 *.zip 与 *-judge.zip
├── verify_starters.py        # 校验发布包、评分入口、用例编号和源码一致性
├── labs/                      # 5 个实验的平台配置（proc/mm/ipc/fs/io.json）
├── UTtests/
│   ├── judge/                 # 本地评测机核心源码（CLI、watch、hint、renderer、packer、workspace）
│   └── hints/                 # 5 个实验的分层渐进提示题库（L1/L2/L3）
└── starters/
    ├── SHA256SUMS.txt         # 10 个压缩包的 SHA-256 校验值
    ├── lab1.zip / lab1-judge.zip   # Lab 1 · 进程管理（proc）
    ├── lab2.zip / lab2-judge.zip   # Lab 2 · 内存管理（mm）
    ├── lab3.zip / lab3-judge.zip   # Lab 3 · 进程通信（ipc）
    ├── lab4.zip / lab4-judge.zip   # Lab 4 · 文件系统（fs）
    └── lab5.zip / lab5-judge.zip   # Lab 5 · 块设备 I/O（io）
```

## 维护说明

- 完整包内的 `UTtests/lab.json` 指定实验标识、受测文件和评分脚本。精简包仅包含实验起始源码。
- `build_starters.py` 依赖评测平台的 `course.py` 和实验仓库。使用已发布的评测包无需运行此脚本。
- 在本目录执行 `python3 verify_starters.py` 检查全部发布包。在 `starters/` 下执行 `sha256sum -c SHA256SUMS.txt` 可单独校验文件。
- `course_branch` 决定下载名，`key` 决定提交文件名。`legacy_id` 仅用于读取旧记录。`grader.script` 和 `parent_image` 指向已发布的服务端镜像，保留镜像内的实际路径。
