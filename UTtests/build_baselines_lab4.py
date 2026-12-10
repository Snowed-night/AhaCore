"""Build and measure the official Lab 4 serial-submit baseline."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

import fs_lab4
from gradelib import git_commit
from lab4_samples import sample_a, sample_b
from qemu import ROOT, build_kernel, qemu_command

UPSTREAM_START = "fff7aef7d7b76d4840fc98a4c02fc34fba21fa30"
STARTER_DISK_SHA256 = "93dc2a38e4721529dacf293981795ea5f08ca00fe4be3e2b7886f856145c15b2"
GUARDED_DISK_SHA256 = "e448d052a5a67e5890ed6da6fda3980e0134d7bb7ef8c060d5da9ed3b0e7b0b3"
KERNEL = ROOT / "os/target/riscv64gc-unknown-none-elf/release/os.bin"
ARTIFACT = "baseline_lab4_mode_a"
BUILD_ENV = {"UTCORE_IO_MODE": "A", "UTCORE_IO_TEST": "", "LOG": ""}
SEED = 37
READER_COUNTS = (1, 2, 4)


def check_starter():
    disk = ROOT / "os/src/disk.rs"
    if disk.is_symlink() or not disk.is_file():
        raise ValueError("baseline requires the official Lab 4 starter os/src/disk.rs")
    digest = fs_lab4.sha256(disk)
    if digest not in (STARTER_DISK_SHA256, GUARDED_DISK_SHA256):
        raise ValueError("baseline requires the official Lab 4 starter os/src/disk.rs")
    return digest


def validate_a(row):
    writes = row["virtio_write_publishes"]
    flushes = row["virtio_flush_publishes"]
    published = writes + flushes + row["virtio_read_publishes"]
    if not (
        row["io_mode"] == 0
        and row["bytes"] == 32 * 1024
        and row["reboot_ok"] == 1
        and writes > 0
        and flushes > 0
        and row["virtio_completed_cnt"] == published
        and row["virtio_notify_cnt"] == published
        and row["virtio_max_in_flight"] == 1
        and row["virtio_max_batch_per_notify"] == 1
        and row["virtio_free_desc_now"] == 16
    ):
        raise ValueError(f"invalid Mode A write baseline: {row}")


def validate_b(row, k):
    if not (
        row["k"] == k
        and row["logical_reads"] == k
        and row["target_reads"] == k
        and row["data_ok"] == 1
    ):
        raise ValueError(f"invalid unmerged read baseline for K={k}: {row}")


def collect(out, scratch, kernel, fixture_binary, reps):
    mothers = {kind: scratch / f"{kind}.img" for kind in ("bulk", "hot")}
    for kind, image in mothers.items():
        fs_lab4.fixture(fixture_binary, kind, image)
    sector = fs_lab4.Image(mothers["hot"]).file("hot")[2][0]
    disk = scratch / "run.img"
    a_rows, b_rows = [], []
    for rep in range(1, reps + 1):
        logs = out / "serial" / f"rep{rep:02d}"
        ctx = fs_lab4.Evidence(logs / "a", fixture_path=fixture_binary, kernel=kernel, cargo_env=BUILD_ENV)
        shutil.copyfile(mothers["bulk"], disk)
        a, reason = sample_a(ctx, disk, SEED)
        if reason or not a:
            raise ValueError(f"rep {rep} A failed: {reason or 'missing_sample'}; see {ctx.log_dir}")
        validate_a(a)
        a_rows.append({**a, "rep": rep, "seed": SEED, "log_dir": f"serial/rep{rep:02d}/a"})
        print(f"rep {rep}: writes={a['virtio_write_publishes']}, "
              f"flushes={a['virtio_flush_publishes']}, notifies={a['virtio_notify_cnt']}", flush=True)

        for k in READER_COUNTS:
            name = f"b-k{k}"
            ctx = fs_lab4.Evidence(logs / name, fixture_path=fixture_binary, kernel=kernel, cargo_env=BUILD_ENV)
            shutil.copyfile(mothers["hot"], disk)
            b, reason = sample_b(ctx, disk, sector, k)
            if reason or not b:
                raise ValueError(f"rep {rep} B K={k} failed: {reason or 'missing_sample'}; see {ctx.log_dir}")
            validate_b(b, k)
            b_rows.append({**b, "rep": rep, "sector": sector, "log_dir": f"serial/rep{rep:02d}/{name}"})
            print(f"rep {rep}: K={k}, target physical reads={b['target_reads']}", flush=True)
    return a_rows, b_rows, {kind: fs_lab4.sha256(image) for kind, image in mothers.items()}


def build(out, reps):
    disk_digest = check_starter()
    env = fs_lab4.environment()
    if len(env["cpuset"]) != 1:
        raise ValueError("the official baseline must run on a single CPU")
    out.mkdir(parents=True, exist_ok=True)
    build_kernel(chapter=8, extra_env=BUILD_ENV)
    fixture_binary = Path(fs_lab4.fixture_binary()).resolve()
    with tempfile.TemporaryDirectory(prefix="lab4-baseline-") as name:
        scratch = Path(name)
        kernel = scratch / f"{ARTIFACT}.bin"
        shutil.copyfile(KERNEL, kernel)
        a_rows, b_rows, fixtures = collect(out, scratch, kernel, fixture_binary, reps)
        report = {
            "format": 1,
            "source": f"lab4@{UPSTREAM_START}",
            "source_commit": os.getenv("OJ_SOURCE_COMMIT") or git_commit(),
            "official_source_sha256": {"os/src/disk.rs": STARTER_DISK_SHA256},
            "compiled_source_sha256": {"os/src/disk.rs": disk_digest},
            "env": env,
            "binary_sha256": fs_lab4.sha256(kernel),
            "bootloader_sha256": fs_lab4.sha256(ROOT / "bootloader/rustsbi-qemu.bin"),
            "fixture_binary_sha256": fs_lab4.sha256(fixture_binary),
            "fixture_sha256": fixtures,
            "qemu": qemu_command("<kernel>", "<disk>"),
            "build_env": BUILD_ENV,
            "reps": reps,
            "seed": SEED,
            "a": a_rows,
            "b": b_rows,
        }
        canonical = json.dumps(report, sort_keys=True, ensure_ascii=False, separators=(",", ":"),
                               allow_nan=False).encode("utf-8")
        report["baseline_id"] = hashlib.sha256(canonical).hexdigest()
        report_file = scratch / f"{ARTIFACT}.json"
        report_file.write_text(json.dumps(report, indent=2, ensure_ascii=False, allow_nan=False) + "\n",
                               encoding="utf-8")
        for source in (kernel, report_file):
            pending = out / f"{source.name}.tmp"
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
    except (OSError, subprocess.SubprocessError, ValueError, KeyError) as error:
        parser.exit(1, f"baseline: {error}\n")


if __name__ == "__main__":
    main()
