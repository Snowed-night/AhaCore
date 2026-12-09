"""Run the Lab 3 filesystem ablation matrix or redraw saved measurements."""

import argparse
from collections import Counter, defaultdict
import csv
import json
import math
import os
from pathlib import Path
import shutil
import statistics
import subprocess
import tempfile
import time

import fs_lab3
from gradelib import git_commit, git_dirty, parse_output
from qemu import ROOT, build_kernel, qemu_command

KERNEL = ROOT / "os/target/riscv64gc-unknown-none-elf/release/os.bin"
MATRIX = (("fifo", "off"), ("fifo", "on"), ("lru", "off"), ("lru", "on"))
FIXTURES = ("hot", "wal", "empty", "bulk", "ra", "group")
READ_AHEAD_CASE = "perf.d_ra"
READ_AHEAD_PATHS = ("readahead_on", "readahead_off")
KEY = ("config", "engine", "case", "path", "depth")
FIELDS = ("rep", *KEY, "cache_mode", "wal_mode", "status", "reason", "kernel_sha256",
          "fixture_sha256", "log_dir", "host_elapsed_ns")
STATS = ("n", "median", "q1", "q3", "iqr", "cv", "unstable")
SUMMARY = (*KEY, "metric", *STATS, "failed", "not_applicable", "unavailable")


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False, allow_nan=False) + "\n",
                    encoding="utf-8")


def write_csv(path, rows, columns):
    with path.open("w", encoding="utf-8", newline="") as output:
        target = csv.DictWriter(output, fieldnames=columns)
        target.writeheader()
        for row in rows:
            target.writerow({
                key: json.dumps(value, ensure_ascii=False, allow_nan=False)
                if isinstance(value, (dict, list, tuple)) else value
                for key, value in row.items()
            })


def numeric(value):
    return (isinstance(value, (int, float)) and not isinstance(value, bool)
            and value >= 0 and math.isfinite(value))


def read_csv(path):
    with path.open(encoding="utf-8", newline="") as handle:
        reader = csv.DictReader(handle)
        if not set(FIELDS).issubset(reader.fieldnames or ()):
            raise ValueError("unexpected lab3_raw.csv columns")
        rows = []
        seen = set()
        for entry in reader:
            row = {}
            for field, value in entry.items():
                if value in ("", None, "na"):
                    row[field] = None
                elif field in ("cache_mode", "wal_mode", "rep", "depth", "host_elapsed_ns") or field not in FIELDS:
                    try:
                        row[field] = json.loads(value)
                    except json.JSONDecodeError:
                        row[field] = value
                else:
                    row[field] = value
            key = (row["rep"], *(row[name] for name in KEY))
            if key in seen or row["status"] not in {"ok", "failed", "not_applicable"}:
                raise ValueError(f"invalid or duplicate sample: {key}")
            seen.add(key)
            rows.append(row)
    if not rows:
        raise ValueError("lab3_raw.csv contains no samples")
    return rows


def statistics_for(values):
    n = len(values)
    if not n:
        return dict(n=0, median=None, q1=None, q3=None, iqr=None, cv=None, unstable=False)
    median = statistics.median(values)
    q1, _, q3 = statistics.quantiles(values, n=4, method="inclusive") if n > 1 else (median,) * 3
    mean = statistics.fmean(values)
    cv = statistics.stdev(values) / mean if n > 1 and mean else None
    return dict(n=n, median=median, q1=q1, q3=q3, iqr=q3 - q1, cv=cv,
                unstable=cv is not None and cv > 0.20)


def summary(rows):
    buckets = defaultdict(list)
    for row in rows:
        buckets[tuple(row[name] for name in KEY)].append(row)
    result = []
    for key, records in buckets.items():
        counts = Counter(row["status"] for row in records)
        metrics = sorted({field for row in records for field, value in row.items()
                          if field not in FIELDS and numeric(value)})
        for metric in metrics or ("none",):
            samples = [row[metric] for row in records if row["status"] == "ok" and numeric(row.get(metric))]
            result.append({**dict(zip(KEY, key)), "metric": metric, **statistics_for(samples),
                           "failed": counts["failed"], "not_applicable": counts["not_applicable"],
                           "unavailable": counts["ok"] - len(samples)})
    return result


def expected_rows(case, path):
    if case == "perf.c_lookup":
        return [{"path": "lookup", "depth": depth} for depth in (1, 4, 8)]
    if case == "perf.c_bulk":
        return [{"path": "write"}, {"path": "restart_read"}]
    return [{"path": path}]


