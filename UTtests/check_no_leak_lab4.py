"""Check Lab 4's one-file submission boundary and release build matrix."""

import argparse
import hashlib
import json
import os
import re
import shutil
import stat
import subprocess
import sys
import tempfile
from pathlib import Path

from fs_lab4 import SUBMISSION, overlay

ROOT = Path(__file__).resolve().parents[1]
PROTECTED = (
    "os", "easy-fs", "easy-fs-fuse", "third_party", "bootloader", "UTtests", "oj",
    "Makefile", "Dockerfile", "rust-toolchain.toml",
)
REQUIRED = {
    Path("os/src/eval/io_driver.rs"), Path("os/src/fs/durable.rs"),
    Path("UTtests/grade_lab4.py"), Path("UTtests/build_baselines_lab4.py"),
    Path("UTtests/negative_checks_lab4.py"),
    *(Path(f"easy-fs/tests/{target}.rs") for target in (
        "stage1_directory", "lab3_cache", "journal_recovery", "lab3_perf",
    )),
}
ADVANCED = re.compile(r"\b(?:VecDeque|pending|pump|reads|read_id|coalesced)\b")
GUARD = "error: UTCORE_IO_MODE=B/C require lab4_answer"


def git(tree, *args):
    proc = subprocess.run(
        ["git", "-c", f"safe.directory={tree}", "-c", f"safe.directory={tree / 'user'}", *args],
        cwd=tree, capture_output=True, check=False,
    )
    if proc.returncode:
        raise RuntimeError(f"{tree}: git {' '.join(args)}: {proc.stderr.decode(errors='replace').strip()}")
    return proc.stdout


def copy_checkout(source, destination):
    """Copy a buildable tree without copying Git metadata or earlier build output."""
    if not (source / "user/Makefile").is_file() or not (source / "os/Cargo.toml").is_file():
        raise RuntimeError(f"incomplete source tree or user submodule: {source}")
    shutil.copytree(
        source, destination, symlinks=True,
        ignore=shutil.ignore_patterns(".git", "target", "build", "__pycache__", "reports", "link_app.S"),
    )
    for crate in ("user", "easy-fs", "easy-fs-fuse"):
        target = destination / crate / "Cargo.lock"
        frozen = Path("/opt/oj/official") / crate / "Cargo.lock"
        if not target.exists() and frozen.is_file():
            shutil.copyfile(frozen, target)


def build_env():
    env = os.environ.copy()
    for key in ("UTCORE_IO_MODE", "UTCORE_IO_TEST", "UTCORE_IO_COALESCE", "LOG",
                "CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR", "RUSTFLAGS", "CARGO_ENCODED_RUSTFLAGS"):
        env.pop(key, None)
    env["CARGO_NET_OFFLINE"] = "true"
    return env


def regular_file(tree, relative):
    path = tree
    for part in relative.parts:
        path /= part
        if path.is_symlink():
            raise RuntimeError(f"{tree}: protected path contains a symlink: {relative}")
    if not stat.S_ISREG(path.stat().st_mode):
        raise RuntimeError(f"{tree}: expected regular file: {relative}")
    return path


def protected_blobs(tree):
    names = git(tree, "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", *PROTECTED)
    paths = {Path(os.fsdecode(name)) for name in names.split(b"\0") if name}
    if missing := sorted((REQUIRED | {SUBMISSION}) - paths):
        raise RuntimeError(f"{tree}: missing required files: {', '.join(map(str, missing))}")
    return {path: regular_file(tree, path).read_bytes() for path in sorted(paths - {SUBMISSION})}


def source_checks(student, answer, output, manifest_path):
    if student == answer:
        raise RuntimeError("starter and reference must be different Git worktrees")
    starter_files, answer_files = protected_blobs(student), protected_blobs(answer)
    failures = [f"protected file differs: {path}"
                for path in sorted(starter_files.keys() | answer_files.keys())
                if starter_files.get(path) != answer_files.get(path)]
    for tree in (student, answer):
        regular_file(tree, SUBMISSION)
        dirty = git(tree, "status", "--porcelain=v1", "--ignore-submodules=none", "--", "user")
        submodule = git(tree, "submodule", "status", "--", "user")
        if dirty or not submodule.startswith(b" "):
            failures.append(f"{tree}: user submodule is dirty, missing or at the wrong commit")
    if git(student, "ls-files", "--stage", "--", "user") != git(answer, "ls-files", "--stage", "--", "user"):
        failures.append("user submodule commit differs between branches")

    # Only code and identifiers matter. Allow explanations in comments and debug strings.
    driver = regular_file(student, SUBMISSION).read_text(encoding="utf-8")
    code = re.sub(r'/\*.*?\*/|//[^\n]*|"(?:\\.|[^"\\])*"', "", driver, flags=re.S)
    if leaked := sorted(set(ADVANCED.findall(code))):
        failures.append(f"starter contains reference queue or coalescing identifiers: {', '.join(leaked)}")
    if SUBMISSION != Path("os/src/disk.rs"):
        failures.append(f"unexpected submission whitelist: {SUBMISSION}")
    manifest = {path.as_posix(): hashlib.sha256(blob).hexdigest() for path, blob in answer_files.items()}
    if manifest_path and json.loads(manifest_path.read_text(encoding="utf-8")) != manifest:
        failures.append(f"protected sources differ from manifest: {manifest_path}")
    if not failures:
        (output / "protected-sha256.json").write_text(
            json.dumps(manifest, indent=2, sort_keys=True) + "\n", encoding="utf-8",
        )
    return failures


