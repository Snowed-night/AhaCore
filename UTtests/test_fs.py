"""Run legacy filesystem probes or score one of the three required stages."""
import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory

from fs_lab3 import extensions as detect_extensions, fixture, fixture_binary
from qemu import ROOT, build_kernel, run_tests


def legacy(*, extensions=False, flat=False):
    with TemporaryDirectory(prefix="ahacore-fs-") as temp:
        disk = fixture(fixture_binary(), "empty", Path(temp) / "fs.img")
        build_kernel(chapter=8, extra_env={"FS_LINKS": str(int(detect_extensions()["E1"])), "LOG": ""})
        cases = [("ch5b_flat_fs_probe", "FLAT_FS PASS")] if flat else [
            ("ch5b_fs_write", "FS_WRITE PASS"), ("ch5b_fs_read", "FS_READ PASS")]
        if extensions:
            cases.extend([("ch5b_fs_extensions", "FS_EXTENSIONS PASS"),
                          ("ch5b_fs_extensions_read", "FS_EXTENSIONS_READ PASS")])
        run_tests(cases, disk=disk, rebuild=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--legacy-only", action="store_true")
    mode.add_argument("--stage", type=int, choices=(1, 2, 3))
    parser.add_argument("--extensions", action="store_true")
    parser.add_argument("--baseline-json", type=Path, default=os.environ.get("OJ_BASELINE"))
    args = parser.parse_args()
    if args.stage is None:
        legacy(extensions=args.extensions)
        return
    if args.extensions:
        parser.error("--extensions applies to the legacy run")
    from grade_lab3 import ITEMS

    with TemporaryDirectory(prefix="ahacore-fs-stage-") as temp:
        report = Path(temp) / "grade.json"
        selected = [key for key in ITEMS if key.startswith(f"FS_STAGE{args.stage}.")]
        command = [sys.executable, "UTtests/grade_lab3.py", "--output", str(report), "--only", *selected]
        if args.baseline_json:
            command += ["--baseline-json", str(args.baseline_json)]
        subprocess.run(command, cwd=ROOT, check=True)
        result = json.loads(report.read_text())
        if result["auto_score"] != 25:
            raise SystemExit(f"FS_STAGE{args.stage}: {result['auto_score']}/25")
        print(f"FS_STAGE{args.stage}: 25/25")


if __name__ == "__main__":
    main()
