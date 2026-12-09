"""Grade filesystem mechanisms with offline host tests and cold QEMU boots."""
import argparse
import hashlib
import json
import math
from pathlib import Path
import statistics
import subprocess
import tempfile
import time

from fs_lab3 import Evidence, Image, MANDATORY_FILES, MODULE_DIR, OPTIONAL_FILES
from fs_lab3 import environment, events, extensions, fixture, sha256, trace_valid
from gradelib import Item, git_commit
from lab3_mlfq import mlfq_reason
from lab3_samples import sample_bulk, sample_cache, sample_lookup, sample_wal
from qemu import ROOT, build_kernel

ITEMS = {
    "LAB3_REG.R1": 5, "LAB3_REG.R2": 5, "LAB3_REG.R3": 5,
    "FS_STAGE1.D1A": 7, "FS_STAGE1.D1B": 7, "FS_STAGE1.D1C": 6, "FS_STAGE1.D1D": 5,
    "FS_STAGE2.L2A": 10, "FS_STAGE2.L2B": 8, "FS_STAGE2.L2C": 7,
    "FS_STAGE3.J3A": 10, "FS_STAGE3.J3B": 6, "FS_STAGE3.J3C": 5, "FS_STAGE3.J3D": 4,
    **{f"LAB3_PERF.P{i}": 1 for i in range(5)},
    "EXT4.E1": 8, "EXT4.E2": 6, "EXT4.E3": 6,
}
HOST = {
    "D1A": ("stage1_directory", "d1a_paths", "directory_paths"),
    "D1B": ("stage1_directory", "d1b_rejected_paths", "chdir_file_accepted"),
    "D1C": ("stage1_directory", "d1c_persisted_layout", "directory_layout"),
    "L2A": ("lab3_cache", "l2a_lru_eviction", "lru_wrong_victim"),
    "L2C": ("lab3_cache", "l2c_transaction_cache", "cache_contaminated"),
    "J3A": ("journal_recovery", "j3a_commit_boundaries", "commit_error_class"),
    "J3B": ("journal_recovery", "j3b_recovery_and_validation", "invalid_log_accepted"),
    "J3C": ("journal_recovery", "j3c_recovery_fence", "recovery_fence_missing"),
}
DIR_APP = "ch5b_fs_stage1"
REG_APP = "ch5b_lab3_reg"
EXT_TARGET = {"E1": "links", "E2": "read_ahead", "E3": "group_commit"}


def canonical(value):
    return json.dumps(value, ensure_ascii=False, sort_keys=True, separators=(",", ":"),
                      allow_nan=False).encode()


def write_grade(path, data):
    data["grade_json_sha256"] = hashlib.sha256(canonical(data)).hexdigest()
    path.parent.mkdir(parents=True, exist_ok=True)
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(data, ensure_ascii=False, indent=2, allow_nan=False) + "\n")
    temporary.replace(path)


def baseline(path, required, env):
    if path is None:
        if required:
            raise ValueError("missing_baseline")
        return {}
    data = json.loads(path.read_text())
    signature = data.pop("baseline_id")
    if hashlib.sha256(canonical(data)).hexdigest() != signature or data["env"] != env:
        raise ValueError("baseline_signature_mismatch")
    binary = path.with_suffix(".bin")
    if binary.is_file() and sha256(binary) != data["binary_sha256"]:
        raise ValueError("baseline_binary_mismatch")
    cache, wal = data["cache"], data["wal"]
    if (not cache or not wal or any(r["dev_read_blocks"] < 112 or r["hot_data_reads"] <= 0
                                    or r["data_ok"] != 1 for r in cache)
            or any(r["dev_flushes"] != 1 or r["journal_header_writes"] != 0
                   or r["reboot_data_ok"] != 1 for r in wal)):
        raise ValueError("baseline_workload_mismatch")
    return dict(data, baseline_id=signature)


