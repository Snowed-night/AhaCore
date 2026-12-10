"""Measure the Lab 4 I/O configurations and regenerate plots from the raw CSV."""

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

MODES = ("A", "B", "C")
NO_COALESCE = "C-no-coalesce"
CONFIGS = (*MODES, NO_COALESCE)
READER_COUNTS = (1, 2, 4)
FIXTURES = {"A": "bulk", "B": "hot", "C": "mixed"}
DEFAULT_SEED = 37

KEY = ("scenario", "config", "k")
FIELDS = (*KEY, "rep", "seed", "sector", "status", "reason", "host_elapsed_ns",
          "cpuset", "kernel_sha256", "fixture_sha256", "log_dir")
TEXT_FIELDS = {"scenario", "config", "status", "reason", "kernel_sha256", "fixture_sha256", "log_dir"}
STAT_FIELDS = ("n", "median", "q1", "q3", "iqr")
SUMMARY_FIELDS = (*KEY, "metric", *STAT_FIELDS, "failed", "not_applicable", "unavailable")
MEASURES = {
    "A": ("virtio_notify_cnt", "avg_batch_x100", "virtio_max_in_flight", "ext_irq_cnt",
          "elapsed_us", "write_mib_s_x100"),
    "B": ("target_reads", "logical_reads", "elapsed_us"),
    "C": ("compute_steps", "irq_pct_x100", "virtio_max_in_flight", "virtio_desc_backpressure_cnt",
          "elapsed_us"),
}
RAW_NAME = "lab4_raw.csv"
MANIFEST_NAME = "lab4_manifest.json"


def write_json(path, value):
    path.write_text(json.dumps(value, indent=2, ensure_ascii=False, allow_nan=False) + "\n",
                    encoding="utf-8")


def write_csv(path, rows, columns):
    with path.open("w", encoding="utf-8", newline="") as output:
        writer = csv.DictWriter(output, fieldnames=columns)
        writer.writeheader()
        for row in rows:
            writer.writerow({
                key: json.dumps(value, ensure_ascii=False, allow_nan=False)
                if isinstance(value, (dict, tuple, list, bool)) else value
                for key, value in row.items()
            })


def write_raw(path, rows):
    metrics = sorted(set().union(*(row.keys() for row in rows)) - set(FIELDS))
    write_csv(path, sorted(rows, key=lambda row: (*(row[field] for field in KEY), row["rep"])),
              (*FIELDS, *metrics))


def read_raw(path):
    def parse(field, value):
        if field in TEXT_FIELDS:
            return value
        if value == "":
            return None
        try:
            return json.loads(value)
        except json.JSONDecodeError:
            return value

    rows = []
    seen = set()
    with path.open(encoding="utf-8", newline="") as source:
        reader = csv.DictReader(source)
        if not set(FIELDS).issubset(reader.fieldnames or ()):
            raise ValueError(f"unexpected columns in {path}")
        for raw in reader:
            if None in raw or None in raw.values():
                raise ValueError(f"wrong number of columns at {path}:{reader.line_num}")
            row = {field: parse(field, value) for field, value in raw.items()}
            scenario, config, k = key = tuple(row[field] for field in KEY)
            rep = row["rep"]
            if (
                scenario not in FIXTURES or config not in CONFIGS
                or (config == NO_COALESCE and scenario != "B")
                or type(k) is not int or k not in (READER_COUNTS if scenario == "B" else (0,))
                or type(rep) is not int or rep < 1
                or row["status"] not in {"ok", "failed", "not_applicable"}
                or (*key, rep) in seen
            ):
                raise ValueError(f"invalid or duplicate sample at {path}:{reader.line_num}")
            seen.add((*key, rep))
            rows.append(row)
    if not rows:
        raise ValueError(f"{path} contains no samples")
    return rows


def numeric(value):
    return type(value) in (int, float) and value >= 0 and math.isfinite(value)


def summarize(rows):
    groups = defaultdict(list)
    for row in rows:
        groups[tuple(row[field] for field in KEY)].append(row)
    result = []
    for key, group in sorted(groups.items()):
        states = Counter(row["status"] for row in group)
        metrics = {*MEASURES[key[0]], *(field for row in group for field, value in row.items()
                                        if field not in FIELDS and numeric(value))}
        for metric in sorted(metrics):
            values = [row[metric] for row in group if row["status"] == "ok" and numeric(row.get(metric))]
            median = statistics.median(values) if values else None
            q1, _, q3 = (statistics.quantiles(values, n=4, method="inclusive") if len(values) > 1
                         else (median,) * 3)
            result.append(dict(zip(KEY, key), metric=metric, n=len(values), median=median, q1=q1, q3=q3,
                               iqr=q3 - q1 if values else None, failed=states["failed"],
                               not_applicable=states["not_applicable"], unavailable=states["ok"] - len(values)))
    return result


