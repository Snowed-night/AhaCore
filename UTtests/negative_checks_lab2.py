"""在临时答案副本中注入单项教学逻辑变体，检查真实串口判定。"""

import argparse
import json
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

from check_no_leak_lab2 import build_env, copy_checkout
from grade_lab2 import CASES
from gradelib import FAIL_RE, PANIC_RE, PASS_RE
from qemu import EXIT_RE, PROMPT


ROOT = Path(__file__).resolve().parents[1]
PIPE = "os/src/fs/pipe.rs"


@dataclass(frozen=True)
class Edit:
    path: str
    old: str
    new: str


@dataclass(frozen=True)
class Variant:
    target: str
    reasons: tuple[str, ...]
    edits: tuple[Edit, ...]
    related: dict[str, tuple[str, ...]] = field(default_factory=dict)


FITTING = """    pub(crate) fn wake_fitting(&mut self, available: usize) {
        let mut i = 0;
        while i < self.tasks.len() {
            let (needed, task) = &self.tasks[i];
            let task = task
                .upgrade()
                .filter(|t| t.inner_exclusive_access().task_status == TaskStatus::Blocked);
            if let Some(task) = task {
                if *needed > available {
                    i += 1;
                    continue;
                }
                self.tasks.remove(i);
                wakeup_task(task);
                break;
            }
            self.tasks.remove(i);
        }
    }"""


VARIANTS = {
    "N1a": Variant(
        "IPC_STAGE1.W1C", ("wait_not_blocked", "wait_yielded"),
        (
            Edit(PIPE, "block_current_and_run_next, current_is_exiting", "current_is_exiting"),
            *(
                Edit(
                    PIPE,
                    '                if cfg!(pipe_mode = "poll") {\n'
                    "                    drop(state);\n"
                    "                    suspend_current_and_run_next();\n"
                    "                } else {\n"
                    f"                    state.{queue}.register({argument});\n"
                    "                    drop(state);\n"
                    "                    block_current_and_run_next();\n"
                    "                }",
                    "                drop(state);\n"
                    "                suspend_current_and_run_next();",
                )
                for queue, argument in (("readers", "0"), ("writers", "needed"))
            ),
        ),
        {"IPC_STAGE1.W1D": ("close_wake_incomplete",)},
    ),
    "N1b": Variant(
        "IPC_STAGE1.W1A", ("wait_not_blocked",),
        (Edit(
            "os/src/syscall/process.rs",
            "        inner.wait_children.register(pid as usize);\n"
            "        drop(inner);\n"
            "        drop(process);\n"
            "        crate::task::block_current_and_run_next();",
            "        return -2;",
        ),),
    ),
    "N2": Variant(
        "IPC_STAGE2.P2B", ("nonfitting_writer_woke",),
        (Edit(
            "os/src/task/wait.rs", FITTING,
            "    pub(crate) fn wake_fitting(&mut self, _available: usize) {\n"
            "        self.wake_one();\n"
            "    }",
        ),),
        {"IPC_STAGE2.P2A": ("short_write_interleaved", "short_writer_woke_early", "short_write_order")},
    ),
    "N3": Variant(
        "IPC_STAGE2.P2A", ("short_write_interleaved",),
        (Edit(PIPE, "const ATOMIC_WRITE: usize = 64;", "const ATOMIC_WRITE: usize = 1;"),),
        {"IPC_STAGE2.P2B": ("nonfitting_writer_woke",)},
    ),
    "N4": Variant(
        "IPC_STAGE3.S3B", ("shared_write_cow",),
        (Edit(
            "os/src/mm/memory_set.rs",
            "self.map_anonymous(start, len, 3, PTEFlags::SHARED)",
            "self.map_anonymous(start, len, 3, PTEFlags::empty())",
        ),),
        {"IPC_STAGE3.S3C": ("inheritance_lifecycle",), "IPC_STAGE3.S3D": ("payload_mismatch",)},
    ),
}


def apply_variant(tree, edits):
    originals = {}
    replacements = {}
    for edit in edits:
        path = tree / edit.path
        if not path.resolve().is_relative_to(tree.resolve()):
            raise RuntimeError(f"变体路径超出临时源码树：{path}")
        if path not in originals:
            originals[path] = path.read_bytes()
        source = replacements.get(path, originals[path])
        old, new = edit.old.encode(), edit.new.encode()
        count = source.count(old)
        if count != 1 or old == new:
            raise RuntimeError(f"{edit.path}: 预期恰好一处变体锚点，实际 {count} 处")
        replacements[path] = source.replace(old, new, 1)
    for path, contents in replacements.items():
        path.write_bytes(contents)
        if path.read_bytes() != contents:
            raise RuntimeError(f"变体写入验证失败：{path}")
    return originals


