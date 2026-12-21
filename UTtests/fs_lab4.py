"""Trusted fixture layout and host/guest test execution."""
from pathlib import Path
import hashlib
import json
import os
import re
import shutil
import stat
import struct
import subprocess

from gradelib import parse_kv, parse_output
from qemu import ROOT, run_app

MANDATORY_FILES = (
    "easy-fs/src/durable.rs", "easy-fs/src/layout.rs", "easy-fs/src/lib.rs",
    "os/src/fs/durable.rs", "os/src/fs/mod.rs", "os/src/syscall/fs.rs",
)
OPTIONAL_FILES = ("easy-fs/src/journal.rs", "easy-fs/src/read_ahead.rs")
MODULE_DIR = "easy-fs/src/durable"
BLOCK = 512
KERNEL = ROOT / "os/target/riscv64gc-unknown-none-elf/release/os.bin"


def regular_file(root, name, required):
    path = root / name
    for part in (path, *path.parents):
        if part == root:
            break
        if part.is_symlink():
            raise ValueError(f"symlink in submitted path: {name}")
    if not path.exists() and not required:
        return None
    if not stat.S_ISREG(path.stat().st_mode):
        raise ValueError(f"non-regular submitted path: {name}")
    return path


def overlay(source, target):
    """Accept only regular files under whitelisted paths."""
    for name in (*OPTIONAL_FILES, MODULE_DIR):
        path = target / name
        if path.is_dir():
            shutil.rmtree(path)
        elif path.exists():
            path.unlink()
    for name in (*MANDATORY_FILES, *OPTIONAL_FILES):
        submitted = regular_file(source, name, name in MANDATORY_FILES)
        if submitted:
            shutil.copyfile(submitted, target / name)
    directory = source / MODULE_DIR
    for part in (directory, *directory.parents):
        if part == source:
            break
        if part.is_symlink():
            raise ValueError(f"symlink in submitted path: {MODULE_DIR}")
    if directory.exists():
        if not directory.is_dir():
            raise ValueError(f"non-directory submitted path: {MODULE_DIR}")
        for item in sorted(directory.rglob("*")):
            name = item.relative_to(source)
            if item.is_symlink():
                raise ValueError(f"symlink in submitted path: {name}")
            if item.is_dir():
                continue
            submitted = regular_file(source, name, True)
            destination = target / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(submitted, destination)


def extensions(partial=False):
    paths = [ROOT / "easy-fs/src/durable.rs", *(ROOT / MODULE_DIR).rglob("*.rs")]
    fs = "\n".join(path.read_text() for path in paths)
    api = (ROOT / "os/src/fs/durable.rs").read_text()

    def has(text, names):
        matches = (bool(re.search(rf"\bpub(?:\(crate\))?\s+fn\s+{name}\s*\(", text)) for name in names)
        return any(matches) if partial else all(matches)

    return {
        "E1": has(fs, ("link", "symlink", "unlink", "pin_file", "reap_closed"))
        and has(api, ("unlink", "add_link", "reap_closed")),
        "E2": (ROOT / "easy-fs/src/read_ahead.rs").is_file(),
        "E3": has(fs, ("mount_with_yield",)),
    }


def sha256(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def write_json(path, payload):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(payload, ensure_ascii=False, sort_keys=True, indent=2,
                               allow_nan=False) + "\n", encoding="utf-8")


def fixture_binary():
    if path := os.getenv("OJ_FIXTURE"):
        return Path(path)
    manifest = ROOT / "easy-fs-fuse/Cargo.toml"
    subprocess.run(["cargo", "build", "--offline", "--release", "--manifest-path",
                    str(manifest), "--bin", "oj_fixture"], check=True)
    return manifest.parent / "target/release/oj_fixture"


def fixture(binary, kind, disk):
    subprocess.run([str(binary), kind, str(disk)], check=True)
    return Path(disk)


