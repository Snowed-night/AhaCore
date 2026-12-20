"""在 QEMU 中按关卡验证 Lab 1 的调度行为。"""

import argparse
import os
import re

from qemu import run_tests


def check(output, stage):
    match = re.search(r"MLFQ_TEST CHILDREN first=(\d+) second=(\d+)", output)
    if not match:
        raise RuntimeError(f"缺少子进程记录：\n{output}")
    first, second = match.groups()
    started = re.findall(r"MLFQ_TEST RUN pid=(\d+)", output)
    if started != [first, second]:
        raise RuntimeError(f"Q0 子进程的执行顺序有误：{started}，预期 {[first, second]}")
    print("任务 1 同级轮转通过")

    if stage >= 2:
        demotions = re.findall(rf"\[mlfq\] demote pid={first} from=(\d+) to=(\d+)", output)
        if ("0", "1") not in demotions or ("1", "2") not in demotions:
            raise RuntimeError(f"持续运行的进程未经过 Q0 → Q1 → Q2：\n{output}")
        print("任务 2 累计用时与降级通过")

    if stage >= 3:
        preemptions = re.findall(rf"\[mlfq\] preempt pid={first} level=([12]) remaining_us=(\d+)", output)
        if not any(0 < int(left) <= (20_000 if level == "1" else 40_000) for level, left in preemptions):
            raise RuntimeError(f"未观察到低层任务被抢占并保留配额：\n{output}")
        if not re.search(rf"\[mlfq\] boost pid={first} from=[12]", output):
            raise RuntimeError(f"未观察到低层任务提升到 Q0：\n{output}")
        print("任务 3 抢占与周期性提升通过")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", type=int, choices=(1, 2, 3), default=3)
    args = parser.parse_args()
    if args.stage >= 2:
        os.environ["LOG"] = "DEBUG"
    app = "ch5b_mlfq_probe"
    check(run_tests(((app, "MLFQ_TEST PASS"),))[app], args.stage)
