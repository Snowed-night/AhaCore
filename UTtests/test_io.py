"""Run the original Lab 4 probes or grade a single stage."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from fs_lab4 import Evidence, Image, fixture
from lab4_samples import sample_a, sample_b
from qemu import build_kernel


def legacy():
    with TemporaryDirectory(prefix="lab4-legacy-") as temporary:
        root = Path(temporary)
        ctx = Evidence(root / "logs")
        counts = {}
        for mode in ("A", "B", "C"):
            build_kernel(chapter=8, extra_env={"LOG": "", "UTCORE_IO_MODE": mode, "UTCORE_IO_TEST": ""})
            disk = fixture(ctx.fixture_path, "empty", root / f"legacy-{mode}.img")
            _, reason = ctx.guest(f"mode-{mode}", "ch5b_fs_write", disk, marker="FS_WRITE PASS")
            if reason:
                raise RuntimeError(f"legacy write mode {mode}: {reason}")
            bulk = fixture(ctx.fixture_path, "bulk", root / f"mode-{mode}.img")
            row, reason = sample_a(ctx, bulk, 37)
            if reason or row["virtio_max_batch_per_notify"] != (5 if mode == "C" else 1):
                raise RuntimeError(f"legacy mode {mode}: {reason or 'notify groups'}")
            if mode == "C" and not row["virtio_desc_backpressure_cnt"]:
                raise RuntimeError("legacy C descriptor pressure")
            counts[mode] = (row["virtio_notify_cnt"], sum(
                row[f"virtio_{kind}_publishes"] for kind in ("read", "write", "flush")
            ))
        if len({counts[mode][1] for mode in counts}) != 1 or not counts["C"][0] < counts["A"][0] == counts["B"][0]:
            raise RuntimeError(f"legacy mode comparison: {counts}")

        _, reason = ctx.guest("parallel", "ch5b_fs_parallel", disk, marker="FS_PARALLEL PASS")
        if reason:
            raise RuntimeError(f"legacy parallel: {reason}")
        hot = fixture(ctx.fixture_path, "hot", root / "legacy-hot.img")
        row, reason = sample_b(ctx, hot, Image(hot).file("hot")[2][0], 2)
        if reason or row["target_reads"] != 1:
            raise RuntimeError(f"legacy read merge: {reason or 'wrong publish count'}")

        order = fixture(ctx.fixture_path, "empty", root / "legacy-order.img")
        _, reason = ctx.guest("order", "ch5b_fs_read_after_write", order, marker="FS_READ_AFTER_WRITE PASS")
        if reason:
            raise RuntimeError(f"legacy order: {reason}")
        build_kernel(chapter=8, extra_env={"LOG": "", "UTCORE_IO_MODE": "C", "UTCORE_IO_TEST": "fail"})
        _, reason = ctx.guest("fault", "ch5b_fs_fault", disk, marker="FS_FAULT PASS")
        if reason:
            raise RuntimeError(f"legacy fault: {reason}")
        print("I/O mode: (notifications, requests)", counts)


def main():
    from grade_lab4 import ITEMS

    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--legacy-only", action="store_true")
    mode.add_argument("--stage", type=int, choices=(1, 2, 3))
    parser.add_argument("--baseline-json", default=os.environ.get("OJ_BASELINE"))
    args = parser.parse_args()
    if args.stage is None:
        legacy()
        return
    keys = [key for key in ITEMS if key.startswith(f"IO_STAGE{args.stage}.")]
    with TemporaryDirectory(prefix="lab4-stage-") as temp:
        report = Path(temp) / "grade.json"
        command = [sys.executable, "UTtests/grade_lab4.py", "--only", *keys, "--output", str(report)]
        if args.baseline_json:
            command += ["--baseline-json", args.baseline_json]
        subprocess.run(command, check=True)
        score = json.loads(report.read_text())["auto_score"]
        if score != 25:
            raise SystemExit(f"IO_STAGE{args.stage}: {score}/25")
        print(f"IO_STAGE{args.stage}: 25/25")


if __name__ == "__main__":
    main()
