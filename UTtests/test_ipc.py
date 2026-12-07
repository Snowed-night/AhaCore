"""在 QEMU 验证共享内存、线程和阻塞式管道。"""

from qemu import run_tests


if __name__ == "__main__":
    run_tests((
        ("ch5b_ipc_probe", "IPC_TEST PASS"),
        ("ch5b_pipe_atomic", "PIPE_ATOMIC PASS"),
        ("ch7b_pipe_large_test", "pipe_large_test passed!"),
        ("ch8b_threads_arg", "threads with arg test passed!"),
        ("ch8b_test_condvar", "test_condvar passed!"),
        ("ch5b_cow_probe", "COW_TEST PASS"),
    ), chapter=8)
