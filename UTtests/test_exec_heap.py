"""验证 exec 后的堆边界和课程基础测例。"""

from qemu import run_tests


if __name__ == "__main__":
    run_tests((
        ("ch5b_usertest", "Basic usertests passed!"),
        ("ch5b_exec_heap_probe", "EXEC_HEAP PASS"),
    ), report_prefix="EXEC_HEAP ")
