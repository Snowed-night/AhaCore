"""验证 spawn 创建进程及 spawn、exec 的路径检查。"""

from qemu import run_tests


if __name__ == "__main__":
    run_tests((("ch5b_spawn_ptr_probe", "SPAWN_PTR PASS"),))
