"""Validate Lab 3 grading against five isolated filesystem behavior variants."""

import argparse
import json
import re
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

from check_no_leak_lab3 import build_env, copy_checkout, git
from gradelib import parse_kv


ROOT = Path(__file__).resolve().parents[1]
STARTER = "539dd4ca6ea30c45d36e0e509f02ae661e787834"
TRANSACTIONS = "easy-fs/src/durable/transactions.rs"
STAGE1 = tuple(f"FS_STAGE1.D1{case}" for case in "ABCD")
STAGE2 = tuple(f"FS_STAGE2.L2{case}" for case in "ABC")
STAGE3 = tuple(f"FS_STAGE3.J3{case}" for case in "ABCD")
EXTENSIONS = tuple(f"EXT4.E{case}" for case in "123")


@dataclass(frozen=True)
class Edit:
    path: str
    old: str
    new: str


@dataclass(frozen=True)
class Variant:
    target: str
    reason: str
    items: tuple[str, ...]
    edits: tuple[Edit, ...]
    related: dict[str, tuple[str, ...]] = field(default_factory=dict)


def variants(answer):
    starter = git(answer, "show", f"{STARTER}:easy-fs/src/durable.rs").decode("utf-8")
    fifo = """            let cache = self.cache.lock();
            if let Some(entry) = cache.iter().find(|entry| entry.0 == id) { return Ok(entry.1); }"""
    direct = """        self.dev.write_blocks(&batch)?;
        self.dev.flush()?;"""
    if fifo not in starter or direct not in starter:
        raise RuntimeError(f"{STARTER}: 缺少原始 FIFO 或直写片段")
    return {
        "N1": Variant("FS_STAGE2.L2A", "lru_wrong_victim", STAGE2, (Edit(
            TRANSACTIONS,
            """            let mut cache = self.cache.lock();
            if let Some(i) = cache.iter().position(|entry| entry.0 == id) {
                if cfg!(fs_cache = "fifo") {
                    return Ok(cache[i].1);
                }
                let entry = cache.remove(i).unwrap();
                cache.push_back(entry);
                return Ok(entry.1);
            }""",
            fifo,
        ),), {"FS_STAGE2.L2B": ("hot_blocks_reread", "lru_no_device_saving", "cache_read_limit")}),
        "N2": Variant("FS_STAGE3.J3D", "wal_disk_order", STAGE3, (Edit(
            TRANSACTIONS, 'let committed = if cfg!(fs_wal = "off") {', "let committed = if true {",
        ),), {"FS_STAGE3.J3C": ("recovery_fence_missing",)}),
        "N3": Variant("FS_STAGE3.J3C", "recovery_fence_missing", STAGE3, (
            Edit(
                TRANSACTIONS,
                """            if group.recovery_required {
                return Err(IoError::RecoveryRequired);
            }
            if !group.committing {""",
                "            if !group.committing {",
            ),
            Edit(
                TRANSACTIONS,
                """            if group.recovery_required {
                return Err(IoError::RecoveryRequired);
            }
            if !group.committing && group.epoch == view.epoch {""",
                "            if !group.committing && group.epoch == view.epoch {",
            ),
            Edit(
                TRANSACTIONS,
                """            if group.recovery_required {
                return Err(IoError::RecoveryRequired);
            }
            if group.committing""",
                "            if group.committing",
            ),
        )),
        "N4": Variant("FS_STAGE1.D1B", "chdir_file_accepted", STAGE1, (Edit(
            "os/src/fs/durable.rs",
            """        let id = fs.lookup(cwd, &name)?;
        if fs.is_dir(id)? { Ok(id) } else { Err(IoError::Invalid) }""",
            "        fs.lookup(cwd, &name)",
        ),)),
        "N5": Variant("EXT4.E3", "no_group_commit", EXTENSIONS, (Edit(
            TRANSACTIONS,
            """            if first {
                (self.yield_task)();
            }
            self.finish_group(&ticket)?;""",
            """            if first {
                let result = self.finish_group(&ticket);
                (self.yield_task)();
                result?;
            }
            self.finish_group(&ticket)?;""",
        ),)),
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


def grade(tree, run_dir, items, baseline):
    run_dir.mkdir()
    output = run_dir / "grade.json"
    log = run_dir / "grader.log"
    command = [sys.executable, str(tree / "UTtests/grade_lab3.py"), "--only", *items,
               "--output", str(output), "--baseline-json", str(baseline)]
    if any(item.startswith("EXT4.") for item in items):
        command.extend(("--extensions", "E1", "E2", "E3"))
    with log.open("wb") as stream:
        result = subprocess.run(command, cwd=tree, env=build_env(), stdout=stream,
                                stderr=subprocess.STDOUT, check=False)
    if result.returncode != 0 or not output.is_file():
        raise RuntimeError(f"评分基础设施失败（退出码 {result.returncode}），见 {log}")
    report = json.loads(output.read_text(encoding="utf-8"))
    if report.get("infrastructure_error"):
        raise RuntimeError(f"评分基础设施失败：{report['infrastructure_error']}，见 {log}")
    rows = [row for row in report["items"] if row["id"] in items]
    if len(rows) != len(items) or {row["id"] for row in rows} != set(items):
        raise RuntimeError(f"评分结果缺少子项或出现重复，见 {output}")
    rejected = [row["id"] for row in rows if row["status"] not in {"PASS", "FAIL"}]
    if rejected:
        raise RuntimeError(f"子项未实际运行：{', '.join(rejected)}，见 {output}")
    if any(row["status"] == "FAIL" and not row.get("reason") for row in rows):
        raise RuntimeError(f"评分失败行缺少原因，见 {output}")
    return {row["id"]: row["reason"] if row["status"] == "FAIL" else "" for row in rows}


def test_failed(log, test):
    return bool(re.search(rf"(?m)^test {re.escape(test)} \.\.\. (?:FAILED|.*\n(?:.+\n)*?FAILED)$", log)
                or re.search(rf"(?m)^\s+{re.escape(test)}$", log)) and "test result: FAILED." in log


def verify_evidence(variant, run_dir):
    logs = [path.read_text(encoding="utf-8", errors="replace")
            for path in sorted(run_dir.rglob("*.log")) if path.name != "grader.log"]
    if not logs:
        raise RuntimeError(f"缺少原始测试证据：{run_dir}")
    target = variant.target
    if target == "FS_STAGE2.L2A":
        valid = any(test_failed(log, "l2a_lru_eviction") for log in logs)
    elif target == "FS_STAGE3.J3D":
        valid = False
        for log in logs:
            direct = [event for line in log.splitlines() if line.startswith("[TRACE] ")
                      if (event := parse_kv(line[8:])).get("case") == "fs_stage3.j3d"]
            writes = [event for event in direct if event.get("event") == "write"]
            flushes = [event for event in direct if event.get("event") == "flush"]
            if ("[PASS] FS_STAGE3.J3D" in log and writes and len(flushes) == 1
                    and all(event.get("region") == "home" for event in writes)):
                valid = True
                break
    elif target == "FS_STAGE3.J3C":
        valid = any(test_failed(log, "j3c_recovery_fence") for log in logs)
    elif target == "FS_STAGE1.D1B":
        valid = any("[FAIL] FS_STAGE1.D1B reason=chdir_file_accepted" in log for log in logs)
    else:
        valid = any(test_failed(log, "independent_writers_share_one_log_header")
                    and "no_group_commit" in log for log in logs)
    if not valid:
        raise RuntimeError(f"{target}: 原始日志缺少针对性失败证据，见 {run_dir}")


def verify_variant(name, variant, verdicts):
    for item in variant.items:
        reason = verdicts[item]
        status = f"FAIL reason={reason}" if reason else "PASS"
        print(f"{name} {item} {status}", flush=True)
        if item == variant.target:
            if reason != variant.reason:
                raise RuntimeError(f"{item} 预期 {variant.reason}，实际 {reason or 'PASS'}")
        elif reason and reason not in variant.related.get(item, ()):
            raise RuntimeError(f"{item} 意外失败：{reason}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--answer-tree", type=Path, default=ROOT)
    parser.add_argument("--baseline-json", type=Path,
                        default=Path("/opt/oj/baselines/baseline_lab3_fifo.json"))
    parser.add_argument("--only", nargs="+", choices=("N1", "N2", "N3", "N4", "N5"))
    parser.add_argument("--output-dir", type=Path, default=Path("reports/lab3-negative"))
    args = parser.parse_args()
    answer = args.answer_tree.resolve()
    baseline = args.baseline_json.resolve()
    output_dir = args.output_dir.resolve()
    failures = []
    try:
        cases = variants(answer)
        chosen = list(dict.fromkeys(args.only or cases))
        output_dir.mkdir(parents=True, exist_ok=True)
        evidence = Path(tempfile.mkdtemp(prefix="run-", dir=output_dir))
        print(f"原始轨迹与评分证据 {evidence}", flush=True)
        with tempfile.TemporaryDirectory(prefix="aha-lab3-negative-") as work:
            tree = Path(work) / "answer"
            copy_checkout(answer, tree)
            control_items = tuple(dict.fromkeys(item for name in chosen for item in cases[name].items))
            control = grade(tree, evidence / "control", control_items, baseline)
            if any(control.values()):
                details = ", ".join(f"{item}={reason}" for item, reason in control.items() if reason)
                raise RuntimeError(f"未修改的参考实现未通过对照：{details}")
            for name in chosen:
                variant = cases[name]
                run_dir = evidence / name
                try:
                    originals = apply_variant(tree, variant.edits)
                    try:
                        verdicts = grade(tree, run_dir, variant.items, baseline)
                        verify_variant(name, variant, verdicts)
                        verify_evidence(variant, run_dir)
                        print(f"[PASS] LAB3_NEGATIVE.{name} target={variant.target}", flush=True)
                    finally:
                        for path, original in originals.items():
                            path.write_bytes(original)
                except (OSError, RuntimeError, ValueError, KeyError) as exc:
                    failures.append(f"{name}: {exc}")
    except (OSError, RuntimeError, ValueError, KeyError) as exc:
        failures.append(str(exc))

    for failure in failures:
        print(failure, file=sys.stderr)
    if failures:
        print("[FAIL] LAB3_NEGATIVE reason=unexpected_result")
        return 1
    print(f"[PASS] LAB3_NEGATIVE variants={len(chosen)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
