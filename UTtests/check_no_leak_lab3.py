"""核对 Lab 3 发布源码、固定评测文件与 FIFO、WAL 编译门禁。"""

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
TOKENS_TO_MASK = re.compile(
    r'//[^\n]*|/\*|(?:br|r)(?P<hashes>\#*)"|"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\\n])\'',
    re.DOTALL,
)
BLOCK_DELIMITERS = re.compile(r"/\*|\*/")


def copy_checkout(source, destination):
    if not (source / "user/Makefile").is_file() or not (source / "os/Cargo.toml").is_file():
        raise RuntimeError(f"源码树或 user 子模块不完整：{source}")
    shutil.copytree(
        source, destination, symlinks=True,
        ignore=shutil.ignore_patterns(".git", "target", "__pycache__", "reports"),
    )


def build_env():
    env = os.environ.copy()
    for key in ("FS_CACHE", "FS_WAL", "FS_LINKS", "PIPE_MODE", "PIPE_COPY",
                "CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR"):
        env.pop(key, None)
    return env


def git(tree, *args):
    result = subprocess.run(
        ["git", "-c", f"safe.directory={tree}", "-c", f"safe.directory={tree / 'user'}", *args],
        cwd=tree, check=False, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
    )
    if result.returncode:
        message = result.stderr.decode(errors="replace").strip()
        raise RuntimeError(f"{tree}: git {' '.join(args)}: {message}")
    return result.stdout


def paths_in_tree(tree, relative):
    """列举 Git 已知的路径，并纳入同一工作树中待提交的官方文件。"""
    raw = git(tree, "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", str(relative))
    return sorted({Path(os.fsdecode(name)) for name in raw.split(b"\0") if name})


def rust_code(source):
    """遮盖注释及文本字面量，保留定义位置与行号。"""
    chunks = []
    pos = 0
    while match := TOKENS_TO_MASK.search(source, pos):
        chunks.append(source[pos:match.start()])
        end = match.end()
        if match[0] == "/*":
            depth = 1
            while depth and (marker := BLOCK_DELIMITERS.search(source, end)):
                depth += 1 if marker[0] == "/*" else -1
                end = marker.end()
            if depth:
                end = len(source)
        elif match["hashes"] is not None:
            terminator = '"' + match["hashes"]
            stop = source.find(terminator, end)
            end = len(source) if stop < 0 else stop + len(terminator)
        chunks.append("".join("\n" if char == "\n" else " " for char in source[match.start():end]))
        pos = end
    chunks.append(source[pos:])
    return "".join(chunks)


def user_status(tree):
    dirty = git(tree, "status", "--porcelain=v1", "--ignore-submodules=none", "--", "user")
    submodule = git(tree, "submodule", "status", "--", "user")
    if dirty or not submodule.startswith(b" "):
        return [f"{tree}: user 子模块未初始化、指针不一致或有改动："
                f"{dirty.decode(errors='replace').strip()} {submodule.decode(errors='replace').strip()}"]
    return []


def check_build(tree, label, output_dir, settings, rejected=None):
    env = build_env()
    env.update(settings)
    log = output_dir / f"{label}.log"
    with log.open("wb") as stream:
        result = subprocess.run(
            [sys.executable, "-c", "from qemu import build_kernel; build_kernel(chapter=8)"],
            cwd=tree / "UTtests", env=env, stdout=stream, stderr=subprocess.STDOUT, check=False,
        )
    if rejected:
        diagnostic = f"error: {rejected} is only available on lab3_answer"
        compilation = log.read_text(encoding="utf-8", errors="replace")
        passed = result.returncode != 0 and diagnostic in compilation.splitlines()
    else:
        passed = result.returncode == 0
    if passed:
        print(f"[PASS] LAB3_NO_LEAK_BUILD label={label} log={log}", flush=True)
        return None
    wanted = "编译成功" if rejected is None else f"命中 {rejected} 的 compile_error!"
    return f"{label}: 预期{wanted}，退出码 {result.returncode}，日志 {log}"



PROTECTED = (
    "os/src/eval", "os/src/disk.rs", "os/src/trap/mod.rs", "os/src/syscall/mod.rs",
    "os/src/config.rs", "os/src/sync", "os/src/task", "os/src/mm", "os/src/timer.rs",
    "os/src/fs/pipe.rs", "easy-fs/src/block_io.rs", "easy-fs/tests", "easy-fs-fuse",
    "UTtests", "bootloader", "Makefile", "os/Makefile", "os/build.rs",
    "os/Cargo.toml", "os/Cargo.lock", "easy-fs/build.rs", "easy-fs/Cargo.toml",
)
REQUIRED = {
    Path("os/src/eval/mod.rs"), Path("os/src/disk.rs"), Path("os/src/trap/mod.rs"),
    Path("easy-fs/src/block_io.rs"), Path("UTtests/grade_lab3.py"), Path("UTtests/gradelib.py"),
    *(Path(f"easy-fs/tests/{name}.rs") for name in (
        "stage1_directory", "lab3_cache", "journal_recovery", "lab3_perf",
        "links", "read_ahead", "group_commit",
    )),
}
ANSWER_SYMBOLS = re.compile(
    r"\b(?:Journal|CommitError|ReadAhead|mount_with_yield|open_or_create|"
    r"symlink|pin_file|reap_closed|path_end)\b"
)


