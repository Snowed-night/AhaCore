"""Require each Lab 4 driver variant to fail for its targeted device mechanism."""

import argparse
import difflib
import hashlib
import json
import re
import subprocess
import sys
import tempfile
from dataclasses import dataclass, field
from pathlib import Path

from check_no_leak_lab4 import ROOT, build_env, copy_checkout, git
from fs_lab4 import SUBMISSION, write_json
from gradelib import parse_kv, parse_output


HISTORICAL_FIX = "79ea433118f1f32082885dd77078a749ba0c66e9"
BATCH_CANCEL = """                let before = self.pending.len();
                self.pending
                    .retain(|(_, item)| !Arc::ptr_eq(item, completion));
                state.remaining -= before - self.pending.len();
"""
EXIT = re.compile(r"(?m)^Shell: Process \d+ exited with code (\d+)\r?$")


@dataclass(frozen=True)
class Variant:
    target: str
    reason: str
    companions: tuple[str, ...]
    trace_case: int
    environment: dict[str, str] = field(default_factory=dict)

    @property
    def items(self):
        return (self.target, *self.companions)


VARIANTS = {
    "N1": Variant("IO_STAGE1.I1B", "descriptor_depth", ("IO_STAGE1.I1A", "IO_STAGE1.I1C"),
                  12, {"UTCORE_IO_MODE": "A"}),
    "N2": Variant("IO_STAGE3.I3A", "notify_not_batched", ("IO_STAGE3.I3B", "IO_STAGE1.I1B"),
                  31, {"UTCORE_IO_MODE": "B"}),
    "N3": Variant("IO_STAGE2.I2A", "not_coalesced", ("IO_STAGE2.I2C",),
                  21, {"UTCORE_IO_COALESCE": "0"}),
    "N4": Variant("IO_STAGE2.I2C", "stale_after_write", ("IO_STAGE2.I2A", "IO_STAGE2.I2B"), 23),
    "N5": Variant("IO_STAGE3.I3B", "batch_cleanup", ("IO_STAGE3.I3A", "IO_STAGE3.I3C"), 32),
}


def modified_driver(name, tree, original):
    if name == "N4":
        historical = git(tree, "show", f"{HISTORICAL_FIX}^:{SUBMISSION}").decode("utf-8")
        if "Arc::ptr_eq(entry, &completion)" not in historical or "request.write_sector()" in historical:
            raise RuntimeError("pre-fix driver does not include the historical read registration lifecycle")
        return historical
    if name == "N5":
        if original.count(BATCH_CANCEL) != 1:
            raise RuntimeError("could not locate batch cancellation in the reference disk driver")
        return original.replace(BATCH_CANCEL, "", 1)
    return original


def grade(tree, run, items, baseline, environment):
    run.mkdir(exist_ok=True)
    output = run / "grade.json"
    log = run / "grader.log"
    command = [
        sys.executable, str(tree / "UTtests/grade_lab4.py"), "--only", *items,
        "--baseline-json", str(baseline), "--output", str(output),
    ]
    with log.open("wb") as stream:
        proc = subprocess.run(command, cwd=tree, env=build_env() | environment,
                              stdout=stream, stderr=subprocess.STDOUT, timeout=600, check=False)
    if proc.returncode or not output.is_file():
        raise RuntimeError(f"grader infrastructure failed (exit {proc.returncode}), see {log}")
    report = json.loads(output.read_text(encoding="utf-8"))
    if report.get("infrastructure_error"):
        raise RuntimeError(f"grader infrastructure failed, see {output}")
    rows = [row for row in report["items"] if row["id"] in items]
    if len(rows) != len(items) or {row["id"] for row in rows} != set(items):
        raise RuntimeError(f"grader omitted or duplicated an item, see {output}")
    if invalid := [row["id"] for row in rows if row["status"] not in ("PASS", "FAIL")]:
        raise RuntimeError(f"items did not run to verdict: {', '.join(invalid)}, see {output}")
    return {row["id"]: row for row in rows}


def verify_result(name, variant, verdicts):
    for item in variant.items:
        row = verdicts[item]
        expected = ("FAIL", variant.reason) if item == variant.target else ("PASS", "")
        status, reason = row["status"], row.get("reason", "")
        print(f"{name} {item} {status} reason={reason or '-'}", flush=True)
        if status != expected[0] or (status == "FAIL" and reason != expected[1]):
            raise RuntimeError(f"{item}: expected {expected[0]} {expected[1]}, got {status} {reason}")


def trace_events(parsed, variant):
    events = [parse_kv(raw) for raw in parsed.traces]
    labels = (variant.trace_case, variant.target.lower())
    return [event for event in events if event.get("case") in labels]