def source_fingerprint():
    members = [*(ROOT / name for name in (*MANDATORY_FILES, *OPTIONAL_FILES)),
               *(ROOT / MODULE_DIR).rglob("*")]
    return {p.relative_to(ROOT).as_posix(): sha256(p) for p in sorted(members) if p.is_file()}


class Grader:
    def __init__(self, ctx, scratch, seed, official):
        self.ctx = ctx
        self.scratch = scratch
        self.seed = seed
        self.official = official
        self.perf_data = {}

    def disk(self, label, kind="empty"):
        return fixture(self.ctx.fixture_path, kind, self.scratch / f"{label}.img")

    def guest(self, stage, app, disk, key=None, marker=None, retries=0):
        return self.ctx.guest(stage, app, disk, key, marker, retries=retries)

    def host(self, name):
        target, test, diagnosis = HOST[name]
        parsed, reason = self.ctx.host(name, target, test)
        if reason:
            reason = diagnosis if "test result: FAILED" in parsed.raw else "host_build_failed"
        return {"host": parsed.metrics}, reason

    def paired(self, name, app, keys, disk, marker):
        metrics = []
        for phase, key in zip(("write", "read"), keys):
            parsed, reason = self.guest(f"{name}-{phase}", f"{app} {self.seed}", disk, key, marker)
            metrics += parsed.metrics
            if reason:
                return {"guest": metrics}, reason
        return {"guest": metrics}, ""

    def regression(self, name, item_id):
        if name == "R3":
            _, reason = self.guest("R3-flat", "ch5b_flat_fs_probe", self.disk("reg-flat"),
                                   marker="FLAT_FS PASS")
            if reason:
                return {}, reason
            metrics, reason = self.paired("R3", REG_APP, "12", self.disk("reg"), item_id)
            return metrics, reason or self.check_reboot(metrics["guest"], 777)
        if name == "R2":
            _, reason = self.guest("R2-ipc", "ch5b_ipc_probe", self.disk("ipc"),
                                   marker="IPC_TEST PASS")
            if reason:
                return {}, reason
            parsed, reason = self.guest("R2-pipe", REG_APP, self.disk("r2"), "3", item_id)
            row = parsed.metric("lab3_reg.r2") or {}
            trace = [e for e in events(parsed, "lab2_reg.r2")
                     if e.get("pid") == row.get("child_pid") and e.get("tid") == 0]
            position = 0
            expected = ["block", "wake", "dispatch", "exit"]
            for event in trace:
                if position < len(expected) and event["event"] == expected[position]:
                    position += 1
            return {"guest": parsed.metrics}, reason or ("" if position == 4 else "pipe_wait_trace")

        for probe, marker in (("cow", "COW_TEST PASS"), ("mlfq", "MLFQ_TEST PASS")):
            _, reason = self.guest(f"R1-{probe}", f"ch5b_{probe}_probe",
                                   self.disk(f"reg-{probe}"), marker=marker)
            if reason:
                return {}, reason
        disk = self.disk("reg-special")
        cow, reason = self.guest("R1-cow-special", "ch5b_lab2_reg", disk, "1", "LAB2_REG.R1")
        if reason:
            return {"guest": cow.metrics}, reason
        schedule, reason = self.guest("R1-mlfq-special", "ch5b_lab2_reg", disk, "2", retries=3)
        return {"guest": cow.metrics + schedule.metrics}, reason or mlfq_reason(schedule)

    def check_reboot(self, rows, size, read_key="bytes_verified"):
        written = next((r for r in rows if r.get("phase") == "write"), {})
        read = next((r for r in rows if r.get("phase") == "read"), {})
        return "" if (written.get("seed") == read.get("seed") == self.seed
                      and written.get("bytes_written") == read.get(read_key) == size) else "reboot_evidence"

    def directory(self, name, item_id):
        disk = self.disk(name)
        if name == "D1C":
            metrics, reason = self.paired(name, DIR_APP, "35", disk, item_id)
            if not reason:
                reason = self.check_reboot(metrics["guest"], 14351, "bytes_verified_per_open")
            if reason:
                return metrics, reason
            image = Image(disk)
            metrics["image_root_entries"] = sorted(image.entries())
        else:
            parsed, reason = self.guest(name, DIR_APP, disk, {"D1A": "1", "D1B": "2", "D1D": "4"}[name], item_id)
            metrics = {"guest": parsed.metrics}
            if reason:
                return metrics, reason
            if name == "D1D":
                trace = events(parsed, "fs_stage1.d1d")
                reads = [e for e in trace if e["mode"] == "read" and e["event"] == "acquire"]
                writes = [e for e in trace if e["mode"] == "write" and e["event"] == "acquire"]
                overlap = sum(e["readers"] > 0 and e["writer"] != 0 for e in trace)
                metrics["locks"] = {"reads": len(reads), "writes": len(writes),
                                    "max_readers": max((e["readers"] for e in trace), default=0),
                                    "write_overlap": overlap}
                if not trace_valid(trace) or not reads or not writes:
                    return metrics, "missing_lock_trace"
                return metrics, "write_overlap" if overlap else ""
        host, reason = self.host(name)
        return metrics | host, reason

    def performance_data(self, name):
        if name in self.perf_data:
            return self.perf_data[name]
        if name == "A":
            row, reason = sample_cache(self.ctx, self.disk("perf-A", "hot"))
            if self.official:
                fifo = self.official["cache"]
                baseline_reads = statistics.median(r["dev_read_blocks"] for r in fifo)
                row["fifo_dev_read_blocks"] = baseline_reads
                row["fifo_hot_reads"] = statistics.median(r["hot_data_reads"] for r in fifo)
                if not reason:
                    row["read_reduction"] = 1 - row["dev_read_blocks"] / baseline_reads
                    row["elapsed_ratio"] = row["elapsed_us"] / max(1, statistics.median(
                        r["elapsed_us"] for r in fifo))
            result = [row], reason
        elif name == "B":
            row, reason = sample_wal(self.ctx, self.disk("perf-B", "wal"))
            if self.official:
                off = self.official["wal"]
                row["off_write_blocks"] = statistics.median(r["dev_write_blocks"] for r in off)
                row["off_flushes"] = statistics.median(r["dev_flushes"] for r in off)
                if not reason:
                    row["write_amplification"] = row["dev_write_blocks"] / row["off_write_blocks"]
                    row["elapsed_ratio"] = row["elapsed_us"] / max(1, statistics.median(
                        r["elapsed_us"] for r in off))
            result = [row], reason
        elif name == "lookup":
            result = sample_lookup(self.ctx, self.disk("perf-lookup"), self.seed)
        elif name == "bulk":
            result = sample_bulk(self.ctx, self.disk("perf-bulk", "bulk"), self.seed)
        else:
            test = "perf_a_cache" if name == "hostA" else "perf_b_wal"
            parsed, reason = self.ctx.host(name, "lab3_perf", test)
            result = parsed.metric_all("perf.a" if name == "hostA" else "perf.b"), reason
        self.perf_data[name] = result
        return result

    def cache(self):
        rows, reason = self.performance_data("A")
        row = rows[0]
        if not reason and row["hot_data_reads"]:
            reason = "hot_blocks_reread"
        if not reason and (row["dev_read_blocks"] > 80 or
                           5 * row["dev_read_blocks"] > 4 * row.get("fifo_dev_read_blocks", 112)):
            reason = "read_budget"
        return {"guest": rows}, reason

    def wal(self):
        rows, reason = self.performance_data("B")
        return {"guest": rows}, reason or ("" if rows[0]["wal_order_ok"] else "wal_disk_order")

    def perf(self, name):
        if name in ("P1", "P2"):
            metrics, reason = self.cache() if name == "P1" else self.wal()
            rows, error = self.performance_data("hostA" if name == "P1" else "hostB")
            return metrics | {"host": rows}, reason or error or ("" if len(rows) == 1 else "missing_host_metric")
        if name in ("P3", "P4"):
            rows, reason = self.performance_data("lookup" if name == "P3" else "bulk")
            return {"samples": rows}, reason

        samples = []
        errors = []
        for kind in ("A", "B", "hostA", "hostB", "lookup", "bulk"):
            rows, reason = self.performance_data(kind)
            samples += rows
            if reason:
                errors.append(kind)
        keys = {(r.get("case"), r.get("engine"), r.get("depth"), r.get("path")) for r in samples}
        valid = len(keys) == len(samples) == 9 and not errors
        valid = valid and all(
            r.get("data_ok") == 1 and type(r.get("elapsed_us")) in (int, float)
            and math.isfinite(r["elapsed_us"]) and r["elapsed_us"] >= 0
            for r in samples
        )
        return {"samples": samples, "observed": len(keys), "required": 9, "errors": errors},             "" if valid else "performance_data_incomplete"

    def optional(self, name, item_id):
        from lab3_optional import sample_group, sample_ra

        parsed, host_reason = self.ctx.host(name, EXT_TARGET[name])
        metrics = {"host": parsed.metrics}
        if name == "E1":
            disk = self.disk(name)
            legacy = self.disk("E1-legacy")
            _, reason = self.guest("E1-fd", "ch5b_lab3_perf", disk, "8", item_id)
            for app, marker in (("fs_write", "FS_WRITE PASS"),
                                ("fs_extensions", "FS_EXTENSIONS PASS"),
                                ("fs_extensions_read", "FS_EXTENSIONS_READ PASS")):
                if reason:
                    break
                _, reason = self.guest(f"E1-{app}", f"ch5b_{app}", legacy, marker=marker)
            return metrics, reason or host_reason
        if name == "E2":
            row, reason = sample_ra(self.ctx, self.disk(name, "ra"))
            return metrics | {"guest": [row]}, reason or host_reason
        concurrent = []
        serial = []
        for rep in range(4):
            for is_serial, destination in ((False, concurrent), (True, serial)):
                label = f"E3-{rep}-{'serial' if is_serial else 'concurrent'}"
                row, reason = sample_group(self.ctx, self.disk(label, "group"), serial=is_serial)
                destination.append(row)
                if reason:
                    return metrics | {"concurrent": concurrent, "serial": serial}, reason
        commits = sum(r["journal_header_writes"] for r in concurrent)
        reason = ""
        if not any(row["paired"] for row in concurrent) or "no_group_commit" in parsed.raw:
            reason = "no_group_commit"
        elif commits > 6:
            reason = "header_ratio"
        return metrics | {"concurrent": concurrent, "serial": serial,
                          "commits": commits, "writes": 8}, reason or host_reason

    def item(self, item_id):
        suite, name = item_id.split(".")
        if suite == "LAB3_REG":
            return self.regression(name, item_id)
        if suite == "FS_STAGE1":
            return self.directory(name, item_id)
        if suite == "LAB3_PERF":
            return self.perf(name)
        if suite == "EXT4":
            return self.optional(name, item_id)
        if name == "L2B":
            return self.cache()
        if name == "J3D":
            return self.wal()
        return self.host(name)