def for_config(config):
    if config != NO_COALESCE:
        yield "A", 0
    for k in READER_COUNTS:
        yield "B", k
    if config != NO_COALESCE:
        yield "C", 0


def build_kernels(scratch):
    import fs_lab4
    from qemu import ROOT, build_kernel

    built = {}
    digests = set()
    for config in CONFIGS:
        no_coalesce = config == NO_COALESCE
        build_env = {"UTCORE_IO_MODE": "C" if no_coalesce else config,
                     "UTCORE_IO_COALESCE": "0" if no_coalesce else "1",
                     "UTCORE_IO_TEST": "", "LOG": ""}
        build = built[config] = {"env": build_env}
        kernel = scratch / f"mode-{config}.bin"
        print(f"build {config}", flush=True)
        try:
            build_kernel(chapter=8, extra_env=build_env)
            shutil.copyfile(ROOT / "os/target/riscv64gc-unknown-none-elf/release/os.bin", kernel)
            digest = fs_lab4.sha256(kernel)
            if digest in digests:
                raise ValueError("identical kernels for different configurations")
            digests.add(digest)
            build.update(kernel=kernel, sha256=digest)
        except (OSError, subprocess.SubprocessError, ValueError) as error:
            build["error"] = str(error)
            print(f"build {config}: {error}", flush=True)
    return built


def validate_sample(row, scenario, config, k):
    if scenario == "B":
        expected_reads = k if config == NO_COALESCE else 1
        if row.get("k") != k or row.get("data_ok") != 1:
            return "reader_data_or_count"
        if row.get("logical_reads") != k or row.get("target_reads") != expected_reads:
            return "target_read_count"
    elif row.get("io_mode") != MODES.index(config):
        return "unexpected_io_mode"
    elif scenario == "A" and row.get("reboot_ok") != 1:
        return "reboot_verification"
    elif scenario == "C" and row.get("compute_steps", 0) <= 0:
        return "background_compute_stalled"
    return ""


def point(out, scratch, config, rep, seed, scenario, k, build, fixtures, fixture_binary, env):
    from fs_lab4 import Evidence
    from lab4_samples import sample_a, sample_b, sample_c

    fixture = fixtures[FIXTURES[scenario]]
    name = f"serial/rep{rep:02d}/{config}/{scenario.lower()}"
    if k:
        name += f"-k{k}"
    common = dict(scenario=scenario, config=config, k=k, rep=rep, status="failed",
                  seed=seed if scenario == "A" else None, sector=fixture.get("sector"),
                  cpuset=env["cpuset"], kernel_sha256=build.get("sha256"),
                  fixture_sha256=fixture["sha256"], log_dir=name)
    if "kernel" not in build:
        return dict(common, reason="kernel_build_failed")

    logs = out / name
    disk = scratch / "sample.img"
    start = time.perf_counter_ns()
    metrics = {}
    try:
        shutil.copyfile(fixture["path"], disk)
        ctx = Evidence(logs, fixture_path=fixture_binary, kernel=build["kernel"], cargo_env=build["env"])
        if scenario == "A":
            metrics, reason = sample_a(ctx, disk, seed)
        elif scenario == "B":
            metrics, reason = sample_b(ctx, disk, fixture["sector"], k)
        else:
            metrics, reason = sample_c(ctx, disk, fixture["sector"])
        metrics = metrics or {}
        reason = reason or validate_sample(metrics, scenario, config, k)
        elapsed = metrics.get("elapsed_us")
        size = metrics.get("bytes")
        if scenario == "A" and numeric(elapsed) and elapsed and numeric(size):
            metrics["write_mib_s_x100"] = size * 100_000_000 // (elapsed * 1_048_576)
    except (OSError, subprocess.SubprocessError, ValueError, KeyError) as error:
        reason = str(error)
    print(f"rep={rep} config={config} scenario={scenario} k={k}: {reason or 'ok'}", flush=True)
    return {**metrics, **common, "status": "failed" if reason else "ok", "reason": reason,
            "host_elapsed_ns": time.perf_counter_ns() - start}