def rows_for(context, case, path, operation):
    if operation is None:
        return [{**context, **cell, "case": case, "status": "not_applicable",
                 "reason": "comparison_not_applicable"} for cell in expected_rows(case, path)]
    try:
        metrics, reason = operation()
    except (OSError, subprocess.SubprocessError, ValueError) as error:
        metrics, reason = None, str(error)
    if isinstance(metrics, dict):
        metrics = [metrics] if metrics else []
    if not reason and case == "perf.c_lookup":
        if sorted(row.get("depth", -1) for row in metrics or []) != [1, 4, 8]:
            reason = "lookup_depth_missing_or_duplicate"
    if not reason and case == "perf.c_bulk":
        if sorted(row.get("path", "") for row in metrics or []) != ["restart_read", "write"]:
            reason = "bulk_path_missing_or_duplicate"
    if not metrics:
        metrics = expected_rows(case, path)
        reason = reason or "metric_missing"
    records = []
    for item in metrics:
        row = {**item, **context, "case": case, "path": path or item.get("path"),
               "depth": item.get("depth"), "status": "failed" if reason else "ok", "reason": reason}
        elapsed = row.get("elapsed_us")
        if case in ("perf.c_bulk", READ_AHEAD_CASE) and numeric(elapsed):
            size = 3 * 512 if case == READ_AHEAD_CASE else row.get("bytes", row.get("payload_bytes", 65_536))
            row["mib_s"] = size * 1_000_000 / (elapsed * 1_048_576) if elapsed else None
            row["time_status"] = "ok" if elapsed else "coarse_clock"
        if case == "perf.d_group" and numeric(elapsed) and numeric(row.get("writes")):
            row["writes_per_s"] = row["writes"] * 1_000_000 / elapsed if elapsed else None
            row["time_status"] = "ok" if elapsed else "coarse_clock"
        records.append(row)
    return records


def run_host(cargo_env, test, path, case):
    env = dict(os.environ, **cargo_env)
    cmd = ["cargo", "test", "--offline", "--locked", "--manifest-path",
           "easy-fs/Cargo.toml", "--test", "lab3_perf", test, "--", "--exact", "--nocapture"]
    proc = subprocess.run(cmd, cwd=ROOT, env=env, check=False,
                          stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, timeout=180)
    path.write_text(proc.stdout, encoding="utf-8")
    metrics = parse_output("\n".join(line[line.index("[METRIC] "):] for line in proc.stdout.splitlines()
                                      if "[METRIC] " in line)).metrics
    rows = [row for row in metrics if row.get("case") == case and row.get("engine") == "host"]
    if proc.returncode or len(rows) != 1 or rows[0].get("data_ok") != 1:
        return {}, "host_measurement_failed"
    return rows[0], ""


def sample(out, scratch, manifest, fixture_binary, mothers, config, rep, build, seed):
    import lab3_samples as samples
    from lab3_optional import sample_group

    cache, wal = config
    label = f"{cache}/{wal}"
    point = {"rep": rep, "config": label, "cache_mode": cache, "wal_mode": wal, "depth": None}
    cargo_env = build["env"]
    cases = [
        ("perf.a", "cache", "hot", wal == "on",
         lambda ctx, disk: samples.sample_cache(ctx, disk, require_lru=cache == "lru")),
        ("perf.b", "wal", "wal", cache == "lru",
         lambda ctx, disk: samples.sample_wal(ctx, disk, require_wal=wal == "on")),
        ("perf.c_lookup", "lookup", "empty", True,
         lambda ctx, disk: samples.sample_lookup(ctx, disk, seed)),
        ("perf.c_bulk", None, "bulk", True,
         lambda ctx, disk: samples.sample_bulk(ctx, disk, seed)),
        ("perf.d_group", "group", "group", config == ("lru", "on"),
         lambda ctx, disk: sample_group(ctx, disk, serial=False)),
        ("perf.d_group", "serial", "group", config == ("lru", "on"),
         lambda ctx, disk: sample_group(ctx, disk, serial=True)),
    ]
    for case, path, fixture_kind, enabled, callback in cases:
        name = f"{case.replace('.', '-')}-{path or 'both'}"
        logs = out / "serial" / f"rep{rep:02}" / label.replace("/", "-") / name
        context = dict(point, engine="qemu", kernel_sha256=build.get("sha256"),
                       fixture_sha256=manifest["fixture_sha256"][fixture_kind], log_dir=str(logs.relative_to(out)))
        if not enabled:
            yield from rows_for(context, case, path, None)
            continue
        if "kernel" not in build:
            yield from rows_for(context, case, path, lambda: ({}, "kernel_build_failed"))
            continue
        logs.mkdir(parents=True, exist_ok=True)
        disk = scratch / "sample.img"
        shutil.copyfile(mothers[fixture_kind], disk)
        ctx = fs_lab3.Evidence(logs, fixture_path=fixture_binary, kernel=build["kernel"], cargo_env=cargo_env)
        print(f"rep={rep} {label} {case} {path or ''}", flush=True)
        started = time.perf_counter_ns()
        records = rows_for(context, case, path, lambda: callback(ctx, disk))
        elapsed_ns = time.perf_counter_ns() - started
        manifest["runs"].append(dict(context, case=case, path=path, status=records[0]["status"],
                                     reason=records[0]["reason"], host_elapsed_ns=elapsed_ns))
        yield from ({**row, "host_elapsed_ns": elapsed_ns} for row in records)

    for case, test, enabled in (
        ("perf.a", "perf_a_cache_observation", wal == "on"),
        ("perf.b", "perf_b_wal", config == ("lru", "on")),
    ):
        logs = out / "serial" / f"rep{rep:02}" / label.replace("/", "-")
        path = logs / (test + ".log")
        context = dict(point, engine="host", log_dir=str(path.relative_to(out)))
        if enabled:
            logs.mkdir(parents=True, exist_ok=True)
        yield from rows_for(context, case, "cache" if case == "perf.a" else "wal",
                            (lambda: run_host(cargo_env, test, path, case)) if enabled else None)


