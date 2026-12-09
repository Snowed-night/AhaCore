"""Run the Lab 2 IPC ablation matrix or redraw its saved measurements."""

import argparse
import csv
import hashlib
import json
import os
import shutil
import statistics
import subprocess
import tempfile
import time
from collections import Counter, defaultdict
from pathlib import Path

from grade_lab2 import PERF_FIELDS, fingerprint, is_number
from gradelib import git_commit, git_dirty, parse_output
from qemu import ROOT, build_kernel, qemu_command, run_app

APP = "ch5b_lab2_perf"
KERNEL = ROOT / "os/target/riscv64gc-unknown-none-elf/release/os.bin"
OUT_DIR = ROOT / "reports/bench"
RAW = "bench_raw.csv"
MANIFEST = "bench_manifest.json"
MATRIX = tuple((mode, copy) for copy in ("byte", "slice") for mode in ("poll", "block"))
CASES = dict(zip(("perf.a", "perf.b", "perf.c", "perf.d"), ("1", "2", "3", "4")))
GROUP = ("config", "pipe_mode", "pipe_copy", "case", "path", "bytes", "chunk")
CSR = ("rdinstret", "rdcycle")
METRICS = tuple(dict.fromkeys(
    name for fields in PERF_FIELDS.values() for name in fields.split()
    if name not in ("bytes", "chunk", "data_ok")
)) + ("pipe_calls", "payload_copy_bytes")
RAW_FIELDS = (
    "rep", *GROUP, "status", "reason", "serial_log", "host_elapsed_ns", "kernel_sha256",
    *METRICS, "data_ok", "checksum", "time_status", "csr_supported", "csr_status", "csr_source",
    "csr_semantics",
)
STAT_FIELDS = (
    *GROUP, "metric", "reference", "n", "median", "q1", "q3", "iqr", "cv", "unstable",
    "failed", "unsupported", "not_applicable", "reasons",
)


def cells(case, mode):
    """Each cell is (path, payload bytes, chunk bytes)."""
    if case == "perf.a":
        return [(mode, None, None)]
    if case == "perf.b":
        return [(path, None, None) for path in ("pipe_pingpong", "waittid")]
    if case == "perf.c":
        return [("pipe", 65_536, chunk) for chunk in (512, 4096)]
    return [(path, size, 4096) for size in (65_536, 262_144) for path in ("pipe", "shm")]


def applicable(case, mode, copy):
    return (case != "perf.b" or mode == "block") and (
        case != "perf.d" or (mode, copy) == ("block", "slice")
    )


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def write_json(path, payload):
    path.write_text(json.dumps(payload, ensure_ascii=False, indent=2, allow_nan=False) + "\n",
                    encoding="utf-8")


def write_csv(path, rows, fields):
    with path.open("w", encoding="utf-8", newline="") as handle:
        writer = csv.DictWriter(handle, fields, extrasaction="ignore")
        writer.writeheader()
        writer.writerows(rows)


def metric_reason(row, case):
    fields = set(PERF_FIELDS[case].split()) - {"mib_s", *CSR}
    if any(not is_number(row.get(field)) for field in fields):
        return "metric_invalid"
    if row.get("data_ok") != 1:
        return "payload_mismatch"
    if row.get("elapsed_us") and not is_number(row.get("mib_s")):
        return "metric_invalid"
    if row.get("csr_supported") == 1 and any(not is_number(row.get(field)) for field in CSR):
        return "metric_invalid"
    return ""


