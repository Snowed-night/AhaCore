"""Score the 17 Lab 4 functional and performance items."""
import argparse
import hashlib
import json
from pathlib import Path
import re
import statistics
import subprocess
import tempfile
import time

from fs_lab4 import Evidence, Image, SUBMISSION, environment, events, fixture, sha256, trace_valid
from gradelib import Item, git_commit
from lab3_mlfq import mlfq_reason
from lab4_samples import counts_for, physical, sample_a, sample_b, sample_c, two_boots
from qemu import ROOT, build_kernel

ITEMS = {
    "LAB4_REG.R1": 5, "LAB4_REG.R2": 5, "LAB4_REG.R3": 5,
    "IO_STAGE1.I1A": 8, "IO_STAGE1.I1B": 9, "IO_STAGE1.I1C": 8,
    "IO_STAGE2.I2A": 9, "IO_STAGE2.I2B": 8, "IO_STAGE2.I2C": 8,
    "IO_STAGE3.I3A": 9, "IO_STAGE3.I3B": 8, "IO_STAGE3.I3C": 8,
    **{f"LAB4_PERF.P{i}": 1 for i in range(5)},
}

def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"),
                      allow_nan=False).encode()


def baseline(path, required, env):
    if path is None:
        if required:
            raise ValueError("missing official baseline")
        return {}
    data = json.loads(path.read_text())
    signature = data.pop("baseline_id")
    if hashlib.sha256(canonical(data)).hexdigest() != signature or data["env"] != env:
        raise ValueError("baseline signature or environment mismatch")
    binary = path.with_suffix(".bin")
    if (required or binary.exists()) and sha256(binary) != data["binary_sha256"]:
        raise ValueError("baseline kernel mismatch")
    if not data["a"] or {r["k"] for r in data["b"]} != {1, 2, 4}:
        raise ValueError("missing baseline samples")
    return dict(data, baseline_id=signature)


