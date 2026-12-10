"""运行写时复制与现有内存、进程接口的 QEMU 回归。

在原有 `ch5b_cow_probe` 与基线 probe 回归之上，新增 V2 的 `ch5b_cow_suite`
（第 1 关 COW 专项套件）。``--legacy-only`` 退回旧行为。
"""

import argparse

from qemu import run_tests


LEGACY_CASES = (
    ("ch5b_cow_probe", "COW_TEST PASS"),
    ("ch5b_usertest", "Basic usertests passed!"),
    ("ch5b_gettime_crosspage", "GET_TIME PASS"),
    ("ch5b_mmap_regression", "MMAP PASS"),
    ("ch5b_spawn_ptr_probe", "SPAWN_PTR PASS"),
    ("ch5b_exec_heap_probe", "EXEC_HEAP PASS"),
)

V2_CASES = LEGACY_CASES + (("ch5b_cow_suite", "[PASS] COW_SUITE"),)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--legacy-only", action="store_true", help="仅运行原有 probe")
    parser.add_argument("--base", type=int, default=2)
    args = parser.parse_args()
    cases = LEGACY_CASES if args.legacy_only else V2_CASES
    run_tests(cases, base=args.base)
