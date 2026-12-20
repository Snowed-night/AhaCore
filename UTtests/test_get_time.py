"""验证 sys_get_time 的跨页写回。"""

from qemu import run_tests


if __name__ == "__main__":
    run_tests((("ch5b_gettime_crosspage", "GET_TIME PASS"),))
