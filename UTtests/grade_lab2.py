"""AhaCore Lab 2 的独立子项评分。"""

import argparse
import hashlib
import json
import math
import os
import statistics
import subprocess
import time
from dataclasses import dataclass
from pathlib import Path

from gradelib import Item, Report, parse_output, parse_kv
from qemu import build_kernel, run_app


@dataclass(frozen=True)
class Case:
    app: str
    selector: str | None = None
    legacy: str | None = None


PERF = "ch5b_lab2_perf"
STAGE3 = "ch5b_ipc_stage3"
REG = "ch5b_lab2_reg"
LEGACY = (
    Case("ch5b_ipc_probe", legacy="IPC_TEST PASS"),
    Case("ch7b_pipe_large_test", legacy="pipe_large_test passed!"),
    Case("ch8b_threads_arg", legacy="threads with arg test passed!"),
    Case("ch8b_test_condvar", legacy="test_condvar passed!"),
    Case("ch5b_cow_probe", legacy="COW_TEST PASS"),
)
CASES = {
    "LAB2_REG.R1": (5, "写时复制", (LEGACY[4], Case(REG, "1"))),
    "LAB2_REG.R2": (5, "线程级 MLFQ", (Case("ch5b_mlfq_probe", legacy="MLFQ_TEST PASS"), Case(REG, "2"))),
    "LAB2_REG.R3": (5, "并发与管道", LEGACY[1:4]),
    "IPC_STAGE1.W1A": (6, "waitpid", (Case("ch5b_ipc_stage1", "1"),)),
    "IPC_STAGE1.W1B": (6, "waittid", (Case("ch5b_ipc_stage1", "2"),)),
    "IPC_STAGE1.W1C": (7, "空读与满写", (Case("ch5b_ipc_stage1", "3"),)),
    "IPC_STAGE1.W1D": (6, "端点关闭与退出", (Case("ch5b_ipc_stage1", "4"),)),
    "IPC_STAGE2.P2A": (9, "短写原子性", (Case("ch5b_ipc_stage2", "1"),)),
    "IPC_STAGE2.P2B": (8, "按需唤醒", (Case("ch5b_ipc_stage2", "2"),)),
    "IPC_STAGE2.P2C": (8, "跨环复制与唤醒接力", (Case("ch5b_ipc_stage2", "3"),)),
    "IPC_STAGE3.S3A": (7, "映射参数与回滚", (Case(STAGE3, "1"), Case(STAGE3, "5"))),
    "IPC_STAGE3.S3B": (8, "共享与私有 COW", (Case(STAGE3, "2"), LEGACY[0])),
    "IPC_STAGE3.S3C": (5, "多代共享与回收", (Case(STAGE3, "3"),)),
    "IPC_STAGE3.S3D": (5, "多页共享传输", (Case(STAGE3, "4"),)),
    "LAB2_PERF.Q1": (1, "阻塞等待开销", (Case(PERF, "1"),)),
    "LAB2_PERF.Q2": (1, "唤醒延迟", (Case(PERF, "2"),)),
    "LAB2_PERF.Q3": (1, "跨环及大块管道", (Case(PERF, "3"),)),
    "LAB2_PERF.Q4": (1, "共享内存传输", (Case(PERF, "4"),)),
}


def fingerprint():
    qemu = subprocess.check_output(["qemu-system-riscv64", "--version"], text=True).splitlines()[0]
    cpu = Path("/proc/cpuinfo").read_text()
    model = next((l.split(":", 1)[1].strip() for l in cpu.splitlines()
                  if l.startswith("model name")), "unknown")
    return {"cores": sorted(os.sched_getaffinity(0)), "cpu": model, "qemu": qemu}


def write_grade(path, data):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    content = {key: value for key, value in data.items() if key != "grade_json_sha256"}
    encoded = json.dumps(content, sort_keys=True, ensure_ascii=False, allow_nan=False,
                         separators=(",", ":")).encode()
    content["grade_json_sha256"] = hashlib.sha256(encoded).hexdigest()
    temp = path.with_suffix(".tmp")
    temp.write_text(json.dumps(content, ensure_ascii=False, indent=2, allow_nan=False) + "\n",
                    encoding="utf-8")
    temp.replace(path)