def matching_evidence(name, variant, parsed):
    raw = parsed.raw
    exits = EXIT.findall(raw)
    if parsed.panicked or not exits or exits[-1] != ("1" if name == "N4" else "0"):
        return False
    events = trace_events(parsed, variant)
    seq = [event.get("seq") for event in events]
    if not seq or seq[0] not in (0, 1) or seq != list(range(seq[0], seq[0] + len(seq))):
        return False
    metric = parsed.metric(variant.target.lower()) or {}
    writes = [event for event in events if event.get("event") == "publish" and event.get("kind") == "write"]
    if name == "N1":
        return bool(writes and parsed.passed(variant.target) and metric.get("data_ok") == 1
                    and metric.get("io_mode") == 0 and metric.get("virtio_max_in_flight") == 1
                    and all(event.get("in_flight") == 1 for event in writes))
    if name == "N2":
        bells = [e for e in events if e.get("event") == "notify"]
        return bool(writes and bells and parsed.passed(variant.target) and metric.get("data_ok") == 1
                    and metric.get("io_mode") == 1 and metric.get("virtio_max_batch_per_notify") == 1
                    and all(event.get("requests", event.get("count")) == 1 for event in bells))
    if name == "N3":
        sector = metric.get("sector")
        reads = [event for event in events if event.get("event") == "publish"
                 and event.get("kind") == "read" and event.get("sector") == sector]
        return (parsed.passed(variant.target) and metric.get("data_ok") == 1
                and len({(event.get("pid"), event.get("tid")) for event in reads}) >= 2)
    if name == "N4":
        failure = parsed.fails.get(variant.target, {}).get("kv", {})
        old = [e for e in events if e.get("event") == "result" and e.get("kind") == "read"
               and e.get("tid") == 2 and e.get("ok") == 1]
        fences = [e for e in events if e.get("event") == "result" and e.get("kind") == "flush"
                  and e.get("tid") == 1 and e.get("ok") == 1]
        return (failure.get("observed") == 17 and failure.get("expected") == 34
                and bool(old) and bool(fences) and old[0]["seq"] < fences[-1]["seq"])
    failures = [e for e in events if e.get("event") == "result" and e.get("kind") == "write"
                and e.get("ok") == 0]
    return (parsed.passed(variant.target) and len(failures) == 1
            and any(event["seq"] > failures[0]["seq"] for event in writes))


def verify_evidence(name, variant, run):
    paths = sorted((run / "serial").rglob("*.log"))
    for path in paths:
        parsed = parse_output(path.read_text(encoding="utf-8", errors="replace"))
        if matching_evidence(name, variant, parsed):
            write_json(run / "evidence.json", {
                "variant": name, "target": variant.target, "reason": variant.reason,
                "trace_case": variant.trace_case, "log": str(path.relative_to(run)),
            })
            return
    raise RuntimeError(f"{variant.target}: matching raw device trace not found, see {run / 'serial'}")


def run_variant(name, variant, answer, work, run, baseline, original):
    driver = modified_driver(name, answer, original)
    path = work / SUBMISSION
    if path.read_text(encoding="utf-8") != original:
        raise RuntimeError("temporary reference driver differs from the original")
    run.mkdir()
    write_json(run / "variant.json", {
        "environment": variant.environment, "reference_sha256": hashlib.sha256(original.encode()).hexdigest(),
        "variant_sha256": hashlib.sha256(driver.encode()).hexdigest(),
        "historical_fix": HISTORICAL_FIX if name == "N4" else None,
    })
    patch = "".join(difflib.unified_diff(
        original.splitlines(keepends=True), driver.splitlines(keepends=True),
        fromfile=f"a/{SUBMISSION}", tofile=f"b/{SUBMISSION}",
    ))
    (run / "driver.patch").write_text(patch, encoding="utf-8")
    try:
        if patch:
            path.write_text(driver, encoding="utf-8")
        verdicts = grade(work, run, variant.items, baseline, variant.environment)
        verify_result(name, variant, verdicts)
        verify_evidence(name, variant, run)
    finally:
        if patch:
            path.write_text(original, encoding="utf-8")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--answer-tree", type=Path, default=ROOT.parent / "repo-lab4-answer")
    parser.add_argument("--baseline-json", type=Path,
                        default=Path("/opt/oj/baselines/baseline_lab4_mode_a.json"))
    parser.add_argument("--only", nargs="+", choices=tuple(VARIANTS))
    parser.add_argument("--output-dir", type=Path, default=Path("reports/lab4-negative"))
    args = parser.parse_args()
    answer = args.answer_tree.resolve()
    baseline = args.baseline_json.resolve()
    output = args.output_dir.resolve()
    chosen = tuple(dict.fromkeys(args.only or VARIANTS))
    failures = []
    try:
        original = (answer / SUBMISSION).read_text(encoding="utf-8")
        output.mkdir(parents=True, exist_ok=True)
        evidence = Path(tempfile.mkdtemp(prefix="run-", dir=output))
        print(f"raw evidence: {evidence}", flush=True)
        with tempfile.TemporaryDirectory(prefix="lab4-negative-") as temporary:
            tree = Path(temporary) / "answer"
            copy_checkout(answer, tree)
            control_items = tuple(dict.fromkeys(item for name in chosen for item in VARIANTS[name].items))
            control = grade(tree, evidence / "control", control_items, baseline, {})
            if failed := {key: row.get("reason") for key, row in control.items() if row["status"] != "PASS"}:
                raise RuntimeError(f"unmodified reference did not pass control cases: {failed}")
            for name in chosen:
                variant = VARIANTS[name]
                try:
                    run_variant(name, variant, answer, tree, evidence / name, baseline, original)
                    print(f"[PASS] LAB4_NEGATIVE.{name} target={variant.target}", flush=True)
                except (OSError, RuntimeError, ValueError, KeyError, subprocess.SubprocessError) as exc:
                    failures.append(f"{name}: {exc}")
    except (OSError, RuntimeError, ValueError, KeyError, subprocess.SubprocessError) as exc:
        failures.append(str(exc))

    for failure in failures:
        print(failure, file=sys.stderr)
    if failures:
        print("[FAIL] LAB4_NEGATIVE reason=unexpected_result")
        return 1
    print(f"[PASS] LAB4_NEGATIVE variants={len(chosen)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