def overlay_check(work):
    official = work / "official"
    source = work / "submission"
    overlay_file = official / SUBMISSION
    protected = Path("os/src/eval/io_driver.rs")
    for root, contents in ((official, b"official"), (source, b"submitted")):
        for path in (SUBMISSION, protected, Path("Makefile")):
            target = root / path
            target.parent.mkdir(exist_ok=True, parents=True)
            target.write_bytes(contents)
    overlay(source, official)
    if overlay_file.read_bytes() != b"submitted" or any(
        (official / name).read_bytes() != b"official" for name in (protected, Path("Makefile"))
    ):
        raise RuntimeError("submission overlay must replace only os/src/disk.rs")

    for relative in (SUBMISSION, Path("os/src"), Path("os")):
        entry = source / relative
        original = entry.with_name(entry.name + ".original")
        entry.rename(original)
        entry.symlink_to(original, target_is_directory=original.is_dir())
        try:
            overlay(source, official)
        except ValueError:
            pass
        else:
            raise RuntimeError(f"submission overlay accepted a symlink at {relative}")
        finally:
            entry.unlink()
            original.rename(entry)
    (source / SUBMISSION).unlink()
    (source / SUBMISSION).mkdir()
    try:
        overlay(source, official)
    except ValueError:
        return
    raise RuntimeError("submission overlay accepted a directory as the driver")


def check_build(tree, output, branch, mode):
    label = f"{branch}-{mode}"
    log = output / f"{label}.log"
    env = build_env()
    env["UTCORE_IO_MODE"] = mode
    if mode == "A":
        command = [sys.executable, "-c", "from qemu import build_kernel; build_kernel(chapter=8)"]
        cwd = tree / "UTtests"
    else:
        command = ["cargo", "build", "--release", "--locked", "--offline"]
        cwd = tree / "os"
    with log.open("wb") as stream:
        proc = subprocess.run(command, cwd=cwd, env=env, stdout=stream,
                              stderr=subprocess.STDOUT, timeout=300, check=False)
    reject = branch == "starter" and mode != "A"
    if reject:
        text = log.read_text(encoding="utf-8", errors="replace")
        passed = proc.returncode != 0 and GUARD in text.splitlines()
    else:
        passed = proc.returncode == 0
    if passed:
        print(f"[PASS] LAB4_NO_LEAK_BUILD branch={branch} mode={mode} log={log}", flush=True)
        return None
    return f"{label}: expected {'the Lab4 compile guard' if reject else 'successful build'}, see {log}"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--student-tree", type=Path, default=ROOT.parent / "repo-lab4")
    parser.add_argument("--answer-tree", type=Path, default=ROOT.parent / "repo-lab4-answer")
    parser.add_argument("--output-dir", type=Path, default=Path("reports/lab4-no-leak"))
    parser.add_argument("--manifest", type=Path, help="compare with an existing protected-file manifest")
    parser.add_argument("--source-only", action="store_true", help="skip the compiler matrix")
    args = parser.parse_args()
    output = args.output_dir.resolve()
    failures = []
    try:
        output.mkdir(parents=True, exist_ok=True)
        student, answer = args.student_tree.resolve(), args.answer_tree.resolve()
        failures = source_checks(student, answer, output, args.manifest)
        with tempfile.TemporaryDirectory(prefix="lab4-overlay-") as work:
            overlay_check(Path(work))
        if not failures and not args.source_only:
            for branch, source in (("starter", student), ("answer", answer)):
                with tempfile.TemporaryDirectory(prefix=f"lab4-no-leak-{branch}-") as work:
                    tree = Path(work) / "tree"
                    copy_checkout(source, tree)
                    for mode in "ABC":
                        if failure := check_build(tree, output, branch, mode):
                            failures.append(failure)
                            if mode == "A":
                                break
    except (OSError, RuntimeError, ValueError, subprocess.SubprocessError) as exc:
        failures.append(str(exc))
    for failure in failures:
        print(failure, file=sys.stderr)
    if failures:
        print("[FAIL] LAB4_NO_LEAK reason=gate_failed")
        return 1
    print("[PASS] LAB4_NO_LEAK_SOURCE" if args.source_only else "[PASS] LAB4_NO_LEAK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