class Image:
    """Read stable inode, directory, and indirect-pointer layouts."""

    def __init__(self, path):
        self.raw = Path(path).read_bytes()
        _, self.journal, inode_map, *_ = struct.unpack_from("<6I", self.raw)
        self.inode_start = 1 + inode_map

    def block(self, index):
        return self.raw[index * BLOCK:(index + 1) * BLOCK]

    def inode(self, inode_id):
        metadata = self.inode_start + inode_id // 4
        size, *addresses = struct.unpack_from("<31I", self.raw,
                                             metadata * BLOCK + inode_id % 4 * 128)
        count = (size + BLOCK - 1) // BLOCK
        blocks = addresses[:min(count, 28)]
        if count > 28:
            blocks += self.index(addresses[28])[:count - 28]
        if count > 156:
            for subindex in self.index(addresses[29]):
                blocks += self.index(subindex)[:count - len(blocks)]
                if len(blocks) == count:
                    break
        if len(blocks) != count or any(not 0 < block < self.journal for block in blocks):
            raise ValueError(f"invalid data map for inode {inode_id}")
        return metadata, size, blocks

    def index(self, block):
        return list(struct.unpack("<128I", self.block(block)))

    def entries(self, inode=0):
        _, size, blocks = self.inode(inode)
        data = b"".join(self.block(block) for block in blocks)[:size]
        result = {}
        for offset in range(0, size, 32):
            name, number = struct.unpack_from("<28sI", data, offset)
            if name[0]:
                result[name.split(b"\0", 1)[0].decode("ascii")] = number
        return result

    def file(self, name):
        return self.inode(self.entries()[name])


def events(parsed, case):
    return [event for trace in parsed.traces
            if (event := parse_kv(trace)).get("case") == case]


def trace_valid(trace):
    if not trace:
        return False
    first = trace[0].get("seq", -1)
    return first in (0, 1) and [e.get("seq") for e in trace] == list(range(first, first + len(trace))) \
        and all(entry.get("ok", 1) == 1 for entry in trace)


def environment():
    qemu = subprocess.check_output(["qemu-system-riscv64", "--version"], text=True)
    cpu = next((line.split(":", 1)[1].strip() for line in Path("/proc/cpuinfo").read_text().splitlines()
                if line.startswith("model name")), "")
    return {"qemu": qemu.splitlines()[0], "cpuset": sorted(os.sched_getaffinity(0)),
            "cpu": cpu, "smp": 1, "disk_cache": "writeback"}


class Evidence:
    """Store raw evidence for each independently evaluated case."""

    def __init__(self, log_dir, fixture_path=None, kernel=None, cargo_env=None):
        self.log_dir = Path(log_dir)
        self.log_dir.mkdir(parents=True, exist_ok=True)
        self.fixture_path = fixture_path or fixture_binary()
        self.kernel = kernel or KERNEL
        self.cargo_env = os.environ | (cargo_env or {})

    def guest(self, log, app, disk, key=None, marker=None, timeout=None, retries=0, seed=None):
        output, meta = run_app(app, kernel=self.kernel, disk=disk, case_key=key,
                               timeout=timeout, retries=retries, seed=seed)
        (self.log_dir / f"{log}.log").write_text(output, encoding="utf-8")
        parsed = parse_output(output)
        reason = parsed.reason(marker) if marker else None
        if not reason and meta["panicked"]:
            reason = "guest_panic"
        if not reason and meta["timed_out"]:
            reason = f'{meta["stage"]}_timeout'
        if not reason and (not meta["exit_ok"] or
                           (marker and not parsed.passed(marker) and marker not in output.splitlines())):
            reason = "missing_guest_pass"
        return parsed, reason or ""

    def host(self, log, target, test=None):
        command = ["cargo", "test", "--offline", "--manifest-path",
                   str(ROOT / "easy-fs/Cargo.toml"), "--test", target]
        if test:
            command.append(test)
        command += ["--", "--nocapture", "--test-threads=1"]
        if test:
            command.append("--exact")
        proc = subprocess.run(command, cwd=ROOT, env=self.cargo_env, text=True,
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=180)
        (self.log_dir / f"{log}.log").write_text(proc.stdout, encoding="utf-8")
        passed = re.search(r"test result: ok\. [1-9][0-9]* passed;", proc.stdout)
        metrics = "\n".join(line[line.index("[METRIC] "):] for line in proc.stdout.splitlines()
                            if "[METRIC] " in line)
        parsed = parse_output(metrics)
        parsed.raw = proc.stdout
        return parsed, "" if not proc.returncode and passed else "host_test_failed"