def direct_read_source(source):
    replacements = [
        (
            "                let result = fs.read(|fs| {\n"
            "                    cursor.read_ahead.read_at(fs, self.inode, cursor.offset, &mut buffer[..chunk])\n"
            "                });",
            "                let result = fs.read(|fs| fs.read_at(self.inode, cursor.offset, &mut buffer[..chunk]));",
        ),
        ("use easy_fs::{DurableFs, IoError, ReadAhead};", "use easy_fs::{DurableFs, IoError};"),
        ("    read_ahead: ReadAhead,\n", ""),
    ]
    for enabled, disabled in replacements:
        if source.count(enabled) != 1:
            raise ValueError("the reference read-ahead dispatch or its cursor definition has changed")
        source = source.replace(enabled, disabled, 1)
    return source


def build_direct_read_kernel(out, scratch, normal):
    build = {"env": normal["env"], "base_config": "lru/on"}
    if "kernel" not in normal:
        build["error"] = "the normal lru/on reference kernel did not build"
        return build
    log = out / "serial" / "readahead-off-build.log"
    log.parent.mkdir(parents=True, exist_ok=True)
    build["log"] = str(log.relative_to(out))
    print("build lru/on read-ahead off (temporary reference source)", flush=True)
    try:
        with tempfile.TemporaryDirectory(prefix="readahead-off-", dir=scratch) as directory:
            tree = Path(directory)
            ignored = shutil.ignore_patterns(".git", "target", "build", "__pycache__", "link_app.S")
            for name in ("os", "easy-fs", "third_party", "UTtests", "user", "bootloader"):
                shutil.copytree(ROOT / name, tree / name, ignore=ignored)
            for name in ("Makefile", "rust-toolchain.toml"):
                shutil.copyfile(ROOT / name, tree / name)

            source = tree / "os/src/fs/durable.rs"
            build["base_source_sha256"] = fs_lab3.sha256(source)
            source.write_text(direct_read_source(source.read_text(encoding="utf-8")), encoding="utf-8")
            build["variant_source_sha256"] = fs_lab3.sha256(source)
            env = os.environ | build["env"]
            env.pop("CARGO_TARGET_DIR", None)
            with log.open("wb") as output:
                subprocess.run(["make", "build", "BASE=1", "CHAPTER=8", "UT_TESTS=1", "OFFLINE=1"],
                               cwd=tree, env=env, stdout=output, stderr=subprocess.STDOUT, check=True)
            kernel = scratch / "readahead-off.bin"
            shutil.copyfile(tree / KERNEL.relative_to(ROOT), kernel)
            digest = fs_lab3.sha256(kernel)
            if digest == normal["sha256"]:
                raise ValueError("disabling read-ahead produced an identical kernel")
            build.update(kernel=kernel, sha256=digest)
    except (OSError, subprocess.SubprocessError, ValueError) as error:
        build["error"] = str(error)
    return build


