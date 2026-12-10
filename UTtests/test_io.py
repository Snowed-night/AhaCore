"""Run the original Lab 4 probes or grade a single stage."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory

from fs_lab4 import Evidence, fixture
from qemu import build_kernel


def legacy():
    with TemporaryDirectory(prefix="lab4-legacy-") as temporary:
        root = Path(temporary)
        ctx = Evidence(root / "logs")
        counts = {}
        for mode in ("A", "B", "C"):
            build_kernel(chapter=8, extra_env={"LOG": "DEBUG", "UTCORE_IO_MODE": mode, "UTCORE_IO_TEST": ""})
            disk = fixture(ctx.fixture_path, "empty", root / f"legacy-{mode}.img")
            parsed, reason = ctx.guest(f"mode-{mode}", "ch5b_fs_write", disk, marker="FS_WRITE PASS")
            groups = [int(match) for match in re.findall(r"notify requests=(\d+)", parsed.raw)]
            if reason or not groups or max(groups) != (5 if mode == "C" else 1):
                raise RuntimeError(f"legacy mode {mode}: {reason or 'notify groups'}")
            if mode == "C" and "descriptor wait free=1 pending=" not in parsed.raw:
                raise RuntimeError("legacy C descriptor pressure")
            counts[mode] = (len(groups), sum(groups))
        if len({counts[mode][1] for mode in counts}) != 1 or not counts["C"][0] < counts["A"][0] == counts["B"][0]:
            raise RuntimeError(f"legacy mode comparison: {counts}")
        order = fixture(ctx.fixture_path, "empty", root / "legacy-order.img")
        _, reason = ctx.guest("order", "ch5b_fs_read_after_write", order, marker="FS_READ_AFTER_WRITE PASS")
        if reason:
            raise RuntimeError(f"legacy order: {reason}")
        for mode, app, marker in (("1", "parallel", "FS_PARALLEL PASS"), ("fail", "fault", "FS_FAULT PASS")):
            build_kernel(chapter=8, extra_env={"LOG": "DEBUG", "UTCORE_IO_MODE": "C", "UTCORE_IO_TEST": mode})
            parsed, reason = ctx.guest(app, f"ch5b_fs_{app}", disk, marker=marker)
            shared = re.findall(r"coalesced block=(\d+)", parsed.raw)
            if reason or not shared or (mode == "1" and not any(
                len(re.findall(rf"read submit block={sector}\b", parsed.raw)) == 1 for sector in shared
            )):
                raise RuntimeError(f"legacy {app}: {reason or 'missing merged read'}")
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