def normalize_metrics(row, case):
    row = {key: value for key, value in row.items() if key in RAW_FIELDS}
    if case in ("perf.c", "perf.d"):
        elapsed = row.get("elapsed_us")
        size = row.get("bytes")
        if is_number(elapsed) and is_number(size):
            row["time_status"] = "ok" if elapsed else "coarse_clock"
            row["mib_s"] = size * 1_000_000 / (elapsed * 1_048_576) if elapsed else None
        if row.get("csr_source") in (None, "none"):
            row["csr_source"] = "u" if row.get("csr_supported") == 1 else "none"
        if row["csr_source"] == "none":
            for field in CSR:
                row[field] = None
        row["csr_status"] = "unsupported" if row["csr_source"] == "none" else "ok"
        row["csr_semantics"] = "unavailable" if row["csr_source"] == "none" else "tcg_host_ticks"
    if case == "perf.d":
        counts = [row.get(field) for field in ("read_calls", "write_calls", "read_bytes", "write_bytes")]
        if all(is_number(value) for value in counts) and is_number(row.get("bytes")):
            reads, writes, rx, tx = counts
            row["pipe_calls"] = reads + writes
            row["payload_copy_bytes"] = rx + tx - 4 * (row["bytes"] // 4096)
    return row


def result_rows(output, meta, case, wanted):
    parsed = parse_output(output)
    term = f"LAB2_PERF.Q{CASES[case]}"
    markers = sum(
        line.split()[:2] == ["[PASS]", term] for line in output.splitlines()
    )
    rows_by_cell = defaultdict(list)
    for row in parsed.metrics:
        if row.get("case") == case:
            rows_by_cell[(row.get("path"), row.get("bytes"), row.get("chunk"))].append(row)
    if meta.get("reason"):
        error = meta["reason"]
    elif meta["panicked"]:
        error = "guest_panic"
    elif meta["stage"] == "boot":
        error = "boot_timeout"
    elif term in parsed.fails:
        error = parsed.reason(term)
    elif meta["timed_out"]:
        error = "timeout"
    elif not meta["exit_ok"]:
        error = "guest_exit"
    elif markers != 1:
        error = "missing_or_duplicate_result"
    elif set(rows_by_cell).difference(wanted):
        error = "unexpected_metric"
    else:
        error = ""
    for cell in wanted:
        matches = rows_by_cell[cell]
        if len(matches) == 1:
            reason = error or metric_reason(matches[0], case)
            yield cell, normalize_metrics(matches[0], case), reason
        else:
            yield cell, {}, error or ("metric_duplicate" if matches else "metric_missing")


def collect(out, reps, timeout):
    logs = out / "serial"
    logs.mkdir(exist_ok=True)
    manifest = {
        "format": 1,
        "source_commit": git_commit(),
        "source_dirty": git_dirty(),
        "source_sha256": {
            name: sha(ROOT / "UTtests/user" / name)
            for name in ("ch5b_lab2_perf.rs", "eval_abi.rs")
        },
        "platform": fingerprint(),
        "qemu_command": qemu_command("<kernel>"),
        "rustsbi_sha256": sha(ROOT / "bootloader/rustsbi-qemu.bin"),
        "log_level": "off",
        "icount": False,
        "payload_seed_cd": "0x2a71c9d3",
        "reps": reps,
        "warmup_runs_per_cell": 1,
        "timeout_seconds": timeout,
        "builds": {},
        "runs": [],
    }
    rows = []
    with tempfile.TemporaryDirectory(prefix="lab2-bench-") as directory:
        kernels = {}
        previous_hashes = set()
        for mode, copy in MATRIX:
            config = f"{mode}/{copy}"
            frozen = Path(directory) / f"{mode}-{copy}.bin"
            env = {"PIPE_MODE": mode, "PIPE_COPY": copy, "LOG": ""}
            print(f"Build {config}", flush=True)
            build = {"env": env}
            try:
                build_kernel(chapter=8, extra_env=env)
                shutil.copyfile(KERNEL, frozen)
                digest = sha(frozen)
                build["sha256"] = digest
                if digest in previous_hashes:
                    build["reason"] = "duplicate_kernel"
                else:
                    kernels[config] = frozen
                    previous_hashes.add(digest)
            except (subprocess.CalledProcessError, OSError) as exc:
                build["reason"] = "build_failed"
                build["error"] = str(exc)
            manifest["builds"][config] = build

        for rep in range(reps + 1):
            offset = rep % len(MATRIX)
            for mode, copy in MATRIX[offset:] + MATRIX[:offset]:
                config = f"{mode}/{copy}"
                build = manifest["builds"][config]
                for case, key in CASES.items():
                    wanted = cells(case, mode)
                    common = dict(rep=rep, config=config, pipe_mode=mode, pipe_copy=copy, case=case)
                    if not applicable(case, mode, copy):
                        records = ((cell, {}, "comparison_not_applicable") for cell in wanted)
                        common["status"] = "not_applicable"
                    elif config not in kernels:
                        records = ((cell, {}, build["reason"]) for cell in wanted)
                        common["status"] = "failed"
                    else:
                        name = f"{'warmup' if rep == 0 else f'rep{rep:02}'}-{mode}-{copy}-{case[-1]}.log"
                        path = logs / name
                        print(f"{path.stem}: {APP}[{key}]", flush=True)
                        started = time.perf_counter_ns()
                        try:
                            output, meta = run_app(APP, kernel=kernels[config], case_key=key,
                                                   timeout=timeout)
                        except (subprocess.SubprocessError, OSError) as exc:
                            output, meta = str(exc) + "\n", {"reason": "qemu_launch_failed"}
                        elapsed = time.perf_counter_ns() - started
                        path.write_text(output, encoding="utf-8")
                        common.update(
                            serial_log=str(path.relative_to(out)), host_elapsed_ns=elapsed,
                            kernel_sha256=build["sha256"],
                        )
                        records = result_rows(output, meta, case, wanted)
                        manifest["runs"].append({**common, "case_key": key, **meta})
                    if rep == 0:
                        continue
                    for (path, size, chunk), metrics, reason in records:
                        rows.append({
                            **common, **metrics, "path": path, "bytes": size, "chunk": chunk,
                            "status": common.get("status", "failed" if reason else "ok"),
                            "reason": reason,
                        })
            if rep > 0:
                write_csv(out / RAW, rows, RAW_FIELDS)
            write_json(out / MANIFEST, manifest)
    return rows, manifest


def csv_number(text):
    if text in (None, "", "na"):
        return None
    try:
        value = int(text)
    except ValueError:
        value = float(text)
    if not is_number(value):
        raise ValueError(f"non-finite or negative metric: {text}")
    return value


def load_raw(path):
    with path.open(encoding="utf-8", newline="") as handle:
        reader = csv.DictReader(handle)
        required = {"rep", *GROUP, "status", "reason"}
        if not required.issubset(reader.fieldnames or ()):
            raise ValueError("bench_raw.csv has unexpected columns")
        rows = []
        seen = set()
        for row in reader:
            for name in ("rep", "bytes", "chunk", *METRICS):
                row[name] = csv_number(row.get(name))
            key = (row["rep"], *(row[field] for field in GROUP))
            if key in seen:
                raise ValueError(f"duplicate sample: {key}")
            if row["status"] not in ("ok", "failed", "unsupported", "not_applicable"):
                raise ValueError(f"unrecognized status: {row['status']}")
            seen.add(key)
            rows.append(row)
    if not rows:
        raise ValueError("bench_raw.csv contains no samples")
    return rows


def stats(values):
    count = len(values)
    median = statistics.median(values) if count else None
    q1, _, q3 = statistics.quantiles(values, n=4, method="inclusive") if count > 1 else (None,) * 3
    mean = statistics.fmean(values) if count else None
    cv = statistics.stdev(values) / mean if count > 1 and mean else None
    return dict(n=count, median=median, q1=q1, q3=q3, iqr=q3 - q1 if q1 is not None else None,
                cv=cv, unstable=cv is not None and cv > 0.20)


def reference_key(key):
    config, mode, copy, case, path, size, chunk = key
    if case == "perf.a" and mode == "block":
        return f"poll/{copy}", "poll", copy, case, "poll", size, chunk
    if case == "perf.c" and copy == "slice":
        return f"{mode}/byte", mode, "byte", case, path, size, chunk
    if case == "perf.d" and path == "shm" and (mode, copy) == ("block", "slice"):
        return config, mode, copy, case, "pipe", size, chunk
    return None


def paired_ratios(rows, baseline, case):
    specs = (
        (("idle_dispatch_ratio", "idle_dispatch", False), ("idle_yield_ratio", "idle_yield", False),
         ("worker_time_speedup", "worker_elapsed_us", True))
        if case == "perf.a" else
        (("time_speedup", "elapsed_us", True), ("throughput_ratio", "mib_s", False),
         ("instret_ratio", "rdinstret", False), ("cycle_ratio", "rdcycle", False))
    )
    paired = {row["rep"]: row for row in baseline if row["status"] == "ok"}
    for name, field, inverse in specs:
        values = []
        for row in rows:
            other = paired.get(row["rep"])
            if row["status"] != "ok" or other is None:
                continue
            a, b = row.get(field), other.get(field)
            if field in CSR and (
                row.get("csr_status") != "ok" or other.get("csr_status") != "ok"
                or row.get("csr_source") != other.get("csr_source")
                or row.get("csr_semantics") != other.get("csr_semantics")
            ):
                continue
            top, bottom = (b, a) if inverse else (a, b)
            if is_number(top) and is_number(bottom) and bottom != 0:
                values.append(top / bottom)
        yield name, stats(values)


def summarize(rows):
    groups = defaultdict(list)
    for row in rows:
        groups[tuple(row[field] for field in GROUP)].append(row)
    result = []
    for key, samples in sorted(groups.items()):
        grouped = dict(zip(GROUP, key))
        measured = [row for row in samples if row["status"] == "ok"]
        statuses = Counter(row["status"] for row in samples)
        counts = {status: statuses[status] for status in ("failed", "unsupported", "not_applicable")}
        reasons = dict(Counter(row["reason"] for row in samples if row["reason"]))
        fields = set(PERF_FIELDS[grouped["case"]].split())
        if grouped["case"] == "perf.d":
            fields.update(("pipe_calls", "payload_copy_bytes"))
        for field in METRICS:
            if field not in fields:
                continue
            unsupported = sum(row.get("csr_status") == "unsupported" for row in measured) if field in CSR else 0
            result.append({
                **grouped, **counts, "metric": field, "reasons": reasons,
                "unsupported": counts["unsupported"] + unsupported,
                **stats([row[field] for row in measured if is_number(row.get(field))]),
            })
        ref = reference_key(key)
        if ref in groups:
            for name, values in paired_ratios(samples, groups[ref], grouped["case"]):
                result.append({
                    **grouped, "metric": name, "reference": f"{ref[0]} {ref[4]}", **values,
                })
    return result


def plot(summary, out, raw_name):
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    plt.rcParams.update({
        "axes.spines.top": False, "axes.spines.right": False, "figure.facecolor": "#ffffff",
        "axes.titleweight": "bold", "axes.labelcolor": "#263342", "text.color": "#17212d",
    })
    colors = {"poll/byte": "#b5651d", "block/byte": "#2365a5",
              "poll/slice": "#d78446", "block/slice": "#27896b"}
    estimates = {
        (row["case"], row["config"], row["path"], row["bytes"], row["chunk"], row["metric"]): row
        for row in summary
    }

    def value(case, config, path, size, chunk, field):
        return estimates.get((case, config, path, size, chunk, field), {"n": 0, "median": None})

    def finish(fig, name, note):
        fig.text(0.02, -0.02, f"{note}  Source: {raw_name}", fontsize=8)
        fig.savefig(out / name, dpi=170, bbox_inches="tight")
        plt.close(fig)

    def marks(ax, items):
        values = [row["median"] for row, _ in items if row["median"] is not None]
        gap = max(values, default=0) * 0.05 or 0.05
        for x, (row, color) in enumerate(items):
            median = row["median"]
            if median is None:
                ax.text(x, gap, "n=0", ha="center", fontsize=8, color="#667382")
                continue
            ax.bar(x, median, width=0.68, color=color, zorder=2)
            if row["q1"] is not None:
                ax.vlines(x, row["q1"], row["q3"], colors="#17212d", linewidth=1.5, zorder=3)
            ax.text(x, (row["q3"] if row["q3"] is not None else median) + gap,
                    f"{median:,.3g}\nn={row['n']}", ha="center", fontsize=8)
        ax.grid(axis="y", color="#e4e9ef", zorder=0)
        cap = max((r.get("q3") or r.get("median") or 0 for r, _ in items), default=0)
        ax.set_ylim(0, (cap + gap * 5) if cap else gap * 5)

    configs = [f"{mode}/{copy}" for mode, copy in MATRIX]
    fig, axes = plt.subplots(1, 3, figsize=(13, 4.4), constrained_layout=True)
    fig.suptitle("A · Empty-pipe waiting, 150 ms", fontsize=15, fontweight="bold")
    for ax, field, title, label in zip(
        axes, ("idle_dispatch", "idle_yield", "worker_elapsed_us"),
        ("Reader dispatches", "Reader yields", "Compute thread completion"),
        ("Count", "Count", "Time (µs)"),
    ):
        marks(ax, [(value("perf.a", config, config.split("/")[0], None, None, field),
                    colors[config]) for config in configs])
        ax.set(title=title, ylabel=label, xticks=range(4), xticklabels=configs)
        ax.tick_params(axis="x", labelrotation=22)
    finish(fig, "fig1_poll_block.png", "Compare poll/block within each copy strategy. Medians and IQR.")

    fig, axes = plt.subplots(2, 2, figsize=(10.5, 7.5), constrained_layout=True)
    fig.suptitle("C · Pipe copy strategy, 64 KiB", fontsize=15, fontweight="bold")
    for lane, chunk in enumerate((512, 4096)):
        for ax, field, label in zip(axes[lane], ("mib_s", "elapsed_us"), ("MiB/s", "Time (µs)")):
            marks(ax, [(value("perf.c", cfg, "pipe", 65_536, chunk, field), colors[cfg]) for cfg in configs])
            ax.set(title=f"{chunk:,} B calls", ylabel=label, xticks=range(4), xticklabels=configs)
        terms = []
        for mode in ("poll", "block"):
            cell = ("perf.c", f"{mode}/slice", "pipe", 65_536, chunk)
            speed = value(*cell, "time_speedup")["median"]
            insns = value(*cell, "instret_ratio")["median"]
            if speed is not None:
                detail = f"{mode}: {speed:.2f}× speedup"
                if insns is not None:
                    detail += f", rdinstret {insns:.2f}×"
                terms.append(detail)
        if terms:
            axes[lane, 1].set_title(f"{chunk:,} B calls\n" + "  |  ".join(terms), fontsize=10)
    finish(fig, "fig2_pipe_copy.png", "Compare byte/slice within each wait strategy. Ratios pair repetitions.")

    fig, (ax, table_ax) = plt.subplots(2, 1, figsize=(8.2, 6.7), constrained_layout=True,
                                       height_ratios=(3, 1))
    fig.suptitle("D · Pipe and shared-memory data paths", fontsize=15, fontweight="bold")
    table = []
    for path, color in (("pipe", "#2365a5"), ("shm", "#27896b")):
        rates = []
        for x, size in enumerate((65_536, 262_144)):
            cell = ("perf.d", "block/slice", path, size, 4096)
            rate = value(*cell, "mib_s")
            rates.append(rate["median"] if rate["n"] else float("nan"))
            if rate["n"]:
                ax.annotate(f"n={rate['n']}", (x, rate["median"]), xytext=(5, 7),
                            textcoords="offset points", fontsize=8, color=color)
            calls = value(*cell, "pipe_calls")["median"]
            copied = value(*cell, "payload_copy_bytes")["median"]
            table.append((path, f"{size // 1024} KiB", "—" if calls is None else f"{calls:,.0f}",
                          "—" if copied is None else f"{copied:,.0f}"))
        ax.plot((0, 1), rates, marker="o", color=color, linewidth=2, label=path)
    ax.set(xticks=(0, 1), xticklabels=("64 KiB", "256 KiB"), ylabel="MiB/s")
    ax.set_ylim(bottom=0)
    ax.grid(axis="y", color="#e4e9ef")
    ax.legend(frameon=False)
    table_ax.axis("off")
    table_ax.table(cellText=table, colLabels=("Path", "Payload", "Pipe calls", "Payload copy (B)"),
                   cellLoc="center", loc="center")
    finish(fig, "fig3_pipe_shm.png", "Kernel block/slice, 4 KiB per chunk. Table shows medians.")


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    source = cli.add_mutually_exclusive_group()
    source.add_argument("--all", action="store_true", help="run all four kernel configurations")
    source.add_argument("--from-raw", type=Path, nargs="?", const=Path(), help="read a saved raw CSV")
    cli.add_argument("--plot", action="store_true")
    cli.add_argument("--out-dir", type=Path)
    cli.add_argument("--reps", type=int, default=5)
    cli.add_argument("--timeout", type=float, default=float(os.environ.get("AHA_QEMU_TIMEOUT", "300")))
    args = cli.parse_args()
    if args.from_raw is None and (args.reps < 1 or args.timeout <= 0):
        cli.error("--reps and --timeout must be positive")
    if args.from_raw is not None and args.from_raw != Path():
        raw = args.from_raw.resolve()
        out = (args.out_dir or raw.parent).resolve()
    else:
        out = (args.out_dir or OUT_DIR).resolve()
        raw = out / RAW
    out.mkdir(parents=True, exist_ok=True)
    try:
        if args.from_raw is None:
            rows, manifest = collect(out, args.reps, args.timeout)
        else:
            rows = load_raw(raw)
            manifest = json.loads((raw.parent / MANIFEST).read_text(encoding="utf-8"))
        summary = summarize(rows)
        write_csv(out / "bench_summary.csv", [
            {**row, "reasons": json.dumps(row.get("reasons", {}), ensure_ascii=False)}
            for row in summary
        ], STAT_FIELDS)
        counts = dict(Counter(row["status"] for row in rows))
        write_json(out / "bench_summary.json", {
            "raw": str(raw), "manifest": str(raw.parent / MANIFEST),
            "source_commit": manifest["source_commit"], "platform": manifest["platform"],
            "counts": counts, "metrics": summary,
        })
        if args.plot:
            plot(summary, out, raw.name)
        print(f"{len(rows)} samples {counts}; CSV/JSON results in {out}")
    except (OSError, ValueError, KeyError, subprocess.SubprocessError, ImportError) as exc:
        cli.exit(1, f"bench_lab2: {exc}\n")
    return int(counts.get("failed", 0) > 0)


if __name__ == "__main__":
    raise SystemExit(main())