def sample_read_ahead(out, scratch, manifest, fixture_binary, mother, rep, builds):
    from lab3_optional import sample_ra

    order = READ_AHEAD_PATHS if rep % 2 else READ_AHEAD_PATHS[::-1]
    for path in order:
        build = builds[path]
        logs = out / "serial" / "readahead" / f"rep{rep:02}" / path
        context = dict(rep=rep, config="lru/on", engine="qemu", cache_mode="lru", wal_mode="on",
                       kernel_sha256=build.get("sha256"), fixture_sha256=manifest["fixture_sha256"]["ra"],
                       log_dir=str(logs.relative_to(out)))
        if "kernel" not in build:
            yield from rows_for(context, READ_AHEAD_CASE, path, lambda: ({}, "kernel_build_failed"))
            continue
        logs.mkdir(parents=True, exist_ok=True)
        disk = scratch / "readahead.img"
        shutil.copyfile(mother, disk)
        ctx = fs_lab3.Evidence(logs, fixture_path=fixture_binary, kernel=build["kernel"], cargo_env=build["env"])
        print(f"rep={rep} lru/on {READ_AHEAD_CASE} {path}", flush=True)
        started = time.perf_counter_ns()
        rows = rows_for(context, READ_AHEAD_CASE, path,
                        lambda: sample_ra(ctx, disk, prefetch=path == READ_AHEAD_PATHS[0]))
        elapsed = time.perf_counter_ns() - started
        manifest["runs"].append(dict(context, case=READ_AHEAD_CASE, path=path, status=rows[0]["status"],
                                     reason=rows[0]["reason"], host_elapsed_ns=elapsed))
        yield from ({**row, "host_elapsed_ns": elapsed} for row in rows)


def write_raw(out, rows):
    columns = (*FIELDS, *sorted(set().union(*(row.keys() for row in rows)) - set(FIELDS)))
    write_csv(out / "lab3_raw.csv", rows, columns)


def collect(out, reps, seed, warmups):
    if len(os.sched_getaffinity(0)) != 1:
        raise ValueError("the Lab 3 team ablation must run on a single CPU")
    fixture_binary = Path(fs_lab3.fixture_binary()).resolve()
    manifest = {
        "format": 1, "git_commit": os.getenv("OJ_SOURCE_COMMIT") or git_commit(), "git_dirty": git_dirty(),
        "env": fs_lab3.environment(), "reps": reps, "seed": seed, "warmups": warmups,
        "qemu": qemu_command("<kernel>", "<disk>"), "builds": {}, "runs": [],
        "fixture_binary_sha256": fs_lab3.sha256(fixture_binary),
    }
    rows = []
    builds = {}
    with tempfile.TemporaryDirectory(prefix="lab3-bench-") as directory:
        scratch = Path(directory)
        mothers = {kind: scratch / f"{kind}.img" for kind in FIXTURES}
        for kind, image in mothers.items():
            fs_lab3.fixture(fixture_binary, kind, image)
        manifest["fixture_sha256"] = {kind: fs_lab3.sha256(image) for kind, image in mothers.items()}
        hashes = set()
        for cache, wal in MATRIX:
            label = f"{cache}/{wal}"
            config = {"FS_CACHE": cache, "FS_WAL": wal, "FS_LINKS": "1", "LOG": ""}
            build = {"env": config}
            print(f"build {label}", flush=True)
            try:
                build_kernel(chapter=8, extra_env=config)
                path = scratch / f"{cache}-{wal}.bin"
                shutil.copyfile(KERNEL, path)
                digest = fs_lab3.sha256(path)
                build["sha256"] = digest
                if digest in hashes:
                    raise ValueError("two configurations built identical kernels")
                hashes.add(digest)
                build["kernel"] = path
            except (OSError, subprocess.SubprocessError, ValueError) as error:
                build["error"] = str(error)
            builds[cache, wal] = build
            manifest["builds"][label] = {key: value for key, value in build.items() if key != "kernel"}
        for rep in range(1 - warmups, reps + 1):
            shift = rep % len(MATRIX)
            for config in MATRIX[shift:] + MATRIX[:shift]:
                records = list(sample(out, scratch, manifest, fixture_binary, mothers,
                                      config, rep, builds[config], seed))
                if rep > 0:
                    rows.extend(records)
            write_json(out / "lab3_manifest.json", manifest)
            if rep > 0:
                write_raw(out, rows)
        normal = builds["lru", "on"]
        direct = build_direct_read_kernel(out, scratch, normal)
        ra_builds = dict(zip(READ_AHEAD_PATHS, (normal, direct)))
        ra_reps = max(5, reps)
        manifest["read_ahead_reps"] = ra_reps
        manifest["read_ahead_builds"] = {
            mode: {key: value for key, value in build.items() if key != "kernel"}
            for mode, build in ra_builds.items()
        }
        for rep in range(1 - warmups, ra_reps + 1):
            records = list(sample_read_ahead(out, scratch, manifest, fixture_binary, mothers["ra"], rep, ra_builds))
            write_json(out / "lab3_manifest.json", manifest)
            if rep > 0:
                rows.extend(records)
                write_raw(out, rows)
    return rows, manifest


