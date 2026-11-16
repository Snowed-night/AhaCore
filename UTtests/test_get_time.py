"""构建 UTcore 并通过 QEMU shell 验证 get_time 的 tick 换算与跨页写回。"""

import os
import re
import select
import subprocess
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
PROBE = "ch5b_gettime_probe"
CROSSPAGE = "ch5b_gettime_crosspage"
EXPECTED = 2.0
TOLERANCE = 0.15
CASE_TIMEOUT = 60
EXIT_ZERO = re.compile(r"(?m)^Shell: Process \d+ exited with code 0\r?$")


def build_kernel():
    """使用和手动启动相同的构建选项嵌入自有测例。"""
    subprocess.run(["make", "build", "BASE=1", "UT_TESTS=1"], cwd=ROOT, check=True)


def pump(qemu, output, deadline):
    """读一块串口输出追加到 output，返回是否读到了数据。"""
    remaining = deadline - time.monotonic()
    if remaining <= 0:
        return False
    ready, _, _ = select.select([qemu.stdout], [], [], remaining)
    if not ready:
        return False
    data = os.read(qemu.stdout.fileno(), 65536)
    if not data:
        return False
    output.extend(data)
    return True


def read_until(qemu, output, marker, timeout=CASE_TIMEOUT):
    """持续读取串口直到 output 中出现 marker，返回该 marker 到达的时刻。"""
    needle = marker.encode("ascii")
    deadline = time.monotonic() + timeout
    while needle not in output:
        if not pump(qemu, output, deadline):
            raise RuntimeError(
                f"等待 {marker} 超时：\n{output.decode(errors='replace')}"
            )
    return time.monotonic()


def check_output(app, output, marker):
    """断言输出里有成功标记且进程退出码为 0。"""
    text = output.decode("utf-8", errors="replace")
    for line in text.splitlines():
        if line.startswith(("GETTIME_", "CROSSPAGE ")):
            print(line)
    if "panicked at" in text:
        raise RuntimeError(f"{app} 触发内核 panic：\n{text}")
    if marker not in text or not EXIT_ZERO.search(text):
        raise RuntimeError(f"{app} 未通过：\n{text}")
    print(f"{app}: PASS")
    return text


def run_case(qemu, app, marker):
    """跑一个不需要额外计时的测例。"""
    output = bytearray()
    qemu.stdin.write(app.encode("ascii") + b"\r")
    read_until(qemu, output, ">> ")
    return check_output(app, output, marker)


def run_timed(qemu):
    """跑计时探针，用宿主的 monotonic 时钟核对探针自报的 2 秒。"""
    output = bytearray()
    qemu.stdin.write(PROBE.encode("ascii") + b"\r")
    begin = read_until(qemu, output, "GETTIME_BEGIN")
    end = read_until(qemu, output, "GETTIME_END")
    read_until(qemu, output, ">> ")
    check_output(PROBE, output, "GETTIME PASS")

    elapsed = end - begin
    print(f"宿主计时：{elapsed:.3f} s（期望 {EXPECTED:.2f} ± {TOLERANCE:.2f} s）")
    if abs(elapsed - EXPECTED) > TOLERANCE:
        raise RuntimeError(
            "内核自报的 2 秒与宿主时钟不符："
            f"宿主 {elapsed:.3f} s。换算偏快时该值会明显偏小（按 12.5 MHz 计算约"
            "为 1.6 s），检查 config.rs 的 CLOCK_FREQ 与 timer.rs 的换算。"
        )


def run_tests():
    """依次跑基础回归、计时探针和跨页写回探针。"""
    args = [
        "qemu-system-riscv64", "-machine", "virt", "-nographic",
        "-bios", "bootloader/rustsbi-qemu.bin", "-device",
        "loader,file=os/target/riscv64gc-unknown-none-elf/release/os.bin,addr=0x80200000",
    ]
    with subprocess.Popen(
        args, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT, bufsize=0,
    ) as qemu:
        try:
            read_until(qemu, bytearray(), ">> ")
            run_case(qemu, "ch5b_usertest", "Basic usertests passed!")
            run_timed(qemu)
            run_case(qemu, CROSSPAGE, "CROSSPAGE PASS")
        finally:
            qemu.kill()


if __name__ == "__main__":
    build_kernel()
    run_tests()
