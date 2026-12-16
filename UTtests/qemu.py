"""构建 AhaCore 并通过 QEMU shell 运行用户态回归测试。

相比原实现增强（全部向下兼容）：

* 超时从硬编码 20s 改为可配置：默认读取环境变量 ``AHA_QEMU_TIMEOUT``（缺省 20），
  并支持 ``run_tests(..., timeout=...)`` / ``run_app(..., timeout=...)`` 按测例覆盖；
* 流式读取串口时实时匹配 ``[INPUT] <tag> key=<c>``，捕获后**仅写入单字节**
  ``<c>``（严禁附带 ``\\r`` 或 ``\\n``），避免污染后续 ``user_shell`` 提示符同步；
* 检测 ``panicked at``（大小写不敏感），一旦出现即标记本次启动连坐判负；
* 新增 ``run_app()``：每个测例独立冷启动 QEMU，并支持 ``[RETRY]`` 相位重试。
"""

import os
import re
import select
import subprocess
import time
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
PROMPT = b">> "

#: 默认单测例超时（秒），可用环境变量 AHA_QEMU_TIMEOUT 覆盖。
DEFAULT_TIMEOUT = float(os.environ.get("AHA_QEMU_TIMEOUT", "20"))

#: 规格书建议的单测例超时（秒）。
CASE_TIMEOUTS = {
    "ch5b_usertest": 90,
    "ch5b_cow_suite": 120,
    "ch5b_mlfq_stage2": 120,
    "ch5b_mlfq_stage3": 120,
    "ch5b_lab1_perf": 300,
}

INPUT_RE = re.compile(rb"\[INPUT\] ([A-Z0-9_]+) key=(\S)")
PANIC_RE = re.compile(rb"panicked at", re.IGNORECASE)
RETRY_RE = re.compile(rb"\[RETRY\] ([A-Z0-9_]+)\.([A-Z0-9_]+)? reason=(\S+)")


def timeout_for(app, override=None):
    """返回某测例的超时秒数：显式覆盖 > 建议表 > 默认值。"""
    if override is not None:
        return float(override)
    if app in CASE_TIMEOUTS:
        return float(CASE_TIMEOUTS[app])
    return DEFAULT_TIMEOUT


def build_kernel(base=1, extra_env=None):
    """使用和手动启动相同的构建选项嵌入自有测例。"""
    env = dict(os.environ)
    if extra_env:
        env.update({k: str(v) for k, v in extra_env.items()})
    subprocess.run(
        ["make", "build", f"BASE={base}", "UT_TESTS=1"],
        cwd=ROOT,
        check=True,
        env=env,
    )


def qemu_command(kernel=None):
    """评测器自己拼的 QEMU 启动行（不依赖 ``make run``）。

    ``kernel`` 可指定预编译基线二进制路径（OJ 基线对照用）。
    """
    kernel = kernel or "os/target/riscv64gc-unknown-none-elf/release/os.bin"
    return [
        "qemu-system-riscv64",
        "-machine",
        "virt",
        "-nographic",
        *([
            "-drive", f"file={os.environ['AHA_SWAP_IMAGE']},format=raw,if=none,id=swap",
            "-device", "virtio-blk-device,drive=swap,bus=virtio-mmio-bus.0",
        ] if os.environ.get("AHA_SWAP_IMAGE") else []),
        "-bios",
        "bootloader/rustsbi-qemu.bin",
        "-device",
        f"loader,file={kernel},addr=0x80200000",
    ]


