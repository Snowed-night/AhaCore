# 实验测试规范

[本地评测指南](../local-judge-commands.md) · [各关测试套件](../README.md) · [测试报告](../../内核测试/reports/00-总览与测试结果速查.md)

各目录收录测试用例说明、性能指标规范和评测工程设计。原稿保留编写时的编号、分值与服务器命令。当前实验按下表对应，运行时以完整评测包内的 `UTtests/lab.json` 为准。

| 当前实验 | 规格文档 | 完整包内的评分脚本 | 功能分与验收 |
| --- | --- | --- | --- |
| Lab 1 进程管理 | [lab1-proc](lab1-proc/) | `UTtests/grade_lab1.py` | [实验指导书](../../实验指导书/lab1.md) |
| Lab 2 内存管理 | [lab2-mm](lab2-mm/) | `UTtests/grade_lab2.py` | [实验指导书](../../实验指导书/lab2.md) |
| Lab 3 进程通信 | [lab3-ipc](lab3-ipc/) | `UTtests/grade_lab3.py` | [实验指导书](../../实验指导书/lab3.md) |
| Lab 4 文件系统 | [lab4-fs](lab4-fs/) | `UTtests/grade_lab4.py` | [实验指导书](../../实验指导书/lab4.md) |
| Lab 5 块设备 I/O | [lab5-io](lab5-io/) | `UTtests/grade_lab5.py` | [实验指导书](../../实验指导书/lab5.md) |

完整包内执行 `make judge` 会自动调用本实验的 `UTtests/grade_labN.py`。历史设计稿中的脚本名和成绩保留原始编号。
