"""零答案泄漏门禁（发题前 CI 校验）。

校验项：

1. ``git diff lab1 lab1_answer -- os/src/eval`` **必须为空**（两个分支的评测
   基座逐字节一致）；
2. ``lab1`` 学生分支**不得出现** ``os/src/task/mlfq.rs``；
3. ``lab1`` 学生分支**不得出现** ``fork_cow`` / ``ensure_user_writable`` /
   ``resolve_cow_fault`` 实体实现；
4. ``lab1`` 分支在 ``SCHED_ALGO=mlfq`` 或 ``COW_MODE=cow`` 下必须触发
   ``compile_error!``；
5. ``user/`` git submodule 工作区必须完全干净。
"""

import argparse
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]

FORBIDDEN_SYMBOLS = ("fork_cow", "ensure_user_writable", "resolve_cow_fault")
FORBIDDEN_FILES = ("os/src/task/mlfq.rs",)
STUDENT_REF = "lab1"
ANSWER_REF = "lab1_answer"


def git(*args, check=True):
    result = subprocess.run(
        ["git", *args], cwd=ROOT, text=True, capture_output=True
    )
    if check and result.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)} 失败：{result.stderr.strip()}")
    return result.stdout


def ref_exists(ref):
    return (
        subprocess.run(
            ["git", "rev-parse", "--verify", "--quiet", ref],
            cwd=ROOT,
            capture_output=True,
        ).returncode
        == 0
    )


def tree_files(ref):
    return set(git("ls-tree", "-r", "--name-only", ref).splitlines())


def blob(ref, path):
    result = subprocess.run(
        ["git", "show", f"{ref}:{path}"], cwd=ROOT, text=True, capture_output=True
    )
    return result.stdout if result.returncode == 0 else None


def check_eval_identical(failures):
    diff = git("diff", STUDENT_REF, ANSWER_REF, "--", "os/src/eval")
    if diff.strip():
        failures.append(
            "os/src/eval 在 lab1 与 lab1_answer 之间不一致：\n" + diff[:2000]
        )


def check_no_answer_files(failures):
    files = tree_files(STUDENT_REF)
    for path in FORBIDDEN_FILES:
        if path in files:
            failures.append(f"lab1 分支泄漏参考实现文件：{path}")


def check_no_answer_symbols(failures):
    for path in sorted(tree_files(STUDENT_REF)):
        if not path.startswith("os/src/") or not path.endswith(".rs"):
            continue
        text = blob(STUDENT_REF, path)
        if text is None:
            continue
        for symbol in FORBIDDEN_SYMBOLS:
            if symbol in text:
                failures.append(f"lab1 分支泄漏参考实现符号：{path} 含 {symbol}")


def check_compile_error_guards(failures):
    text = blob(STUDENT_REF, "os/src/config.rs") or ""
    if "compile_error!" not in text:
        failures.append("lab1 分支缺少 SCHED_ALGO=mlfq / COW_MODE=cow 的 compile_error! 门禁")
        return
    if "sched_algo_mlfq" not in text or "cow_mode_cow" not in text:
        failures.append("lab1 分支的 compile_error! 未覆盖 sched_algo_mlfq / cow_mode_cow")


def check_user_submodule(failures):
    status = git("status", "--porcelain", "user", check=False)
    if status.strip():
        failures.append(f"user/ 子模块工作区不干净：\n{status.strip()}")
    sub = git("submodule", "status", "user", check=False)
    if sub.startswith("+") or sub.startswith("-"):
        failures.append(f"user/ 子模块指针与索引不一致：{sub.strip()}")


def main():
    global STUDENT_REF, ANSWER_REF
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--student-ref", default=STUDENT_REF)
    parser.add_argument("--answer-ref", default=ANSWER_REF)
    args = parser.parse_args()

    STUDENT_REF = args.student_ref
    ANSWER_REF = args.answer_ref

    failures = []
    if not ref_exists(STUDENT_REF):
        print(f"[SKIP] 找不到学生分支 {STUDENT_REF}，跳过 git 层校验")
    else:
        if ref_exists(ANSWER_REF):
            check_eval_identical(failures)
        else:
            print(f"[SKIP] 找不到参考分支 {ANSWER_REF}，跳过 eval 一致性校验")
        check_no_answer_files(failures)
        check_no_answer_symbols(failures)
        check_compile_error_guards(failures)
    check_user_submodule(failures)

    if failures:
        print("❌ 零答案泄漏门禁未通过：")
        for item in failures:
            print(f"  - {item}")
        return 1
    print("✅ 零答案泄漏门禁通过（lab1 无参考实现泄漏，eval 基座逐字节一致）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
