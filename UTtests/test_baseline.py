"""验证课程第五章、自有内存用例和 Stride 份额。

在原有回归之上新增 V2 的 `ch5b_utbase_perf`（基线五大改动功能与微基准，
`U1`～`U5`）。``--legacy-only`` 退回旧行为；``--skip-stride`` 用于
`SCHED_ALGO=mlfq` 构建（`ch5_usertest` 内的 `ch5_stride` 份额断言不再成立）。
"""

import argparse
import re

from qemu import run_tests


LEGACY_CASES = (
    ("ch5b_usertest", "Basic usertests passed!"),
    ("ch5b_mmap_regression", "MMAP PASS"),
    ("ch5_usertest", "ch5 Usertests passed!"),
    ("ch5b_gettime_crosspage", "GET_TIME PASS"),
    ("ch5b_spawn_ptr_probe", "SPAWN_PTR PASS"),
    ("ch5b_exec_heap_probe", "EXEC_HEAP PASS"),
)

V2_CASES = LEGACY_CASES + (("ch5b_utbase_perf", "[PASS] UTBASE_PERF"),)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--legacy-only", action="store_true")
    parser.add_argument("--skip-stride", action="store_true")
    parser.add_argument("--base", type=int, default=2)
    args = parser.parse_args()

    cases = LEGACY_CASES if args.legacy_only else V2_CASES
    outputs = run_tests(cases, base=args.base)

    course = outputs["ch5_usertest"]
    # 课程父进程只检查能否回收子进程，这里补查各用例的退出码。
    exits = dict(
        re.findall(r"Test (ch\w+)\x00? in Process \d+ exited with code (-?\d+)", course)
    )
    if len(exits) != 19:
        raise RuntimeError(f"课程测例退出记录不全：{exits}")
    for app, code in exits.items():
        expected = "-2" if app in ("ch4_mmap1", "ch4_mmap2") else "0"
        if code != expected:
            raise RuntimeError(f"{app} 退出码应为 {expected}，实际为 {code}")
    if "panicked at" in course.lower():
        raise RuntimeError(course)

    if args.skip_stride:
        raise SystemExit(0)

    ratios = re.findall(r"priority = (\d+), exitcode = (\d+), ratio = (\d+)", course)
    if len(ratios) != 6 or len({priority for priority, _, _ in ratios}) != 6:
        raise RuntimeError(f"Stride 测量不全：{ratios}")
    shares = [int(count) / int(priority) for priority, count, _ in ratios]
    spread = max(shares) / min(shares) if min(shares) > 0 else float("inf")
    print(f"Stride 归一化运行量最大/最小 = {spread:.3f}")
    if spread >= 1.5:
        raise RuntimeError("Stride 份额未达到课程要求")