def plot(out, records):
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    plt.rcParams.update({"font.size": 10, "axes.spines.top": False, "axes.spines.right": False})
    colors = ["#4384a3", "#1d735b", "#c98329", "#67408d"]

    def values(case, configs, metric, *, engine="qemu", path=None, depth=None):
        chosen = []
        for config in configs:
            matches = [row for row in records if row["case"] == case and row["config"] == config
                       and row["engine"] == engine and row["metric"] == metric and row["n"]
                       and (path is None or row["path"] == path) and (depth is None or row["depth"] == depth)]
            chosen.append(matches[0] if len(matches) == 1 else None)
        return chosen

    def bars(ax, labels, data, title, units, multiplier=1.0):
        ax.set(title=title, ylabel=units, xticks=range(len(labels)), xticklabels=labels)
        for i, item in enumerate(data):
            if item is None:
                ax.text(i, 0, "n/a", ha="center", va="bottom")
                continue
            mid, q1, q3 = (item[key] * multiplier for key in ("median", "q1", "q3"))
            ax.bar(i, mid, color=colors[i % len(colors)], width=0.6,
                   yerr=[[mid - q1], [q3 - mid]], capsize=3)
            ax.annotate(f"{mid:.3g} (n={item['n']})", (i, q3), xytext=(0, 5),
                        textcoords="offset points", ha="center", fontsize=9)
        ax.margins(y=0.23)

    def save(fig, name, title, detail):
        fig.suptitle(title, fontsize=14, fontweight="semibold")
        fig.text(0.5, 0.01, detail, ha="center", fontsize=9)
        fig.tight_layout(rect=(0.04, 0.07, 0.98, 0.95))
        fig.savefig(out / name, dpi=180)
        plt.close(fig)

    fs_cache = ["fifo/on", "lru/on"]
    fig, axes = plt.subplots(1, 2, figsize=(9, 3.9))
    bars(axes[0], ["FIFO", "LRU"], values("perf.a", fs_cache, "dev_read_blocks"),
         "Guest hot/cold reads", "Device blocks")
    bars(axes[1], ["FIFO", "LRU"], values("perf.a", fs_cache, "hit_rate", engine="host"),
         "Host cache fixture", "Hit rate (%)", multiplier=100)
    save(fig, "fig1_cache.png", "FIFO and LRU cache comparison",
         "WAL enabled in both groups. Error bars show the interquartile range.")

    fs_wal = ["lru/off", "lru/on"]
    fig, axes = plt.subplots(1, 2, figsize=(9, 3.9))
    bars(axes[0], ["Direct write", "WAL"], values("perf.b", fs_wal, "dev_write_blocks"),
         "Completed device writes", "512-byte blocks")
    bars(axes[1], ["Direct write", "WAL"], values("perf.b", fs_wal, "dev_flushes"),
         "Completed flushes", "Flush requests")
    save(fig, "fig2_wal.png", "Direct writes and write-ahead logging",
         "Single 512-byte overwrite, LRU enabled in both groups. Error bars show the interquartile range.")

    configs = ["/".join(config) for config in MATRIX]
    fig, axes = plt.subplots(1, 2, figsize=(10.5, 4.1))
    for i, config in enumerate(configs):
        data = [(depth, values("perf.c_lookup", [config], "elapsed_us", depth=depth)[0])
                for depth in (1, 4, 8)]
        data = [(depth, item) for depth, item in data if item is not None]
        if data:
            x, items = zip(*data)
            y = [item["median"] / 32 for item in items]
            yerr = [[(item["median"] - item["q1"]) / 32 for item in items],
                    [(item["q3"] - item["median"]) / 32 for item in items]]
            axes[0].errorbar(x, y, yerr=yerr, marker="o", color=colors[i], label=config)
    axes[0].set(title="Path lookup", xlabel="Directory depth", ylabel="µs per open/read/close",
                xticks=[1, 4, 8])
    if axes[0].lines:
        axes[0].legend(frameon=False, fontsize=8)
    for i, (path, name) in enumerate((("write", "write"), ("restart_read", "read after reboot"))):
        data = values("perf.c_bulk", configs, "mib_s", path=path)
        for j, item in enumerate(data):
            if item is not None:
                y = item["median"]
                axes[1].bar(j + (i - 0.5) * 0.35, y, width=0.32, color=colors[i],
                            yerr=[[y - item["q1"]], [item["q3"] - y]], capsize=2,
                            label=name if j == next((k for k, row in enumerate(data) if row is not None), -1) else None)
    axes[1].set(title="64 KiB bulk transfer", ylabel="MiB/s", xticks=range(4), xticklabels=configs)
    if axes[1].patches:
        axes[1].legend(frameon=False, fontsize=8)
    save(fig, "fig3_paths_bulk.png", "Path lookup and bulk file transfer",
         "Each path window contains 32 opens. Each bulk window makes 16 calls of 4096 bytes.")

    fig, grid = plt.subplots(2, 2, figsize=(10.6, 7.0))
    phase, read_rate, commit_count, write_rate = grid.flat
    ra_labels = ["On", "Off"]

    def ra_metric(metric, path):
        item = values(READ_AHEAD_CASE, ["lru/on"], metric, path=path)[0]
        if not item and path == READ_AHEAD_PATHS[0]:
            item = values(READ_AHEAD_CASE, ["lru/on"], metric, path="sequential")[0]
        return item

    labels = [f"{label}\nread {call}" for label in ra_labels for call in (2, 3)]
    data = [ra_metric(metric, path) for path in READ_AHEAD_PATHS
            for metric in ("prefetched_next", "next_demand_reads")]
    bars(phase, labels, data, "When the third logical block reaches the cache", "Device blocks")
    data = [ra_metric("mib_s", path) for path in READ_AHEAD_PATHS]
    bars(read_rate, ra_labels, data, "Three sequential 512-byte reads", "MiB/s")

    group_paths = ("serial", "group")
    group_labels = ["Serial", "Concurrent"]
    data = [values("perf.d_group", ["lru/on"], "journal_header_writes", path=path)[0]
            or values("perf.d_group", ["lru/on"], "commits", path=path)[0] for path in group_paths]
    bars(commit_count, group_labels, data, "Nonempty journal commit headers", "Commits")
    data = [values("perf.d_group", ["lru/on"], "writes_per_s", path=path)[0] for path in group_paths]
    bars(write_rate, group_labels, data, "Write throughput", "Writes per second")
    save(fig, "fig4_extensions.png", "Read-ahead and group commit",
         "Read-ahead uses the same file, workload and cache/WAL configuration. Commit runs use equal write workloads.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--all", action="store_true")
    mode.add_argument("--from-raw", type=Path)
    parser.add_argument("--plot", action="store_true")
    parser.add_argument("--out-dir", type=Path)
    parser.add_argument("--reps", type=int, default=5)
    parser.add_argument("--warmups", type=int, default=1)
    parser.add_argument("--seed", type=int, default=37)
    args = parser.parse_args()
    if args.reps < 1 or args.warmups < 0 or not 0 <= args.seed <= 255:
        parser.error("--reps must be positive, --warmups nonnegative, and --seed in 0..255")
    out = args.out_dir or (args.from_raw.parent if args.from_raw else ROOT / "reports/bench")
    out = out.resolve()
    out.mkdir(parents=True, exist_ok=True)
    try:
        if args.from_raw:
            rows = read_csv(args.from_raw)
            manifest_path = args.from_raw.parent / "lab3_manifest.json"
            manifest = json.loads(manifest_path.read_text(encoding="utf-8")) if manifest_path.exists() else None
        else:
            rows, manifest = collect(out, args.reps, args.seed, args.warmups)
        result = summary(rows)
        status = Counter(row["status"] for row in rows)
        write_csv(out / "lab3_summary.csv", result, SUMMARY)
        write_json(out / "lab3_summary.json", {"format": 1, "status": dict(status),
                                             "manifest": manifest, "statistics": result})
        if args.plot:
            plot(out, result)
    except (OSError, ValueError) as error:
        parser.exit(1, f"bench: {error}\n")
    print(" ".join(f"{key}={count}" for key, count in status.items()))
    return int(status["failed"] != 0)


if __name__ == "__main__":
    raise SystemExit(main())
