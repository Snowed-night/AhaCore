"""新 Lab2 的交换盘仅用于本次 QEMU 进程，退出后自动清理。"""
import argparse
import os
import re
import tempfile
import subprocess
from pathlib import Path

import qemu


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fifo", action="store_true", help="运行 FIFO 对照组")
    args = parser.parse_args()
    os.environ["VM_POLICY"] = "fifo" if args.fifo else "clock"
    with tempfile.TemporaryDirectory() as work:
        image = Path(work) / "swap.img"
        with image.open("wb") as disk:
            disk.write(b"AhaCore-SWAP-v1")
            disk.truncate(2049 * 4096)
        os.environ["AHA_SWAP_IMAGE"] = str(image)
        root = Path(work)
        disk = None
        if (qemu.ROOT / "easy-fs-fuse").exists():
            (root / "empty").mkdir()
            subprocess.run(["cargo", "run", "--manifest-path",
                            str(qemu.ROOT / "easy-fs-fuse/Cargo.toml"), "--",
                            "-s", str(root / "empty") + "/", "-t", work + "/"], check=True)
            disk = root / "fs.img"
        result = qemu.run_tests([("ch5b_vm", "VM_TEST PASS")], base=1, chapter=8, disk=disk)
        trace = re.search(r"VM_TRACE chances=(\d+) hot_reloads=(\d+)", result["ch5b_vm"])
        if not trace:
            raise RuntimeError("缺少置换轨迹")
        chances, reloads = map(int, trace.groups())
        if (args.fifo and (chances, reloads) != (0, 1)) or (
            not args.fifo and (chances < 64 or reloads != 0)
        ):
            raise RuntimeError(trace.group())
        print(trace.group())


if __name__ == "__main__":
    main()
