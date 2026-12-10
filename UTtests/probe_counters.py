#!/usr/bin/env python3
"""一次性前置探测：U 态 rdtime/rdcycle/rdinstret 可用性与 TCG 增量语义。

用法（仓库根目录）：
    python3 UTtests/probe_counters.py [--icount] [--runs 3]
"""

import argparse
import os
import re
import select
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
PROMPT = b">> "
APP = "ch5b_counter_probe"


def build():
    env = dict(os.environ)
    env.setdefault("CARGO_NET_OFFLINE", "false")
    subprocess.run(
        ["make", "build", "BASE=2", "UT_TESTS=1"],
        cwd=ROOT,
        check=True,
        env=env,
    )


def qemu_args(icount: bool):
    args = [
        "qemu-system-riscv64",
        "-machine",
        "virt",
        "-nographic",
        "-m",
        "512M",
        "-smp",
        "1",
        "-bios",
        "bootloader/rustsbi-qemu.bin",
        "-device",
        "loader,file=os/target/riscv64gc-unknown-none-elf/release/os.bin,addr=0x80200000",
    ]
    if icount:
        args[1:1] = ["-accel", "tcg,thread=single"]
        args += ["-icount", "shift=0,align=off,sleep=off"]
    return args


def run_once(icount: bool, timeout: float = 60.0):
    proc = subprocess.Popen(
        qemu_args(icount),
        cwd=ROOT,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        bufsize=0,
    )
    out = bytearray()
    try:
        deadline = time.monotonic() + timeout
        sent = False
        while (remaining := deadline - time.monotonic()) > 0:
            ready, _, _ = select.select([proc.stdout], [], [], min(remaining, 0.5))
            if ready:
                data = os.read(proc.stdout.fileno(), 65536)
                if not data:
                    break
                out.extend(data)
            text = out.decode("utf-8", errors="replace")
            if not sent and text.count(">> ") >= 1:
                proc.stdin.write(APP.encode("ascii") + b"\r")
                sent = True
            if "PROBE PASS" in text or "exited with code" in text:
                # 再等一小段收集尾部
                time.sleep(0.4)
                ready, _, _ = select.select([proc.stdout], [], [], 0.4)
                if ready:
                    out.extend(os.read(proc.stdout.fileno(), 65536))
                break
    finally:
        proc.kill()
        proc.wait(timeout=5)
    return out.decode("utf-8", errors="replace")


def summarize(text):
    killed = "IllegalInstruction" in text or "exited with code -3" in text
    spins = re.findall(
        r"PROBE spin n=(\d+) acc=(\d+) dtime=(\d+) dcycle=(\d+) dinstret=(\d+)", text
    )
    first = re.findall(r"PROBE first time=(\d+) cycle=(\d+) instret=(\d+)", text)
    ratio = re.findall(r"PROBE ratio .*", text)
    return {
        "u_mode_killed": killed,
        "spin": spins,
        "first": first,
        "ratio": ratio,
        "pass": "PROBE PASS" in text,
    }


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--icount", action="store_true")
    ap.add_argument("--runs", type=int, default=3)
    ap.add_argument("--no-build", action="store_true")
    args = ap.parse_args()

    if not args.no_build:
        build()

    print(f"=== probe icount={args.icount} runs={args.runs} ===")
    all_spin = []
    for i in range(args.runs):
        text = run_once(args.icount)
        info = summarize(text)
        print(f"--- run {i + 1}: killed={info['u_mode_killed']} pass={info['pass']}")
        for s in info["spin"]:
            print("    spin", s)
            all_spin.append(s)
        for r in info["ratio"]:
            print("   ", r)
        if info["u_mode_killed"]:
            print("    !! U 态计数器访问被拦截（IllegalInstruction）")
            break
    if len(all_spin) >= 2:
        keys = ["dtime", "dcycle", "dinstret"]
        for idx, key in enumerate(keys):
            vals = [int(s[2 + idx]) for s in all_spin]
            print(f"{key}: {vals}  identical={len(set(vals)) == 1}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