def collect(out, reps, seed):
    import fs_lab4
    from gradelib import git_commit, git_dirty
    from qemu import ROOT, qemu_command

    env = fs_lab4.environment()
    if len(env["cpuset"]) != 1:
        raise ValueError("run Lab 4 benchmarking on a single CPU (taskset or a container cpuset)")
    fixture_binary = Path(fs_lab4.fixture_binary()).resolve()
    manifest = {
        "format": 1,
        "git_commit": os.getenv("OJ_SOURCE_COMMIT") or git_commit(),
        "git_dirty": git_dirty(),
        "env": env,
        "reps": reps,
        "seed": seed,
        "qemu": qemu_command("<kernel>", "<disk>"),
        "bootloader_sha256": fs_lab4.sha256(ROOT / "bootloader/rustsbi-qemu.bin"),
        "disk_source_sha256": fs_lab4.sha256(ROOT / "os/src/disk.rs"),
        "fixture_binary_sha256": fs_lab4.sha256(fixture_binary),
        "no_coalesce_control": {"mode": "C", "build_env": "UTCORE_IO_COALESCE=0"},
        "runs": [],
    }
    rows = []
    with tempfile.TemporaryDirectory(prefix="lab4-bench-") as name:
        scratch = Path(name)
        fixtures = {}
        for kind in FIXTURES.values():
            disk = scratch / f"{kind}.img"
            fs_lab4.fixture(fixture_binary, kind, disk)
            fixtures[kind] = {"path": disk, "sha256": fs_lab4.sha256(disk)}
            if kind in ("hot", "mixed"):
                fixtures[kind]["sector"] = fs_lab4.Image(disk).file("hot")[2][0]
        manifest["fixture_sha256"] = {kind: fixture["sha256"] for kind, fixture in fixtures.items()}
        manifest["target_sectors"] = {kind: fixture["sector"] for kind, fixture in fixtures.items()
                                      if "sector" in fixture}
        builds = build_kernels(scratch)
        manifest["builds"] = {config: {key: value for key, value in build.items() if key != "kernel"}
                              for config, build in builds.items()}
        for rep in range(1, reps + 1):
            offset = (rep - 1) % len(CONFIGS)
            for config in CONFIGS[offset:] + CONFIGS[:offset]:
                for scenario, k in for_config(config):
                    row = point(out, scratch, config, rep, seed, scenario, k, builds[config],
                                fixtures, fixture_binary, env)
                    rows.append(row)
                    manifest["runs"].append({field: row.get(field) for field in FIELDS})
            write_raw(out / RAW_NAME, rows)
            write_json(out / MANIFEST_NAME, manifest)
    return rows, manifest


def read_reduction(records):
    medians = {(row["config"], row["k"]): row["median"] for row in records
               if row["scenario"] == "B" and row["metric"] == "target_reads"}
    reductions = {}
    for k in READER_COUNTS:
        on = medians.get(("C", k))
        off = medians.get((NO_COALESCE, k))
        reductions[str(k)] = 100 * (off - on) / off if on is not None and off else None
    return reductions


