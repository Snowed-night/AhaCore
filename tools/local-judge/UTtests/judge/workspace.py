"""Keep QEMU output, temporary probes and incremental Cargo artifacts outside the checkout."""

import fcntl
import hashlib
import json
import os
from contextlib import contextmanager
from pathlib import Path
import shutil
import subprocess


def cache_path(root, lab):
    cache = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache"))
    identity = hashlib.sha256(os.fsencode(root.resolve())).hexdigest()[:24]
    return cache / "ahacore" / (lab["key"] + "-" + identity)


@contextmanager
def exclusive(root, lab):
    base = cache_path(root, lab)
    base.mkdir(parents=True, exist_ok=True, mode=0o700)
    with (base / "run.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        yield


def prepare(root, lab):
    base = cache_path(root, lab)
    work = base / "tree"
    work.mkdir(mode=0o700, parents=True, exist_ok=True)
    if not (root / "user/Cargo.toml").is_file():
        raise ValueError("缺少 user 子模块。请先运行 git submodule update --init --recursive。")
    if work.is_relative_to(root):
        raise ValueError("请将 XDG_CACHE_HOME 设在仓库外。")
    manifest = base / "inputs.json"
    old = set(json.loads(manifest.read_text())) if manifest.is_file() else set()
    files = set()
    for folder, dirs, names in os.walk(root):
        parent = Path(folder).relative_to(root)
        dirs[:] = [d for d in dirs if d not in {".git", "target", "__pycache__", "reports", ".venv"}
                   and not (parent == Path("user") and d == "build")]
        for name in names:
            relative = parent / name
            if (name == ".git" or name.endswith((".zip", ".pyc", ".log", ".img"))
                    or relative.as_posix() in {"local_grade.json", "os/src/link_app.S"}):
                continue
            source = root / relative
            if source.is_symlink() or not source.is_file():
                continue
            target = work / relative
            files.add(relative.as_posix())
            if relative == Path("os/Makefile"):
                # Only the temporary build tree may reuse immutable user programs.
                recipe = source.read_bytes().replace(
                    b"../UTtests/build_user.py", b"../UTtests/judge/cached_user.py")
                if not target.is_file() or target.read_bytes() != recipe:
                    target.parent.mkdir(parents=True, exist_ok=True)
                    target.write_bytes(recipe)
            elif not target.is_file() or source.read_bytes() != target.read_bytes():
                target.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(source, target)
    for name in old - files:
        path = work / name
        if path.resolve().is_relative_to(work.resolve()):
            path.unlink(missing_ok=True)
    for lock in (root / "UTtests/locks").glob("*/Cargo.lock"):
        target = work / lock.parent.name / "Cargo.lock"
        if target.parent.is_dir() and not (root / lock.parent.name / "Cargo.lock").is_file():
            if not target.is_file() or target.read_bytes() != lock.read_bytes():
                shutil.copy2(lock, target)
    temporary = manifest.with_suffix(".tmp")
    temporary.write_text(json.dumps(sorted(files)))
    temporary.replace(manifest)
    return work


def ensure_check_input(work):
    """The kernel build script embeds at least one real user program, even during cargo check."""
    user = work / "user"
    destination = user / "build/elf"
    if any(destination.glob("*.elf")):
        return
    app = "ch5b_initproc"
    subprocess.run(["cargo", "build", "--offline", "--release", "--bin", app],
                   cwd=user, check=True)
    destination.mkdir(exist_ok=True, parents=True)
    shutil.copyfile(user / "target/riscv64gc-unknown-none-elf/release" / app,
                    destination / (app + ".elf"))
