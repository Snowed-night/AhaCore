"""构建 AhaCore 并通过 QEMU shell 运行用户态回归测试。"""

import os
import re
import select
import subprocess
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
PROMPT = b">> "


def build_kernel(base=1, chapter=5):
    """使用和手动启动相同的构建选项嵌入自有测例。"""
    subprocess.run(["make", "build", f"BASE={base}", f"CHAPTER={chapter}", "UT_TESTS=1"], cwd=ROOT, check=True)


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


def run_tests(cases, *, report_prefix=None, base=1, chapter=5, disk=None, rebuild=True):
    if rebuild:
        build_kernel(base, chapter)
    results = {}
    args = [
        "qemu-system-riscv64", "-machine", "virt", "-nographic",
        "-bios", "bootloader/rustsbi-qemu.bin", "-device",
        "loader,file=os/target/riscv64gc-unknown-none-elf/release/os.bin,addr=0x80200000",
    ]
    if os.environ.get("AHA_SWAP_IMAGE"):
        args += [
            "-drive", f"file={os.environ['AHA_SWAP_IMAGE']},format=raw,if=none,id=swap",
            "-device", "virtio-blk-device,drive=swap,bus=virtio-mmio-bus.0",
        ]
    if disk is not None:
        args += [
            "-global", "virtio-mmio.force-legacy=true",
            "-drive", f"file={disk},format=raw,if=none,id=utdisk",
            "-device", "virtio-blk-device,drive=utdisk",
        ]
    with subprocess.Popen(
        args, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, bufsize=0,
    ) as qemu:
        try:
            read_prompt(qemu)
            for app, marker in cases:
                qemu.stdin.write(app.encode("ascii") + b"\r")
                output = read_prompt(qemu)
                results[app] = output
                if marker not in output or not re.search(
                    r"(?m)^Shell: Process \d+ exited with code 0\r?$", output
                ):
                    raise RuntimeError(f"{app} 未通过：\n{output}")
                if report_prefix:
                    for line in output.splitlines():
                        if line.startswith(report_prefix):
                            print(line)
                print(f"{app}: PASS")
        finally:
            qemu.kill()
    return results
