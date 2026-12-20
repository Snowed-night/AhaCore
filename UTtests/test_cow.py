"""运行写时复制与现有内存、进程接口的 QEMU 回归。"""

from qemu import run_tests


if __name__ == "__main__":
    run_tests((
        ("ch5b_cow_probe", "COW_TEST PASS"),
        ("ch5b_usertest", "Basic usertests passed!"),
        ("ch5b_gettime_crosspage", "GET_TIME PASS"),
        ("ch5b_mmap_regression", "MMAP PASS"),
        ("ch5b_spawn_ptr_probe", "SPAWN_PTR PASS"),
        ("ch5b_exec_heap_probe", "EXEC_HEAP PASS"),
    ), base=2)
