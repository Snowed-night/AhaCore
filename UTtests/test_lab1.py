"""在 QEMU 中按关卡验证 Lab 1 的调度行为。

向下兼容硬性规则：

* ``--stage N``（``N ∈ {1,2,3}``）先按原有逻辑运行 `ch5b_mlfq_probe` 并保留
  原中文通过提示（`任务 1 同级轮转通过` / `任务 2 累计用时与降级通过` /
  `任务 3 抢占与周期性提升通过`），再顺序执行对应的 V2 关卡套件；
* ``--stage 2`` 自动回归 stage 1，``--stage 3`` 自动回归 stage 1～2；
* ``--level {2,3,4}`` 与 ``--stage {1,2,3}`` 等价；
* ``--legacy-only`` 仅执行原 `ch5b_mlfq_probe` 逻辑。
"""

import argparse
import os
import re

from qemu import run_tests, run_app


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
        preemptions = re.findall(
            rf"\[mlfq\] preempt pid={first} level=([12]) remaining_us=(\d+)", output
        )
        if not any(
            0 < int(left) <= (20_000 if level == "1" else 40_000)
            for level, left in preemptions
        ):
            raise RuntimeError(f"未观察到低层任务被抢占并保留配额：\n{output}")
        if not re.search(rf"\[mlfq\] boost pid={first} from=[12]", output):
            raise RuntimeError(f"未观察到低层任务提升到 Q0：\n{output}")
        print("任务 3 抢占与周期性提升通过")


def run_v2_suite(app, marker, retries=3):
    """冷启动运行 V2 关卡套件，``[RETRY]`` 时最多重试 3 次。"""
    output, meta = run_app(app, base=2, retries=retries)
    if marker not in output:
        raise RuntimeError(f"{app} 未通过：\n{output}")
    print(f"{app}: PASS")
    return output


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", type=int, choices=(1, 2, 3), default=3)
    parser.add_argument("--level", type=int, choices=(2, 3, 4), default=None)
    parser.add_argument("--legacy-only", action="store_true")
    args = parser.parse_args()

    stage = args.stage if args.level is None else args.level - 1
    if stage >= 2:
        os.environ["LOG"] = "DEBUG"
    app = "ch5b_mlfq_probe"
    check(run_tests(((app, "MLFQ_TEST PASS"),))[app], stage)

    if args.legacy_only:
        raise SystemExit(0)

    # V2 关卡套件：stage N 自动回归 1..N
    suites = [("ch5b_mlfq_stage1", "[PASS] MLFQ_STAGE1")]
    if stage >= 2:
        suites.append(("ch5b_mlfq_stage2", "[PASS] MLFQ_STAGE2"))
    if stage >= 3:
        suites.append(("ch5b_mlfq_stage3", "[PASS] MLFQ_STAGE3"))
    for suite_app, marker in suites:
        run_v2_suite(suite_app, marker)