class Grader:
    def __init__(self, evidence, temp, seed, official):
        self.e = evidence
        self.temp = temp
        self.seed = seed
        self.official = official
        self.samples = {}

    def disk(self, name, kind="empty"):
        return fixture(self.e.fixture_path, kind, self.temp / f"{name}.img")

    def regression(self, key):
        disk = self.disk(f"reg-{key}")
        metrics = []
        if key == "R1":
            apps = (("cow_probe", None, "COW_TEST PASS"), ("mlfq_probe", None, "MLFQ_TEST PASS"),
                    ("lab2_reg", "1", "LAB2_REG.R1"), ("lab2_reg", "2", None))
        elif key == "R2":
            apps = (("ipc_probe", None, "IPC_TEST PASS"), ("lab3_reg", "3", "LAB3_REG.R2"))
        else:
            apps = (("fs_write", None, "FS_WRITE PASS"), ("fs_read", None, "FS_READ PASS"))
        for i, (app, selector, marker) in enumerate(apps):
            parsed, reason = self.e.guest(f"{key}-{i}-{app}", "ch5b_" + app, disk, selector, marker,
                                         retries=3 if key == "R1" and selector == "2" else 0)
            metrics.extend(parsed.metrics)
            if reason:
                return {"guest": metrics}, reason
        if key == "R1":
            return {"guest": metrics}, mlfq_reason(parsed)
        if key == "R2":
            row = parsed.metric("lab3_reg.r2") or {}
            if not (row.get("block_delta", 0) > 0 and row.get("wake_delta", 0) > 0
                    and all(row.get(f"idle_{field}_delta") == 0 for field in ("dispatch", "yield", "wake"))):
                return {"guest": metrics}, "pipe_wait_evidence"
        if key == "R3":
            host = []
            for target in ("stage1_directory", "lab3_cache", "journal_recovery", "lab3_perf"):
                parsed, reason = self.e.host(f"R3-{target}", target)
                host.extend(parsed.metrics)
                if reason:
                    return {"guest": metrics, "host": host}, reason
            return {"guest": metrics, "host": host}, ""
        return {"guest": metrics}, ""

    def stage1(self, key):
        app = "ch5b_io_stage1"
        case, marker = f"io_stage1.{key.lower()}", f"IO_STAGE1.{key}"
        disk = self.disk(key, "mixed")
        if key == "I1C":
            parsed, boot, reason = two_boots(self.e, disk, self.seed, key, app, "34", marker, case)
            row = parsed.metric(case, phase="write") or {}
            trace = events(parsed, 13)
            writers = {(e["pid"], e["tid"]) for e in trace if e["event"] == "upper_batch"}
            readers = [e for e in trace if e["event"] == "publish" and e["kind"] == "read"]
            reason = reason or physical(trace, row)
            if not reason and (len(writers) < 2 or not readers or row.get("workers_ok") != 3):
                reason = "interleaved_queue"
            return {"guest": [row, boot]}, reason

        parsed, reason = self.e.guest(key, app, disk, "1" if key == "I1A" else "2", marker, seed=self.seed)
        rows = parsed.metric_all(case)
        if reason:
            return {"guest": rows}, reason
        if key == "I1A":
            for phase, number in (("read", 11), ("write", 14)):
                row = parsed.metric(case, phase=phase) or {}
                trace = events(parsed, number)
                reason = physical(trace, row)
                names = [e["event"] for e in trace]
                if not reason and (not row.get("ext_irq_cnt") or not row.get("io_block_cnt")
                                   or not row.get("io_wakeup_cnt")):
                    reason = "polling_wait"
                if not reason and not (names.index("publish") < names.index("block")
                                       < names.index("complete") < names.index("wake")):
                    reason = "interrupt_order"
                if reason:
                    break
        else:
            trace = events(parsed, 12)
            row = parsed.metric(case) or {}
            reason = physical(trace, row)
            if not reason:
                batch_start = next((i for i, e in enumerate(trace) if e["event"] == "upper_batch"), len(trace))
                first = trace[batch_start + 1:]
                before_completion = []
                for e in first:
                    if e["event"] == "complete":
                        break
                    if e["event"] == "publish" and e["kind"] == "write":
                        before_completion.append(e)
                batch = trace[batch_start] if batch_start < len(trace) else {}
                if (batch.get("count", 0) < 8 or len(before_completion) != 5
                        or before_completion[-1]["free"] != 1 or not row.get("virtio_desc_backpressure_cnt")
                        or row["virtio_max_in_flight"] < 5):
                    reason = "descriptor_depth"
                else:
                    writes = [e["sector"] for e in first if e["event"] == "publish" and e["kind"] == "write"]
                    if writes[:batch["count"]] != list(range(batch["sector"], batch["sector"] + batch["count"])):
                        reason = "queue_order"
        return {"guest": rows}, reason

    def stage2(self, key):
        marker = f"IO_STAGE2.{key}"
        if key == "I2C":
            parsed, reason = self.e.guest(key, "ch5b_fs_read_after_write", self.disk(key),
                                         marker="FS_READ_AFTER_WRITE PASS")
            trace = events(parsed, 23)
            hold = next((e["seq"] for e in trace if e["event"] == "order_old_completed"), -1)
            older = [e for e in trace if e["event"] == "result" and e["tid"] == 2
                     and e["kind"] == "read" and e["seq"] < hold]
            target = older[-1]["sector"] if older else None
            writes = [e["seq"] for e in trace if e["event"] == "result" and e["kind"] == "write"
                      and e["sector"] == target and e["seq"] > hold]
            reads = [e["seq"] for e in trace if e["event"] == "publish" and e["kind"] == "read"
                     and e["sector"] == target and e["tid"] == 0]
            ordered = bool(writes and any(seq > writes[-1] for seq in reads)
                           and trace_valid(trace) and older)
            observed = re.search(r"FS_READ_AFTER_WRITE observed=(\d+) expected=34", parsed.raw)
            row = {"observed": int(observed.group(1)) if observed else None,
                   "expected": 34, "old_completed": int(hold >= 0), "fresh_io": int(ordered)}
            return row, parsed.reason(marker) or reason or ("" if ordered else "order_evidence")
        disk = self.disk(key, "hot")
        sector = Image(disk).file("hot")[2][0]
        number = 21 if key == "I2A" else 22
        parsed, reason = self.e.guest(key, "ch5b_io_stage2", disk, "1" if key == "I2A" else "2",
                                      marker, seed=sector)
        case = f"io_stage2.{key.lower()}"
        row = parsed.metric(case, phase="read" if key == "I2A" else "fault") or {}
        trace = events(parsed, number)
        row.update(counts_for(trace, sector))
        reason = reason or physical(trace, row)
        if not reason and (row["logical_reads"] != 2 or row["target_reads"] != 1):
            reason = "not_coalesced"
        retry = {}
        if key == "I2B" and not reason:
            retry = parsed.metric(case, phase="retry") or {}
            retry_trace = events(parsed, 24)
            reason = physical(retry_trace, retry)
            if not reason and (row.get("virtio_error_cnt") != 1 or row.get("failed_readers") != 2
                               or counts_for(retry_trace, sector)["target_reads"] != 1
                               or retry.get("retry_ok") != 1):
                reason = "read_error_fanout"
        return {"guest": [row] + ([retry] if retry else [])}, reason

    def notify_check(self, row):
        if row["virtio_max_batch_per_notify"] < 4:
            return "notify_not_batched"
        if self.official:
            base = self.official["a"]
            rhs = statistics.median(r["virtio_notify_cnt"] for r in base)
            row["mode_a_notify_cnt"] = rhs
            fields = ("virtio_write_publishes", "virtio_flush_publishes", "wal_txns")
            if any(row[field] != statistics.median(r[field] for r in base) for field in fields):
                return "write_volume"
            if row["virtio_notify_cnt"] * 4 > rhs * 3:
                return "notify_not_batched"
        return ""

    def stage3(self, key):
        app, marker = "ch5b_io_stage3", f"IO_STAGE3.{key}"
        case = f"io_stage3.{key.lower()}"
        if key == "I3A":
            row, reason = sample_a(self.e, self.disk(key, "bulk"), self.seed, stage=True)
            return {"guest": [row]}, reason or self.notify_check(row)
        disk = self.disk(key, "mixed")
        hot = Image(disk).file("hot")[2][0]
        seed = self.seed if key == "I3B" else hot
        parsed, boot, reason = two_boots(self.e, disk, seed, key, app, "36" if key == "I3B" else "45",
                                        marker, case)
        if key == "I3C":
            row = parsed.metric(case) or {}
            trace = events(parsed, 33)
            row.update(counts_for(trace, hot))
            reason = reason or physical(trace, row)
            if not reason and (row["target_reads"] != 1 or row["logical_reads"] < 2
                               or row.get("virtio_max_batch_per_notify", 0) < 4
                               or not row.get("virtio_flush_publishes")):
                reason = "mixed_queue"
            return {"guest": [row, boot]}, reason
        row = parsed.metric(case, phase="fault") or {}
        trace = events(parsed, 32)
        followup = parsed.metric(case, phase="followup") or {}
        reason = reason or physical(trace, row) or physical(events(parsed, 35), followup)
        if reason:
            return {"guest": [row, followup, boot]}, reason
        first = next((e for e in trace if e["event"] == "upper_batch"), None)
        failed = [e for e in trace if e["event"] == "result" and e["ok"] == 0]
        writes = [e for e in trace if e["event"] == "publish" and e["kind"] == "write"]
        if not (first and first["count"] >= 8 and len(failed) == 1 and 2 <= len(writes) < first["count"]
                and failed[0]["sector"] == writes[1]["sector"]
                and all(e["seq"] < failed[0]["seq"] for e in writes)
                and row.get("logical_flushes") == 0 and followup.get("followup_ok") == 1):
            reason = "batch_cleanup"
        return {"guest": [row, followup, boot]}, reason

    def performance_run(self, name):
        if name not in self.samples:
            if name == "a":
                row, reason = sample_a(self.e, self.disk("perf-a", "bulk"), self.seed)
            else:
                disk = self.disk(f"perf-{name}", "mixed" if name == "c" else "hot")
                sector = Image(disk).file("hot")[2][0]
                row, reason = sample_c(self.e, disk, sector) if name == "c" else sample_b(
                    self.e, disk, sector, int(name))
            self.samples[name] = row, reason
        return self.samples[name]

    def perf(self, key):
        if key == "P0":
            samples = [self.performance_run(name) for name in ("a", "1", "2", "4", "c")]
            return {"samples": [row for row, _ in samples]}, (
                "performance_data_incomplete" if any(reason for _, reason in samples) else ""
            )
        name = {"P1": "a", "P2": "a", "P3": "4", "P4": "c"}[key]
        row, reason = self.performance_run(name)
        if not reason and key == "P1":
            reason = self.notify_check(row)
        if not reason and key == "P2" and row["virtio_max_in_flight"] < 4:
            reason = "descriptor_depth"
        if not reason and key == "P3":
            official = statistics.median(r["target_reads"] for r in self.official["b"] if r["k"] == 4) if self.official else 4
            row["baseline_target_reads"] = official
            if 2 * row["target_reads"] > official:
                reason = "not_coalesced"
        return {"guest": [row]}, reason

    def item(self, item):
        suite, key = item.split(".")
        return {"LAB4_REG": self.regression, "IO_STAGE1": self.stage1,
                "IO_STAGE2": self.stage2, "IO_STAGE3": self.stage3,
                "LAB4_PERF": self.perf}[suite](key)