def serial_outcome(item_id, case, run_dir):
    log = run_dir / "serial" / f"{item_id}-{case.app}-{case.selector or 'legacy'}.log"
    output = log.read_text(encoding="utf-8")
    codes = EXIT_RE.findall(output)
    if PANIC_RE.search(output) or not output.endswith(PROMPT.decode()) or len(codes) != 1:
        raise RuntimeError(f"{item_id}: 客机异常、未完成或退出标记重复，见 {log}")
    if case.legacy:
        if codes[0] != "0" or output.splitlines().count(case.legacy) != 1:
            raise RuntimeError(f"{item_id}: 原有测例未正常通过，见 {log}")
        return ""

    terminals = []
    for line in output.splitlines():
        match = PASS_RE.fullmatch(line) or FAIL_RE.fullmatch(line)
        if match and f"{match['suite']}.{match['sub']}" == item_id:
            terminals.append(match.groupdict().get("reason") or "")
    if len(terminals) != 1 or codes[0] != str(int(bool(terminals[0]))):
        raise RuntimeError(f"{item_id}: 终结标记或测试进程退出码错误，见 {log}")
    return terminals[0]


def grade(tree, run_dir, items, structured_only=False):
    run_dir.mkdir()
    grade_json = run_dir / "grade.json"
    command = [
        sys.executable, str(tree / "UTtests/grade_lab2.py"), "--only", *items,
        "--output", str(grade_json),
    ]
    if structured_only:
        command.append("--structured-only")
    log = run_dir / "grader.log"
    with log.open("wb") as stream:
        proc = subprocess.run(
            command, cwd=tree, env=build_env(), stdout=stream, stderr=subprocess.STDOUT, check=False,
        )
    if proc.returncode not in (0, 1) or not grade_json.is_file():
        raise RuntimeError(f"评分基础设施失败（退出码 {proc.returncode}），见 {log}")
    report = json.loads(grade_json.read_text(encoding="utf-8"))
    if report.get("status") != "ok":
        raise RuntimeError(f"评分基础设施失败：{report.get('reason')}，见 {log}")
    rows = report["items"]
    if [row["id"] for row in rows] != list(items):
        raise RuntimeError(f"评分结果缺少子项或出现重复，见 {grade_json}")
    verdicts = {}
    for row in rows:
        item = row["id"]
        cases = [case for case in CASES[item][2] if not (structured_only and case.legacy)]
        if not cases:
            raise RuntimeError(f"{item}: 无可运行的结构化测例")
        attempts = [serial_outcome(item, case, run_dir) for case in cases]
        reason = next((reason for reason in attempts if reason), "")
        if row["status"] != ("FAIL" if reason else "PASS") or row["reason"] != reason:
            raise RuntimeError(f"{item}: 评分与原始串口判定不一致，见 {grade_json}")
        verdicts[item] = reason
    if proc.returncode != int(any(verdicts.values())):
        raise RuntimeError(f"评分退出码与具体结果不一致，见 {log}")
    return verdicts


def suite_items(variant):
    prefix = variant.target.split(".", 1)[0] + "."
    return [item for item in CASES if item.startswith(prefix)]


def verify_variant(name, variant, verdicts):
    failures = []
    for item, reason in verdicts.items():
        if item == variant.target:
            if reason not in variant.reasons:
                failures.append(f"{item} 预期 {', '.join(variant.reasons)}，实际 {reason or 'PASS'}")
        elif reason and reason not in variant.related.get(item, ()):
            failures.append(f"{item} 意外失败：{reason}")
    for item, reason in verdicts.items():
        status = f"FAIL reason={reason}" if reason else "PASS"
        print(f"{name} {item} {status}", flush=True)
    if failures:
        raise RuntimeError("；".join(failures))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--answer-tree", type=Path, default=ROOT)
    parser.add_argument("--only", nargs="+", choices=list(VARIANTS))
    parser.add_argument("--output-dir", type=Path, default=Path("reports/lab2-negative"))
    args = parser.parse_args()
    chosen = list(dict.fromkeys(args.only or VARIANTS))
    output_dir = args.output_dir.resolve()

    failures = []
    try:
        output_dir.mkdir(parents=True, exist_ok=True)
        evidence = Path(tempfile.mkdtemp(prefix="run-", dir=output_dir))
        print(f"串口与评分证据 {evidence}", flush=True)
        with tempfile.TemporaryDirectory(prefix="aha-lab2-negative-") as work:
            tree = Path(work) / "answer"
            copy_checkout(args.answer_tree.resolve(), tree)
            control_items = list(dict.fromkeys(
                item for name in chosen for item in suite_items(VARIANTS[name])
            ))
            control = grade(tree, evidence / "control", control_items)
            if any(control.values()):
                details = ", ".join(f"{item}={reason}" for item, reason in control.items() if reason)
                raise RuntimeError(f"未修改的参考实现未通过对照：{details}")
            for name in chosen:
                variant = VARIANTS[name]
                originals = apply_variant(tree, variant.edits)
                try:
                    verdicts = grade(
                        tree, evidence / name, suite_items(variant),
                        structured_only=name == "N4",
                    )
                    verify_variant(name, variant, verdicts)
                    print(f"[PASS] LAB2_NEGATIVE.{name.upper()} target={variant.target}", flush=True)
                except (OSError, RuntimeError, ValueError, KeyError) as exc:
                    failures.append(f"{name}: {exc}")
                finally:
                    for path, original in originals.items():
                        path.write_bytes(original)
    except (OSError, RuntimeError, ValueError, KeyError) as exc:
        failures.append(str(exc))

    for failure in failures:
        print(failure, file=sys.stderr)
    if failures:
        print("[FAIL] LAB2_NEGATIVE reason=unexpected_result")
        return 1
    print(f"[PASS] LAB2_NEGATIVE variants={len(chosen)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