def plot(out, records, reductions):
    import matplotlib
    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    plt.rcParams.update({"font.size": 10, "axes.spines.top": False, "axes.spines.right": False,
                         "axes.labelcolor": "#263645", "text.color": "#172735"})
    stats = {(*(row[field] for field in KEY), row["metric"]): row for row in records}
    colors = ("#54758c", "#c27b31", "#177767")
    mode_ticks = ["Mode A", "Mode B", "Mode C"]

    def metric_bar(ax, keys, metric, width, offset, color, *, scale=1, label=None):
        entries = [(index + offset, stats.get((*key, metric))) for index, key in enumerate(keys)]
        present = [(index, row) for index, row in entries if row and row["n"]]
        if present:
            x, data = zip(*present)
            bar_colors = [color[round(index - offset)] for index in x] if isinstance(color, tuple) else color
            ax.bar(x, [row["median"] / scale for row in data], width=width, color=bar_colors,
                   yerr=[[(row["median"] - row["q1"]) / scale for row in data],
                         [(row["q3"] - row["median"]) / scale for row in data]],
                   capsize=3, label=label)
        for index, row in entries:
            if not row or not row["n"]:
                ax.text(index, 0.04, "n/a", ha="center", va="bottom", fontsize=8,
                        transform=ax.get_xaxis_transform())

    def axes_style(ax, labels, title, ylabel):
        ax.set(title=title, ylabel=ylabel, xticks=range(len(labels)), xticklabels=labels,
               xlim=(-0.5, len(labels) - 0.5), ylim=(0, None))
        ax.grid(axis="y", alpha=0.24)
        ax.set_axisbelow(True)

    def mode_panel(ax, scenario, metric, title, ylabel, scale=1):
        keys = [(scenario, mode, 0) for mode in MODES]
        metric_bar(ax, keys, metric, 0.60, 0, colors, scale=scale)
        axes_style(ax, mode_ticks, title, ylabel)

    def save(fig, name, title, context):
        fig.suptitle(title, x=0.065, ha="left", fontsize=16, fontweight="semibold")
        fig.text(0.065, 0.026, f"{context}\nBars show medians, with first and third quartiles at the whiskers.",
                 fontsize=9, color="#455968", va="bottom")
        fig.tight_layout(rect=(0.04, 0.10, 0.99, 0.92), h_pad=2.2, w_pad=2.3)
        fig.savefig(out / name, dpi=160, facecolor="white")
        plt.close(fig)

    fig, grid = plt.subplots(2, 2, figsize=(10, 6.2))
    for ax, args in zip(grid.flat, [
        ("virtio_notify_cnt", "VirtIO device notifications", "Notifications"),
        ("write_mib_s_x100", "Effective write throughput", "MiB/s", 100),
        ("virtio_max_in_flight", "Peak queue depth", "Requests in flight"),
        ("ext_irq_cnt", "External interrupts", "Interrupts"),
    ]):
        mode_panel(ax, "A", *args)
    save(fig, "fig1_io_modes.png", "32 KiB write and WAL commit",
         "A waits for each block. B queues multiple requests and notifies per request. C combines notifications.")

    fig, axes = plt.subplots(1, 2, figsize=(10, 4.4))
    labels = [f"K={k}" for k in READER_COUNTS]
    for ax, metric, title, unit in zip(axes, ("target_reads", "elapsed_us"),
                                       ("Physical reads of the target block", "Total read window"),
                                       ("Device requests", "Microseconds")):
        for index, (config, label) in enumerate((("C", "Coalescing on"), (NO_COALESCE, "Coalescing off"))):
            keys = [("B", config, k) for k in READER_COUNTS]
            metric_bar(ax, keys, metric, 0.32, (index - 0.5) * 0.36,
                       (colors[2], colors[0])[index], label=label)
        axes_style(ax, labels, title, unit)
        if ax.patches:
            ax.legend(frameon=False, loc="upper left")
    reduction = reductions["4"]
    context = "Each group reads the same uncached block through independent file handles in Mode C."
    if reduction is not None:
        context += f" At K=4, physical reads fell {reduction:.0f}%."
    save(fig, "fig2_read_coalesce.png", "Concurrent same-block reads", context)

    fig, grid = plt.subplots(2, 2, figsize=(10, 6.2))
    for ax, args in zip(grid.flat, [
        ("compute_steps", "Background progress during I/O", "Compute steps"),
        ("irq_pct_x100", "Time handling external interrupts", "% of guest window", 100),
        ("virtio_max_in_flight", "Peak queue depth", "Requests in flight"),
        ("virtio_desc_backpressure_cnt", "Descriptor backpressure", "Wait observations"),
    ]):
        mode_panel(ax, "C", *args)
    save(fig, "fig3_mixed_io.png", "Concurrent I/O and background computation",
         "Each mode uses the same disk image, I/O workload and background computation.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group(required=True)
    mode.add_argument("--all", action="store_true", help="build kernels and measure all scenarios")
    mode.add_argument("--from-raw", type=Path, help="recompute summaries and figures from a raw CSV")
    parser.add_argument("--plot", action="store_true", help="draw all three figures after collecting")
    parser.add_argument("--out-dir", type=Path)
    parser.add_argument("--reps", type=int, default=3)
    parser.add_argument("--seed", type=int, default=DEFAULT_SEED)
    args = parser.parse_args()
    if args.reps < 1 or not 0 <= args.seed <= 255:
        parser.error("--reps must be positive and --seed must be in 0..255")

    default_out = args.from_raw.parent if args.from_raw else Path(__file__).resolve().parents[1] / "reports/bench"
    out = (args.out_dir or default_out).resolve()
    try:
        out.mkdir(parents=True, exist_ok=True)
        if args.from_raw:
            rows = read_raw(args.from_raw)
            path = args.from_raw.parent / MANIFEST_NAME
            manifest = json.loads(path.read_text(encoding="utf-8")) if path.is_file() else None
            if args.from_raw.resolve() != out / RAW_NAME:
                shutil.copyfile(args.from_raw, out / RAW_NAME)
            if manifest and path.resolve() != out / MANIFEST_NAME:
                write_json(out / MANIFEST_NAME, manifest)
        else:
            rows, manifest = collect(out, args.reps, args.seed)
        result = summarize(rows)
        status = Counter(row["status"] for row in rows)
        reductions = read_reduction(result)
        write_csv(out / "lab4_summary.csv", result, SUMMARY_FIELDS)
        write_json(out / "lab4_summary.json", {"format": 1, "status": dict(status),
                                             "read_coalesce_reduction_pct": reductions,
                                             "manifest": manifest, "statistics": result})
        if args.plot or args.from_raw:
            plot(out, result, reductions)
    except (ImportError, OSError, subprocess.SubprocessError, ValueError) as error:
        parser.exit(1, f"bench: {error}\n")
    print(" ".join(f"{key}={count}" for key, count in sorted(status.items())))
    return int(status["failed"] != 0)


if __name__ == "__main__":
    raise SystemExit(main())