def is_number(value):
    return type(value) in (float, int) and math.isfinite(value) and value >= 0


def perf_key(row):
    case = row.get("case")
    if case in ("perf.a", "perf.b"):
        return case, row.get("path")
    if case == "perf.c":
        return case, row.get("chunk")
    if case == "perf.d":
        return case, row.get("path"), row.get("bytes")
    return None


PERF_FIELDS = {
    "perf.a": "wait_ms block_cnt dispatch_cnt idle_dispatch idle_yield worker_progress worker_elapsed_us worker_run_us window_us data_ok",
    "perf.b": "rounds samples total_us p50_us p95_us max_us data_ok",
    "perf.c": "bytes read_calls write_calls read_bytes write_bytes elapsed_us mib_s rdinstret rdcycle data_ok",
    "perf.d": "chunk read_calls write_calls read_bytes write_bytes shm_map_ok_cnt elapsed_us mib_s rdinstret rdcycle data_ok",
}
PERF_KEYS = {
    ("perf.a", "block"), ("perf.b", "pipe_pingpong"), ("perf.b", "waittid"),
    ("perf.c", 512), ("perf.c", 4096),
    *(("perf.d", path, size) for path in ("pipe", "shm") for size in (65_536, 262_144)),
}


def performance_complete(rows):
    required = [row for row in rows if row.get("case") in PERF_FIELDS]
    return (
        len(required) == len(PERF_KEYS)
        and {perf_key(row) for row in required} == PERF_KEYS
        and all(is_number(row.get(field))
                for row in required for field in PERF_FIELDS[row["case"]].split())
    )


def load_baseline(path):
    payload = json.loads(path.read_text(encoding="utf-8"))
    if payload["environment"] != fingerprint():
        raise ValueError("baseline_environment_mismatch")
    kernel = path.with_name("baseline_lab2_poll.bin")
    if hashlib.sha256(kernel.read_bytes()).hexdigest() != payload["kernel_sha256"]:
        raise ValueError("baseline_kernel_hash_mismatch")
    rows = payload["samples"]
    for key in (("perf.a", "poll"), ("perf.c", 512), ("perf.c", 4096)):
        if not any(perf_key(row) == key and row.get("data_ok") == 1 for row in rows):
            raise ValueError("missing_baseline_row")
    for field in ("idle_dispatch", "idle_yield"):
        values = [r.get(field) for r in rows if perf_key(r) == ("perf.a", "poll")]
        if not all(is_number(v) and v > 0 for v in values):
            raise ValueError("baseline_has_no_polling")
    return payload


def relative_a(rows, baseline):
    student = next((row for row in rows if perf_key(row) == ("perf.a", "block")), None)
    official = [row for row in baseline if perf_key(row) == ("perf.a", "poll")]
    return student is not None and bool(official) and all(
        is_number(student.get(field)) and 10 * student[field] <= statistics.median(r[field] for r in official)
        for field in ("idle_dispatch", "idle_yield")
    )


def performance_board(rows, baseline):
    result = []
    for row in rows:
        key = perf_key(row)
        if key is None:
            continue
        ref = []
        if key == ("perf.a", "block"):
            ref = [r for r in baseline if perf_key(r) == ("perf.a", "poll")]
        elif key[0] == "perf.c":
            ref = [r for r in baseline if perf_key(r) == key]
        elif key[0] == "perf.d" and key[1] == "shm":
            ref = [r for r in rows if perf_key(r) == ("perf.d", "pipe", key[2])]
        values = {}
        for field in ("elapsed_us", "mib_s", "rdinstret", "rdcycle", "idle_dispatch",
                      "idle_yield", "worker_elapsed_us"):
            value = row.get(field)
            targets = [r[field] for r in ref if is_number(r.get(field)) and r[field] > 0]
            valid_csr = field not in ("rdinstret", "rdcycle") or (
                row.get("csr_supported") == 1 and all(r.get("csr_supported") == 1 for r in ref)
            )
            if is_number(value):
                values[field] = value / statistics.median(targets) if targets and valid_csr else None
        result.append({"key": key, "metrics": row, "ratios_to_baseline": values,
                       "csr_semantics": "tcg_host_ticks"})
    return result


