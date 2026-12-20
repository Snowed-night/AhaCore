"""验证课程第五章、自有内存用例和 Stride 份额。"""

import re

from qemu import run_tests


if __name__ == "__main__":
    outputs = run_tests((
        ("ch5b_usertest", "Basic usertests passed!"),
        ("ch5b_mmap_regression", "MMAP PASS"),
        ("ch5_usertest", "ch5 Usertests passed!"),
        ("ch5b_gettime_crosspage", "GET_TIME PASS"),
        ("ch5b_spawn_ptr_probe", "SPAWN_PTR PASS"),
        ("ch5b_exec_heap_probe", "EXEC_HEAP PASS"),
    ), base=2)

    course = outputs["ch5_usertest"]
    # 课程父进程只检查能否回收子进程，这里补查各用例的退出码。
    exits = dict(re.findall(r"Test (ch\w+)\x00? in Process \d+ exited with code (-?\d+)", course))
    if len(exits) != 19:
        raise RuntimeError(f"课程测例退出记录不全：{exits}")
    for app, code in exits.items():
        expected = "-2" if app in ("ch4_mmap1", "ch4_mmap2") else "0"
        if code != expected:
            raise RuntimeError(f"{app} 退出码应为 {expected}，实际为 {code}")
    if "panicked at" in course.lower():
        raise RuntimeError(course)

    ratios = re.findall(r"priority = (\d+), exitcode = (\d+), ratio = (\d+)", course)
    if len(ratios) != 6 or len({priority for priority, _, _ in ratios}) != 6:
        raise RuntimeError(f"Stride 测量不全：{ratios}")
    shares = [int(count) / int(priority) for priority, count, _ in ratios]
    spread = max(shares) / min(shares) if min(shares) > 0 else float("inf")
    print(f"Stride 归一化运行量最大/最小 = {spread:.3f}")
    if spread >= 1.5:
        raise RuntimeError("Stride 份额未达到课程要求")