class QemuSession:
    """一次 QEMU 冷启动会话。"""

    def __init__(self, timeout=DEFAULT_TIMEOUT, kernel=None):
        self.timeout = float(timeout)
        self.kernel = kernel
        self.proc = None
        self.answered = 0
        self.panicked = False

    def __enter__(self):
        self.proc = subprocess.Popen(
            qemu_command(self.kernel),
            cwd=ROOT,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
            bufsize=0,
        )
        return self

    def __exit__(self, *_):
        if self.proc is not None:
            self.proc.kill()
            self.proc.wait(timeout=5)
            self.proc = None
        return False

    def _drain(self, buf):
        """处理新增数据中的 [INPUT] 请求与 panic 检测。"""
        raw = bytes(buf)
        matches = INPUT_RE.findall(raw)
        while self.answered < len(matches):
            key = matches[self.answered][1]
            # 严禁附带 \r 或 \n：sys_read 只支持 len == 1
            self.proc.stdin.write(key)
            self.answered += 1
        if PANIC_RE.search(raw):
            self.panicked = True

    def read_prompt(self, timeout=None):
        """读取一条 shell 命令的完整串口输出，超时后报告已有输出。"""
        limit = self.timeout if timeout is None else float(timeout)
        output = bytearray()
        deadline = time.monotonic() + limit
        while (remaining := deadline - time.monotonic()) > 0:
            ready, _, _ = select.select([self.proc.stdout], [], [], min(remaining, 0.2))
            if not ready:
                self._drain(output)
                continue
            data = os.read(self.proc.stdout.fileno(), 65536)
            if not data:
                break
            output.extend(data)
            self._drain(output)
            if output.endswith(PROMPT):
                return output.decode("utf-8", errors="replace")
        raise RuntimeError(
            f"等待 QEMU shell 提示符失败：\n{output.decode(errors='replace')}"
        )

    def send(self, app):
        """向 user_shell 发送一条测例命令。"""
        self.proc.stdin.write(app.encode("ascii") + b"\r")


def read_prompt(qemu, timeout=None):
    """兼容旧接口：读取一条 shell 命令的完整串口输出。"""
    output = bytearray()
    deadline = time.monotonic() + (DEFAULT_TIMEOUT if timeout is None else timeout)
    while (remaining := deadline - time.monotonic()) > 0:
        ready, _, _ = select.select([qemu.stdout], [], [], remaining)
        if not ready:
            break
        data = os.read(qemu.stdout.fileno(), 65536)
        if not data:
            break
        output.extend(data)
        for match in INPUT_RE.finditer(bytes(output)):
            # 仅写入单字节 key，严禁附带 \r 或 \n
            qemu.stdin.write(match.group(2))
        if output.endswith(PROMPT):
            return output.decode("utf-8", errors="replace")
    raise RuntimeError(
        f"等待 QEMU shell 提示符失败：\n{output.decode(errors='replace')}"
    )


def run_tests(cases, *, report_prefix=None, base=1, timeout=None, extra_env=None):
    """在同一个 QEMU 会话里顺序运行全部测例（保持原有行为）。"""
    build_kernel(base, extra_env)
    results = {}
    with QemuSession(timeout=timeout_for("", timeout)) as session:
        try:
            session.read_prompt()
            for app, marker in cases:
                session.send(app)
                output = session.read_prompt(timeout_for(app, timeout))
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
            pass
    return results


def run_app(app, *, base=2, timeout=None, extra_env=None, build=False, retries=0, kernel=None):
    """独立冷启动 QEMU 运行单个测例。

    返回 ``(output, meta)``；``meta`` 含 ``panicked``、``retries``、``exit_ok``。
    若测例输出 ``[RETRY] ... reason=...``，自动冷重启重跑，最多 ``retries`` 次。
    ``kernel`` 可指定预编译基线二进制（此时不应再 ``build``）。
    """
    if build:
        build_kernel(base, extra_env)
    attempts = 0
    last_output = ""
    while True:
        attempts += 1
        with QemuSession(timeout=timeout_for(app, timeout), kernel=kernel) as session:
            session.read_prompt()
            session.send(app)
            try:
                output = session.read_prompt(timeout_for(app, timeout))
            except RuntimeError as error:
                output = str(error)
            meta = {
                "panicked": session.panicked,
                "exit_ok": bool(
                    re.search(r"(?m)^Shell: Process \d+ exited with code 0\r?$", output)
                ),
                "exit_code": _exit_code(output),
                "attempts": attempts,
            }
        last_output = output
        retry = RETRY_RE.search(output.encode("utf-8", errors="replace"))
        if retry and attempts <= retries:
            continue
        meta["retries"] = attempts - 1
        return last_output, meta


def _exit_code(output):
    match = re.search(r"Shell: Process \d+ exited with code (-?\d+)", output)
    return int(match.group(1)) if match else None