def run(args):
    env = environment()
    official, infrastructure = {}, None
    try:
        official = baseline(args.baseline_json, args.oj, env)
    except (OSError, ValueError, KeyError) as error:
        infrastructure = f"baseline: {error}"
    build_error = False
    if not infrastructure and not args.no_build:
        try:
            build_kernel(chapter=8)
        except subprocess.CalledProcessError:
            build_error = True
    items = [Item(key, key, maximum) for key, maximum in ITEMS.items()
             if args.only is None or key in args.only]
    with tempfile.TemporaryDirectory(prefix="lab4-grade-") as temp:
        ctx = None
        if not infrastructure and not build_error:
            try:
                ctx = Evidence(args.output.parent / "serial")
            except (OSError, subprocess.SubprocessError) as error:
                infrastructure = f"fixture: {error}"
        judge = Grader(ctx, Path(temp), args.seed, official)
        for item in items:
            started = time.monotonic()
            if infrastructure:
                item.status, item.reason = "INFRA_ERROR", "grader_environment"
            elif build_error:
                item.reason = "guest_build_failed"
            else:
                try:
                    item.metrics, item.reason = judge.item(item.id)
                    if not item.reason:
                        item.status, item.score = "PASS", item.max_score
                except subprocess.TimeoutExpired:
                    item.reason = "host_timeout"
                except (OSError, KeyError, ValueError, AssertionError) as error:
                    item.status, item.reason = "INFRA_ERROR", "invalid_evidence"
                    item.metrics["error"] = str(error)
            item.duration_s = time.monotonic() - started
            print(f"[{item.status}] {item.id}" + (f" reason={item.reason}" if item.reason else ""), flush=True)

    failed = any(item.status == "INFRA_ERROR" for item in items)
    result = {
        "auto_score": None if failed else sum(item.score for item in items), "auto_max": 95,
        "report_score": None, "report_max": 5, "seed": args.seed,
        "git_commit": args.submission_commit or git_commit(), "grader_commit": args.grader_commit,
        "submission_sha256": sha256(ROOT / SUBMISSION), "baseline_id": official.get("baseline_id"),
        "env": env, "items": [item.to_json() for item in items],
        "infrastructure_error": infrastructure,
    }
    result["grade_json_sha256"] = hashlib.sha256(canonical(result)).hexdigest()
    args.output.parent.mkdir(parents=True, exist_ok=True)
    temp = args.output.with_suffix(".tmp")
    temp.write_text(json.dumps(result, ensure_ascii=False, indent=2, allow_nan=False) + "\n")
    temp.replace(args.output)
    print(f"Lab 4: {result['auto_score']}/95")
    return 2 if failed else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--oj", action="store_true")
    parser.add_argument("--baseline-json", type=Path)
    parser.add_argument("--only", nargs="+", choices=tuple(ITEMS))
    parser.add_argument("--output", type=Path, default=Path("reports/grade.json"))
    parser.add_argument("--seed", type=int, default=37)
    parser.add_argument("--no-build", action="store_true")
    parser.add_argument("--submission-commit")
    parser.add_argument("--grader-commit")
    args = parser.parse_args()
    if not 0 <= args.seed <= 0xffffffff or (args.oj and args.no_build):
        parser.error("require a u32 seed and a newly built kernel in OJ mode")
    raise SystemExit(run(args))


if __name__ == "__main__":
    main()
