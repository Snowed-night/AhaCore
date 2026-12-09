"""核对 Lab 2 起点的只读评测基座、答案符号和实际编译门禁。"""

import argparse
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
EVAL = Path("os/src/eval")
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
    for key in ("PIPE_MODE", "PIPE_COPY", "CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR"):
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


def eval_blobs(tree):
    blobs = {}
    for relative in paths_in_tree(tree, EVAL):
        path = tree / relative
        if path.is_symlink() or not path.is_file():
            raise RuntimeError(f"{tree}: 评测基座文件缺失或类型错误：{relative}")
        blobs[relative] = path.read_bytes()
    if not blobs:
        raise RuntimeError(f"{tree}: {EVAL} 为空")
    return blobs


def eval_differences(student, answer):
    submitted, reference = eval_blobs(student), eval_blobs(answer)
    return (
        [f"起点缺少评测文件 {path}" for path in sorted(reference.keys() - submitted.keys())]
        + [f"起点多出评测文件 {path}" for path in sorted(submitted.keys() - reference.keys())]
        + [f"评测文件字节不同 {path}" for path in sorted(reference.keys() & submitted.keys())
           if submitted[path] != reference[path]]
    )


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


def leaked_definitions(student):
    forbidden = re.compile(r"\b(?:fn\s+(?:wake_fitting|shm_map)|(?:const|static)\s+ATOMIC_WRITE)\b")
    state = re.compile(r"\bstruct\s+PipeState\s*\{([^}]*)\}", re.DOTALL)
    queues = re.compile(r"\b(?:readers|writers)\s*:")
    stub = re.compile(r"\bfn\s+sys_shm_map\s*\([^)]*\)\s*->\s*isize\s*\{\s*(?:return\s+)?-\s*1\s*;?\s*\}")
    shim_path = Path("os/src/syscall/process.rs")
    failures = []
    shim_found = False
    for relative in paths_in_tree(student, Path("os/src")):
        if relative.suffix != ".rs":
            continue
        code = rust_code((student / relative).read_text(encoding="utf-8"))
        for match in forbidden.finditer(code):
            line = code.count("\n", 0, match.start()) + 1
            failures.append(f"{relative}:{line} 包含参考定义 {match[0]}")
        if any(queues.search(match[1]) for match in state.finditer(code)):
            failures.append(f"{relative} 包含 PipeState 的阻塞读写队列")
        if re.search(r"\bfn\s+sys_shm_map\b", code):
            if relative != shim_path or not stub.search(code):
                failures.append(f"{relative} 的 sys_shm_map 不是返回 -1 的起点占位")
            else:
                shim_found = True
    if not shim_found:
        failures.append(f"{shim_path} 缺少 sys_shm_map 起点占位")
    return failures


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
        diagnostic = f"error: {rejected} is only available on lab2_answer"
        compilation = log.read_text(encoding="utf-8", errors="replace")
        passed = result.returncode != 0 and diagnostic in compilation.splitlines()
    else:
        passed = result.returncode == 0
    if passed:
        print(f"[PASS] LAB2_NO_LEAK_BUILD label={label} log={log}", flush=True)
        return None
    wanted = "编译成功" if rejected is None else f"命中 {rejected} 的 compile_error!"
    return f"{label}: 预期{wanted}，退出码 {result.returncode}，日志 {log}"


def build_matrix(student, answer, output_dir):
    jobs = [
        (student, "student-default", {}, None),
        (student, "student-poll-byte", {"PIPE_MODE": "poll", "PIPE_COPY": "byte"}, None),
        (student, "student-block-guard", {"PIPE_MODE": "block"}, "PIPE_MODE=block"),
        (student, "student-slice-guard", {"PIPE_COPY": "slice"}, "PIPE_COPY=slice"),
        (answer, "answer-default", {}, None),
        *((answer, f"answer-{mode}-{copy}", {"PIPE_MODE": mode, "PIPE_COPY": copy}, None)
          for mode in ("poll", "block") for copy in ("byte", "slice")),
    ]
    failures = []
    for tree, label, settings, rejected in jobs:
        failure = check_build(tree, label, output_dir, settings, rejected)
        if failure:
            failures.append(failure)
    return failures


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--student-tree", type=Path, default=ROOT.parent / "repo-lab2")
    parser.add_argument("--answer-tree", type=Path, default=ROOT)
    parser.add_argument("--output-dir", type=Path, default=Path("reports/lab2-no-leak"))
    args = parser.parse_args()
    student, answer = args.student_tree.resolve(), args.answer_tree.resolve()
    output_dir = args.output_dir.resolve()
    try:
        if student == answer:
            raise RuntimeError("学生起点与答案需来自不同的源码树")
        failures = eval_differences(student, answer)
        failures.extend(leaked_definitions(student))
        failures.extend(user_status(student))
        failures.extend(user_status(answer))
        if not failures:
            with tempfile.TemporaryDirectory(prefix="aha-lab2-no-leak-") as work:
                student_copy, answer_copy = Path(work) / "student", Path(work) / "answer"
                copy_checkout(student, student_copy)
                copy_checkout(answer, answer_copy)
                output_dir.mkdir(parents=True, exist_ok=True)
                failures.extend(build_matrix(student_copy, answer_copy, output_dir))
    except (OSError, RuntimeError, UnicodeError) as exc:
        failures = [str(exc)]
    for failure in failures:
        print(failure, file=sys.stderr)
    if failures:
        print("[FAIL] LAB2_NO_LEAK reason=gate_failed")
        return 1
    print("[PASS] LAB2_NO_LEAK")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
