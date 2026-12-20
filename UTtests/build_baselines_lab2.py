"""在官方 lab2 起点编译一次轮询基线，采集绑核对照。"""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil

from grade_lab2 import fingerprint, perf_key
from gradelib import parse_output
from qemu import build_kernel, run_app


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out-dir", type=Path, required=True)
    parser.add_argument("--reps", type=int, default=5)
    parser.add_argument("--kernel", type=Path, help="复测已有官方基线")
    args = parser.parse_args()
    if args.reps < 1:
        parser.error("--reps must be positive")
    cpu_set = fingerprint()
    if len(cpu_set["cores"]) != 1:
        parser.error("baseline must be bound to one physical core")
    args.out_dir.mkdir(parents=True, exist_ok=True)
    dst = args.out_dir / "baseline_lab2_poll.bin"
    if not args.kernel:
        for var in ("PIPE_MODE", "PIPE_COPY"):
            os.environ.pop(var, None)
        build_kernel(chapter=8, extra_env={"PIPE_MODE": "poll", "PIPE_COPY": "byte"})
        kernel = Path("os/target/riscv64gc-unknown-none-elf/release/os.bin")
    else:
        kernel = args.kernel
    if kernel.resolve() != dst.resolve():
        shutil.copyfile(kernel, dst)
    rows = []
    for rep in range(args.reps):
        for selector, expected in [
            ("1", {("perf.a", "poll")}), ("3", {("perf.c", 512), ("perf.c", 4096)}),
        ]:
            output, meta = run_app("ch5b_lab2_perf", kernel=dst.resolve(), case_key=selector, timeout=60)
            log = args.out_dir / f"baseline-{rep + 1}-{selector}.log"
            log.write_text(output)
            metrics = parse_output(output).metrics
            if meta["panicked"] or not meta["exit_ok"] or {perf_key(r) for r in metrics} != expected:
                raise RuntimeError(f"baseline sample failed: {log}")
            if len(metrics) != len(expected) or any(row.get("data_ok") != 1 for row in metrics):
                raise RuntimeError(f"invalid baseline evidence: {log}")
            rows.extend({**row, "rep": rep + 1} for row in metrics)
    report = {
        "source": "lab2@bd13dda6",
        "environment": cpu_set,
        "kernel_sha256": hashlib.sha256(dst.read_bytes()).hexdigest(),
        "samples": rows,
    }
    (args.out_dir / "baseline_lab2_poll.json").write_text(
        json.dumps(report, ensure_ascii=False, indent=2, allow_nan=False) + "\n"
    )
    print(f"baseline samples={len(rows)} sha256={report['kernel_sha256']}")


if __name__ == "__main__":
    main()
