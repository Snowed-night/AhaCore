"""冷启动 QEMU、运行 AhaCore 用户态测例并保留串口诊断。"""

import os
import re
import select
import subprocess
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PROMPT = b">> "
DEFAULT_TIMEOUT = float(os.environ.get("AHA_QEMU_TIMEOUT", "20"))
INPUT_RE = re.compile(rb"\[INPUT\] ([A-Z0-9_]+) key=(\S)")
PANIC_RE = re.compile(rb"panicked at", re.IGNORECASE)
RETRY_RE = re.compile(r"^\[RETRY\] .* reason=", re.MULTILINE)
EXIT_RE = re.compile(r"^Shell: Process \d+ exited with code (-?\d+)\r?$", re.MULTILINE)


def build_kernel(base=1, chapter=5, extra_env=None):
    """构建指定章节的内核与官方测例。"""
    env = os.environ.copy()
    env.update(extra_env or {})
    subprocess.run(
        ["make", "build", f"BASE={base}", f"CHAPTER={chapter}", "UT_TESTS=1", "OFFLINE=1"],
        cwd=ROOT, check=True, env=env,
    )


def qemu_command(kernel=None, disk=None):
    """用一个 hart 启动预编译内核，可选择挂载 raw 磁盘。"""
    kernel = kernel or "os/target/riscv64gc-unknown-none-elf/release/os.bin"
    command = [
        "qemu-system-riscv64", "-machine", "virt", "-smp", "1",
        "-accel", "tcg,thread=single", "-nographic", "-monitor", "none",
        "-bios", "bootloader/rustsbi-qemu.bin", "-device",
        f"loader,file={kernel},addr=0x80200000",
    ]
    if os.environ.get("AHA_SWAP_IMAGE"):
        command += [
            "-drive", f"file={os.environ['AHA_SWAP_IMAGE']},format=raw,if=none,id=swap",
            "-device", "virtio-blk-device,drive=swap,bus=virtio-mmio-bus.0",
        ]
    if disk is not None:
        command += [
            "-global", "virtio-mmio.force-legacy=true",
            "-drive", f"file={disk},format=raw,if=none,id=course_disk,cache=writeback",
            "-device", "virtio-blk-device,drive=course_disk",
        ]
    return command


class QemuSession:
    """一次可关闭的 QEMU 会话。"""

    def __init__(self, timeout=DEFAULT_TIMEOUT, kernel=None, disk=None, case_key=None, seed=None):
        self.timeout = timeout
        self.command = qemu_command(kernel, disk)
        self.case_key = case_key.encode("ascii") if case_key is not None else None
        if self.case_key is not None and len(self.case_key) != 1:
            raise ValueError("case_key must be one ASCII byte")
        self.seed = 37 if seed is None else seed
        self.proc = None

    def __enter__(self):
        self.proc = subprocess.Popen(
            self.command, cwd=ROOT, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT, bufsize=0,
        )
        return self

    def __exit__(self, *_):
        if self.proc.poll() is None:
            self.proc.terminate()
        try:
            self.proc.wait(timeout=5)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()
        self.proc.stdin.close()
        self.proc.stdout.close()

    def send(self, app):
        self.proc.stdin.write(app.encode("ascii") + b"\r")

    def read_prompt(self):
        """返回串口输出及是否到达下一提示符。"""
        output = bytearray()
        handled = 0
        deadline = time.monotonic() + self.timeout
        while (remaining := deadline - time.monotonic()) > 0:
            ready, _, _ = select.select([self.proc.stdout], [], [], remaining)
            if not ready:
                break
            chunk = os.read(self.proc.stdout.fileno(), 65536)
            if not chunk:
                break
            output.extend(chunk)
            matches = list(INPUT_RE.finditer(output, handled))
            for match in matches:
                tag, key = match.groups()
                if tag == b"LAB3_SEED":
                    key = f"{self.seed:08x}".encode("ascii")
                elif tag in (b"LAB2_CASE", b"LAB3_CASE") and self.case_key is not None:
                    key = self.case_key
                self.proc.stdin.write(key)
                handled = match.end()
            if output.endswith(PROMPT):
                return output.decode("utf-8", errors="replace"), True
            if PANIC_RE.search(output):
                break
        return output.decode("utf-8", errors="replace"), False


def run_app(app, *, base=1, chapter=8, timeout=None, extra_env=None, build=False,
            retries=0, kernel=None, disk=None, case_key=None, seed=None):
    """独立冷启动。子项选择仅回应官方 LAB2_CASE/LAB3_CASE 请求。"""
    if build:
        build_kernel(base, chapter, extra_env)
    for attempt in range(retries + 1):
        with QemuSession(timeout or DEFAULT_TIMEOUT, kernel, disk, case_key, seed) as session:
            output, booted = session.read_prompt()
            complete = False
            if booted:
                session.send(app)
                output, complete = session.read_prompt()
        match = EXIT_RE.search(output)
        exit_code = int(match[1]) if match else None
        meta = {
            "panicked": "panicked at" in output.lower(),
            "exit_ok": complete and exit_code == 0,
            "exit_code": exit_code,
            "timed_out": not complete,
            "stage": "run" if booted else "boot",
            "attempts": attempt + 1,
            "retries": attempt,
        }
        if not RETRY_RE.search(output):
            break
    return output, meta


def run_tests(cases, *, report_prefix=None, base=1, chapter=5, timeout=None,
              extra_env=None, disk=None, rebuild=True, kernel=None):
    """兼容旧验收入口，独立验证每个程序的串口标记和退出码。"""
    if rebuild and kernel is None:
        build_kernel(base, chapter, extra_env)
    results = {}
    for app, marker in cases:
        output, meta = run_app(app, timeout=timeout, disk=disk, kernel=kernel)
        results[app] = output
        if meta["panicked"] or not meta["exit_ok"] or marker not in output.splitlines():
            raise RuntimeError(f"{app} 未通过：\n{output}")
        if report_prefix:
            for line in output.splitlines():
                if line.startswith(report_prefix):
                    print(line)
        print(f"{app}: PASS")
    return results