def protected_blobs(tree):
    paths = set().union(*(paths_in_tree(tree, Path(name)) for name in PROTECTED))
    if missing := sorted(REQUIRED - paths):
        raise RuntimeError(f"{tree}: 缺少固定评测文件 {', '.join(map(str, missing))}")
    blobs = {}
    for relative in sorted(paths):
        path = tree / relative
        if not path.is_file() or path.is_symlink() or not path.resolve().is_relative_to(tree):
            raise RuntimeError(f"{tree}: 固定文件缺失或类型错误：{relative}")
        blobs[relative] = path.read_bytes()
    return blobs


def protected_differences(student, answer):
    submitted, reference = protected_blobs(student), protected_blobs(answer)
    failures = (
        [f"起点缺少固定文件 {path}" for path in sorted(reference.keys() - submitted.keys())]
        + [f"起点多出固定文件 {path}" for path in sorted(submitted.keys() - reference.keys())]
        + [f"固定文件字节不同 {path}" for path in sorted(reference.keys() & submitted.keys())
           if submitted[path] != reference[path]]
    )
    manifest = {path.as_posix(): hashlib.sha256(data).hexdigest() for path, data in reference.items()}
    return failures, manifest


def leaked_definitions(student):
    failures = []
    for relative in paths_in_tree(student, Path("easy-fs/src")):
        if relative.suffix != ".rs":
            continue
        code = rust_code((student / relative).read_text(encoding="utf-8"))
        if relative.name in {"journal.rs", "read_ahead.rs"}:
            failures.append(f"{relative} 提前包含题解模块")
        for match in ANSWER_SYMBOLS.finditer(code):
            line = code.count("\n", 0, match.start()) + 1
            failures.append(f"{relative}:{line} 提前包含题解定义 {match[0]}")
    durable = student / "easy-fs/src/durable.rs"
    code = rust_code(durable.read_text(encoding="utf-8"))
    cache_read = re.search(r"\bfn\s+read_block\b(.*?)\bfn\s+stage\b", code, re.S)
    if not cache_read or re.search(r"\.(?:remove|push_back|pop_front)\s*\(", cache_read[1]):
        failures.append(f"{durable}: 读命中必须维持 FIFO 顺序")
    lookup = re.search(r"\bfn\s+lookup\b(.*?)\bfn\s+is_dir\b", code, re.S)
    if not lookup or not re.search(r"\bcwd\s*!=\s*0\b", lookup[1]):
        failures.append(f"{durable}: 起点查找应只处理根目录")

    fs = student / "os/src/fs/durable.rs"
    code = rust_code(fs.read_text(encoding="utf-8"))
    for function in ("mkdir", "chdir", "unlink", "add_link"):
        stub = rf"\bfn\s+{function}\s*\([^)]*\)\s*->\s*isize\s*\{{\s*(?:return\s+)?-\s*1\s*;?\s*\}}"
        if not re.search(stub, code):
            failures.append(f"{fs}: {function} 不是返回 -1 的起点占位")
    return failures


def build_matrix(student, answer, output_dir):
    jobs = [
        (student, "student-default", {}, None),
        (student, "student-fifo-off", {"FS_CACHE": "fifo", "FS_WAL": "off", "FS_LINKS": "0"}, None),
        (student, "student-lru-guard", {"FS_CACHE": "lru"}, "FS_CACHE=lru"),
        (student, "student-wal-guard", {"FS_WAL": "on"}, "FS_WAL=on"),
        (answer, "answer-default", {}, None),
        *((answer, f"answer-{cache}-{wal}", {"FS_CACHE": cache, "FS_WAL": wal}, None)
          for cache in ("fifo", "lru") for wal in ("off", "on")),
    ]
    failures = []
    for tree, label, settings, rejected in jobs:
        failure = check_build(tree, label, output_dir, settings, rejected)
        if failure:
            failures.append(failure)
    return failures


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--student-tree", type=Path, default=ROOT.parent / "repo-lab3")
    parser.add_argument("--answer-tree", type=Path, default=ROOT)
    parser.add_argument("--output-dir", type=Path, default=Path("reports/lab3-no-leak"))
    parser.add_argument("--source-only", action="store_true", help="仅核对工作区中的固定文件和题目源码")
    parser.add_argument("--manifest", type=Path, help="对照已发布的固定文件 SHA-256 清单")
    args = parser.parse_args()
    student, answer = args.student_tree.resolve(), args.answer_tree.resolve()
    output_dir = args.output_dir.resolve()
    try:
        if student == answer:
            raise RuntimeError("学生起点与答案需来自不同的源码树")
        failures, manifest = protected_differences(student, answer)
        failures.extend(leaked_definitions(student))
        failures.extend(user_status(student))
        failures.extend(user_status(answer))
        if args.manifest and json.loads(args.manifest.read_text(encoding="utf-8")) != manifest:
            failures.append(f"固定文件与发布清单不同：{args.manifest}")
        if not failures:
            output_dir.mkdir(parents=True, exist_ok=True)
            (output_dir / "protected-sha256.json").write_text(
                json.dumps(manifest, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
            )
            if not args.source_only:
                with tempfile.TemporaryDirectory(prefix="aha-lab3-no-leak-") as work:
                    student_copy, answer_copy = Path(work) / "student", Path(work) / "answer"
                    copy_checkout(student, student_copy)
                    copy_checkout(answer, answer_copy)
                    failures.extend(build_matrix(student_copy, answer_copy, output_dir))
    except (OSError, RuntimeError, UnicodeError, ValueError) as exc:
        failures = [str(exc)]
    for failure in failures:
        print(failure, file=sys.stderr)
    if failures:
        print("[FAIL] LAB3_NO_LEAK reason=gate_failed")
        return 1
    print("[PASS] LAB3_NO_LEAK_SOURCE" if args.source_only else "[PASS] LAB3_NO_LEAK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
