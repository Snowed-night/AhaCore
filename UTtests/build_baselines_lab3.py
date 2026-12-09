"""Build and measure the official Lab 3 FIFO and direct-write baseline."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import fs_lab3
from gradelib import git_commit
from qemu import ROOT, build_kernel, qemu_command

UPSTREAM_START = "539dd4ca6ea30c45d36e0e509f02ae661e787834"
KERNEL = ROOT / "os/target/riscv64gc-unknown-none-elf/release/os.bin"
OFFICIAL_SOURCES = {
    "easy-fs/src/durable.rs": "61a6238ef3d01128eeecb7a9a2328898ce39af77dd1cd86280e8867e6242ba1a",
    "easy-fs/src/lib.rs": "f695329d0f2ecff8b200b5cf69ab5f6fee433186a3d30fcc7fd1967871f5dc73",
    "os/src/fs/durable.rs": "c7c8877eb91093bc4b6277afc39e93f8f86aa52b72a66366ca4f96d6c5202997",
    "os/src/fs/mod.rs": "d2c0de0bb4322b61089424823d5a198e2ec587c9dfc1d18aac13229c5f60f7c1",
    "os/src/syscall/fs.rs": "5e6e421aeef768d829896c1b276ed10d082c7ce24644e0bc03698101c3435f70",
}
BUILD_ENV = {"FS_CACHE": "fifo", "FS_WAL": "off", "FS_LINKS": "0", "LOG": ""}


def check_starter():
    for name, expected in OFFICIAL_SOURCES.items():
        path = ROOT / name
        if not path.is_file() or path.is_symlink() or fs_lab3.sha256(path) != expected:
            raise ValueError(f"baseline requires the official lab3 starter: {name}")


def validate(cache, wal):
    if not isinstance(cache.get("dev_read_blocks"), int) or cache["dev_read_blocks"] < 112:
        raise ValueError("FIFO baseline read fewer than the required 112 blocks")
    if wal.get("dev_flushes") != 1 or not wal.get("dev_write_blocks", 0):
        raise ValueError("direct-write baseline did not complete a write and one flush")
    if wal.get("journal_header_writes", 0) != 0:
        raise ValueError("direct-write baseline wrote a journal commit header")


def build(out, reps):
    from lab3_samples import sample_cache, sample_wal

    check_starter()
    if len(os.sched_getaffinity(0)) != 1:
        raise ValueError("the official baseline must run on a single CPU")
    out.mkdir(parents=True, exist_ok=True)
    build_kernel(chapter=8, extra_env=BUILD_ENV)
    fixture_binary = Path(fs_lab3.fixture_binary()).resolve()
    with tempfile.TemporaryDirectory(prefix="lab3-baseline-") as name:
        scratch = Path(name)
        kernel = scratch / "baseline_lab3_fifo.bin"
        shutil.copyfile(KERNEL, kernel)
        mothers = {kind: scratch / f"{kind}.img" for kind in ("hot", "wal")}
        for kind, image in mothers.items():
            fs_lab3.fixture(fixture_binary, kind, image)
        cache, wal = [], []
        for rep in range(1, reps + 1):
            logs = out / "serial" / f"rep{rep:02}"
            logs.mkdir(parents=True, exist_ok=True)
            ctx = fs_lab3.Evidence(logs, fixture_path=fixture_binary, kernel=kernel, cargo_env=BUILD_ENV)
            disks = {kind: scratch / f"{kind}-run.img" for kind in mothers}
            for kind, image in mothers.items():
                shutil.copyfile(image, disks[kind])
            cache_row, cache_reason = sample_cache(ctx, disks["hot"])
            wal_row, wal_reason = sample_wal(ctx, disks["wal"])
            if cache_reason or wal_reason:
                raise ValueError(f"rep {rep} failed (cache={cache_reason!r}, wal={wal_reason!r}); see {logs}")
            validate(cache_row, wal_row)
            cache.append({**cache_row, "rep": rep})
            wal.append({**wal_row, "rep": rep})
            print(f"rep {rep}: FIFO reads={cache_row['dev_read_blocks']}, "
                  f"direct writes={wal_row['dev_write_blocks']}, flushes={wal_row['dev_flushes']}",
                  flush=True)
        report = {
            "format": 1,
            "source": f"lab3@{UPSTREAM_START}",
            "source_commit": os.getenv("OJ_SOURCE_COMMIT") or git_commit(),
            "official_source_sha256": OFFICIAL_SOURCES,
            "env": fs_lab3.environment(),
            "binary_sha256": fs_lab3.sha256(kernel),
            "fixture_binary_sha256": fs_lab3.sha256(fixture_binary),
            "fixture_sha256": {kind: fs_lab3.sha256(image) for kind, image in mothers.items()},
            "qemu": qemu_command("<kernel>", "<disk>"),
            "reps": reps,
            "seed": 37,
            "build_env": BUILD_ENV,
            "cache": cache,
            "wal": wal,
        }
        canonical = json.dumps(report, sort_keys=True, ensure_ascii=False, separators=(",", ":"),
                               allow_nan=False).encode()
        report["baseline_id"] = hashlib.sha256(canonical).hexdigest()
        report_file = scratch / "baseline_lab3_fifo.json"
        report_file.write_text(json.dumps(report, indent=2, ensure_ascii=False, allow_nan=False) + "\n",
                               encoding="utf-8")
        for source in (kernel, report_file):
            pending = out / (source.name + ".tmp")
            shutil.copyfile(source, pending)
            pending.replace(out / source.name)
    print(f"baseline_id={report['baseline_id']}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out-dir", type=Path, required=True)
    parser.add_argument("--reps", type=int, default=5)
    args = parser.parse_args()
    if args.reps < 1:
        parser.error("--reps must be positive")
    try:
        build(args.out_dir.resolve(), args.reps)
    except (OSError, subprocess.SubprocessError, ValueError) as error:
        parser.exit(1, f"baseline: {error}\n")


if __name__ == "__main__":
    main()