def mlfq_reason(parsed):
    phases = ("demote", "preempt", "boost", "same_epoch")
    metrics = [r for r in parsed.metric_all("lab2_reg.r2") if "phase" in r]
    rows = {r["phase"]: r for r in metrics}
    if set(rows) != set(phases) or len(metrics) != 4:
        return "missing_mlfq_window"
    events = [parse_kv(t) for t in parsed.traces]
    prefix = {
        phase: [r for r in events if r.get("case") == "lab2_reg.r2" and r.get("phase") == phase]
        for phase in phases
    }
    for phase, row in rows.items():
        if row.get("workers_ok") != 1 or row.get("trace_ok") != 1 or not prefix[phase]:
            return "invalid_mlfq_window"
        if [r["seq"] for r in prefix[phase]] != list(range(len(prefix[phase]))):
            return "invalid_mlfq_trace"
    demote = rows["demote"]
    for tid in (demote["a_tid"], demote["b_tid"]):
        task = [e for e in prefix["demote"] if (e["pid"], e["tid"]) == (demote["pid"], tid)]
        charges = [e for e in task if e["event"] == "charge"]
        for level in (0, 1):
            if not any(e["level"] == level and e["exhausted"] == 1 for e in charges):
                return "missing_demotion"
            if not any(e["event"] == "dispatch" and e["level"] == level + 1 for e in task):
                return "missing_lower_dispatch"
        if not all(e["remaining_us_after"] == max(e["remaining_us_before"] - e["run_us"], 0)
                   for e in charges):
            return "wrong_charge"
    preempt = rows["preempt"]
    history = prefix["preempt"]
    victims = [e for e in history if e["pid"] == preempt["pid"]
               and e["tid"] in (preempt["a_tid"], preempt["b_tid"])
               and e["event"] == "enqueue" and e.get("reason") == "preempt" and e.get("level") == 1]
    valid_preempt = False
    for event in victims:
        before = [e for e in history if e["seq"] < event["seq"]]
        after = [e for e in history if e["seq"] > event["seq"]]
        if not any(e["event"] == "feed" and e["pid"] == preempt["c_pid"] for e in before):
            continue
        workers = [e for e in after if e["event"] == "dispatch" and e["pid"] == preempt["pid"]
                   and e["tid"] in (preempt["a_tid"], preempt["b_tid"])]
        child_dispatched = any(e["event"] == "dispatch" and e["pid"] == preempt["c_pid"]
                               for e in after if not workers or e["seq"] < workers[0]["seq"])
        if (event["position"] == "front" and event["remaining_us"] > 0 and workers
                and workers[0]["tid"] == event["tid"] and workers[0]["remaining_us"] == event["remaining_us"]
                and child_dispatched):
            valid_preempt = True
            break
    if not valid_preempt:
        return "preempt_not_front"
    for phase in ("boost", "same_epoch"):
        row = rows[phase]
        task = [e for e in prefix[phase] if (e["pid"], e["tid"]) == (row["pid"], row["a_tid"])]
        wakes = [e for e in task if e["event"] == "wake" and e["level_before"] == 2]
        if row.get("block_delta") != 1 or row.get("wake_delta") != 1 or len(wakes) != 1:
            return "missing_block_wake"
        w = wakes[0]
        crossed = w["blocked_at"] <= w["last_boost_us"]
        if phase == "boost":
            if not crossed or w["level_after"] != 0 or w["remaining_us_after"] != 10_000:
                return "missing_boost_catchup"
        elif crossed or w["level_after"] != 2 or w["remaining_us_after"] != w["remaining_us_before"]:
            return "unexpected_boost_on_wake"
    return ""


def run_case(item_id, case, kernel, log_dir):
    output, meta = run_app(
        case.app, kernel=kernel, case_key=case.selector,
        timeout=30 if case.app != PERF else 60,
        retries=3 if item_id == "LAB2_REG.R2" else 0,
    )
    log_dir.mkdir(parents=True, exist_ok=True)
    (log_dir / f"{item_id}-{case.app}-{case.selector or 'legacy'}.log").write_text(
        output, encoding="utf-8"
    )
    parsed = parse_output(output)
    if meta["panicked"]:
        return "guest_panic", parsed
    if meta["stage"] == "boot":
        return "boot_timeout", parsed
    if item_id in parsed.fails:
        return parsed.reason(item_id), parsed
    if meta["timed_out"]:
        return "timeout", parsed
    if not meta["exit_ok"]:
        return "guest_exit", parsed
    if case.legacy:
        return ("" if case.legacy in output.splitlines() else "legacy_marker"), parsed
    if item_id == "LAB2_REG.R2":
        return mlfq_reason(parsed), parsed
    terminal = sum(line.split()[:2] == ["[PASS]", item_id] for line in output.splitlines())
    return ("" if terminal == 1 else "missing_or_duplicate_result"), parsed