def grade(args):
    env = environment()
    official = {}
    infra = ""
    try:
        official = baseline(args.baseline_json, args.oj, env)
    except (OSError, ValueError, KeyError) as error:
        infra = f"baseline_error: {error}"
    selected = set(args.only or ITEMS)
    ext = extensions()
    partial = extensions(partial=True)
    requested = set(args.extensions or EXT_TARGET)
    items = [Item(key, key, score) for key, score in ITEMS.items() if key in selected]
    build_failed = ""
    chosen_ext = {name for name in requested if ext[name] and f"EXT4.{name}" in selected}
    needs_guest = any(item.split(".")[1] not in HOST or item.startswith("FS_STAGE1.")
                      for item in selected if not item.startswith("EXT4.")) or bool(chosen_ext)
    if needs_guest and not infra and not args.no_build:
        try:
            build_kernel(chapter=8, extra_env={"FS_LINKS": "0", "LOG": ""})
        except subprocess.CalledProcessError:
            build_failed = "guest_build_failed"

    with tempfile.TemporaryDirectory(prefix="lab3-grade-") as temp:
        ctx = None
        if not infra and not build_failed:
            try:
                ctx = Evidence(args.output.parent / "serial")
            except (OSError, subprocess.SubprocessError) as error:
                infra = f"fixture_error: {error}"
        grader = Grader(ctx, Path(temp), args.seed, official)
        for item in items:
            start = time.monotonic()
            suite, name = item.id.split(".")
            if suite == "EXT4" and name not in requested:
                item.status, item.reason = "SKIP", "not_selected"
            elif suite == "EXT4" and not partial[name]:
                item.status, item.reason = "SKIP", "not_implemented"
            elif suite == "EXT4" and not ext[name]:
                item.reason = "partial_extension"
            elif infra:
                item.status, item.reason = "INFRA_ERROR", "grader_environment"
            elif build_failed:
                item.reason = build_failed
            else:
                try:
                    if name == "E1" and not args.no_build:
                        build_kernel(chapter=8, extra_env={"FS_LINKS": "1", "LOG": ""})
                    item.metrics, item.reason = grader.item(item.id)
                    if not item.reason:
                        item.status, item.score = "PASS", item.max_score
                except subprocess.CalledProcessError:
                    item.reason = "extension_build_failed" if suite == "EXT4" else "host_build_failed"
                except subprocess.TimeoutExpired:
                    item.reason = "host_timeout"
                except (OSError, ValueError, KeyError, AssertionError) as error:
                    item.status, item.reason = "INFRA_ERROR", "invalid_evidence"
                    item.metrics["error"] = str(error)
            item.duration_s = time.monotonic() - start
            print(f"[{item.status}] {item.id}" + (f" reason={item.reason}" if item.reason else ""), flush=True)
    required = [item for item in items if not item.id.startswith("EXT4.")]
    bonus = [item for item in items if item.id.startswith("EXT4.")]
    bad_required = any(item.status == "INFRA_ERROR" for item in required)
    bad_bonus = any(item.status == "INFRA_ERROR" for item in bonus)
    data = {
        "auto_score": None if bad_required else sum(item.score for item in required), "auto_max": 95,
        "bonus_score": None if bad_bonus else sum(item.score for item in bonus), "bonus_max": 20,
        "report_score": None, "report_max": 5, "seed": args.seed,
        "git_commit": args.submission_commit or git_commit(),
        "grader_commit": args.grader_commit, "submission_sha256": source_fingerprint(),
        "baseline_id": official.get("baseline_id"), "env": env,
        "items": [item.to_json() for item in items], "infrastructure_error": infra or None,
    }
    write_grade(args.output, data)
    print(f"Lab 3: {data['auto_score']}/95 + {data['bonus_score']}/20")
    return 2 if bad_required or bad_bonus else 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--oj", action="store_true")
    parser.add_argument("--baseline-json", type=Path)
    parser.add_argument("--extensions", nargs="*", choices=tuple(EXT_TARGET))
    parser.add_argument("--only", nargs="+", choices=tuple(ITEMS))
    parser.add_argument("--output", type=Path, default=Path("reports/grade.json"))
    parser.add_argument("--seed", type=int, default=37)
    parser.add_argument("--submission-commit")
    parser.add_argument("--grader-commit")
    parser.add_argument("--no-build", action="store_true", help="Run an existing trusted grading kernel")
    args = parser.parse_args()
    if not 0 <= args.seed <= 0xffffffff:
        parser.error("--seed must be a u32")
    if args.oj and args.no_build:
        parser.error("--oj builds the submitted kernel")
    raise SystemExit(grade(args))


if __name__ == "__main__":
    main()
