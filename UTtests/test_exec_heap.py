"""构建 UTcore 并通过 QEMU shell 验证 exec 后的堆边界。"""

import os
import re
import select
import subprocess
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
PROBE = "ch5b_exec_heap_probe"
PROMPT = b">> "


def build_kernel():
    """使用和手动启动相同的构建选项嵌入自有测例。"""
    subprocess.run(["make", "build", "BASE=1", "UT_TESTS=1"], cwd=ROOT, check=True)


def read_prompt(qemu):
    """读取一条 shell 命令的完整串口输出，超时后报告已有输出。"""
    output = bytearray()
    deadline = time.monotonic() + 20
    while (remaining := deadline - time.monotonic()) > 0:
        ready, _, _ = select.select([qemu.stdout], [], [], remaining)
        if not ready:
            break
        data = os.read(qemu.stdout.fileno(), 65536)
        if not data:
            break
        output.extend(data)
        if output.endswith(PROMPT):
            return output.decode("utf-8", errors="replace")
    raise RuntimeError(f"等待 QEMU shell 提示符失败：\n{output.decode(errors='replace')}")


def run_tests():
    """通过同一个 shell 运行基础回归和较大 ELF 的堆测试。"""
    args = [
        "qemu-system-riscv64", "-machine", "virt", "-nographic",
        "-bios", "bootloader/rustsbi-qemu.bin", "-device",
        "loader,file=os/target/riscv64gc-unknown-none-elf/release/os.bin,addr=0x80200000",
    ]
    cases = (
        ("ch5b_usertest", "Basic usertests passed!"),
        (PROBE, "EXEC_HEAP PASS"),
    )
    with subprocess.Popen(
        args, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, bufsize=0,
    ) as qemu:
        try:
            read_prompt(qemu)
            for app, marker in cases:
                qemu.stdin.write(app.encode("ascii") + b"\r")
                output = read_prompt(qemu)
                if marker not in output or not re.search(
                    r"(?m)^Shell: Process \d+ exited with code 0\r?$", output
                ):
                    raise RuntimeError(f"{app} 未通过：\n{output}")
                for line in output.splitlines():
                    if line.startswith("EXEC_HEAP "):
                        print(line)
                if app == "ch5b_usertest":
                    print(f"{app}: PASS")
        finally:
            qemu.kill()


if __name__ == "__main__":
    build_kernel()
    run_tests()