def grade(args):
    wanted = list(CASES) if not args.only else args.only
    if args.stage:
        wanted = [name for name in wanted if name.startswith(f"IPC_STAGE{args.stage}.")]
    full = not args.stage and not args.only
    total = sum(CASES[name][0] for name in wanted) + (1 if full else 0)
    report = Report(auto_max=total)
    rows = []
    log_dir = args.output.parent / "serial"
    try:
        baseline = load_baseline(args.baseline_json) if args.baseline_json else {}
        if args.oj and not baseline:
            raise ValueError("missing_baseline")
        if not args.kernel:
            if args.oj:
                for name in ("PIPE_MODE", "PIPE_COPY"):
                    os.environ.pop(name, None)
            build_kernel(chapter=8)
    except (OSError, subprocess.CalledProcessError, ValueError, KeyError) as exc:
        data = report.to_json({"status": "infra_error", "reason": str(exc), "auto_score": None,
                               "total_score": None})
        write_grade(args.output, data)
        print(f"[FAIL] LAB2_GRADE reason=build_or_baseline_error detail={exc}")
        return 2
    official = baseline.get("samples", [])
    for name in wanted:
        weight, label, cases = CASES[name]
        item = Item(name, label, weight)
        start = time.monotonic()
        for case in cases:
            if getattr(args, "structured_only", False) and case.legacy:
                continue
            reason, parsed = run_case(name, case, args.kernel, log_dir)
            item.metrics[case.app + (f".{case.selector}" if case.selector else "")] = parsed.metrics
            rows.extend(parsed.metrics)
            if not item.reason and reason:
                item.reason = reason
        if name == "LAB2_PERF.Q1" and not item.reason and official and not relative_a(rows, official):
            item.reason = "polling_reduction"
        item.duration_s = time.monotonic() - start
        if not item.reason:
            item.status, item.score = "PASS", weight
        report.add(item)
        print(f"[{item.status}] {name}" + (f" reason={item.reason}" if item.reason else ""), flush=True)
    if full:
        ok = performance_complete(rows)
        item = Item("LAB2_PERF.Q0", "性能数据完整性", 1, "PASS" if ok else "FAIL", int(ok),
                    "" if ok else "metric_missing")
        report.add(item)
        print(f"[{item.status}] {item.id}" + (f" reason={item.reason}" if item.reason else ""))
    payload = report.to_json({
        "status": "ok",
        "total_score": None,
        "git_commit": args.submission_commit,
        "baseline_id": baseline.get("kernel_sha256"),
        "mechanism_metrics": {item.id: item.metrics for item in report.items if item.metrics},
        "time_metrics": [r for r in rows if any(key.endswith("_us") for key in r)],
        "performance_board": performance_board(rows, official),
    })
    write_grade(args.output, payload)
    return int(not args.oj and report.auto_score != total)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--oj", action="store_true")
    parser.add_argument("--baseline-json", type=Path)
    parser.add_argument("--kernel", type=Path)
    parser.add_argument("--stage", type=int, choices=[1, 2, 3])
    parser.add_argument("--only", nargs="+", choices=list(CASES))
    parser.add_argument("--output", type=Path, default=Path("reports/grade.json"))
    parser.add_argument("--submission-commit")
    parser.add_argument("--structured-only", action="store_true",
                        help="只在定向变体中运行结构化目标")

    args = parser.parse_args()
    if args.structured_only and (
        args.oj or not args.only or any(all(case.legacy for case in CASES[name][2]) for name in args.only)
    ):
        parser.error("--structured-only requires non-OJ --only")
    return grade(args)


if __name__ == "__main__":
    raise SystemExit(main())
