"""Lab 1 自动化性能采集与消融出图。

对每一个（调度算法, 参数配置）组合**独立冷启动 QEMU 重复 R 次**（缺省 5），
取中位数为主值，同时报告 IQR 与 CV；``CV > 20%`` 时标记 ``unstable=1``。

用法：

    python3 UTtests/bench_lab1.py --all --plot
"""

import argparse
import csv
import json
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from gradelib import parse_output, summarize  # noqa: E402
from qemu import ROOT, build_kernel, run_app  # noqa: E402

PERF_APP = "ch5b_lab1_perf"
OUT_DIR = ROOT / "reports" / "bench"

#: 实验对照组标签 -> 编译期开关组合
GROUPS = {
    "eager_stride": [{"SCHED_ALGO": "stride", "COW_MODE": "eager"}],
    "eager_rr": [{"SCHED_ALGO": "rr", "COW_MODE": "eager"}],
    "cow_mlfq": [
        {
            "SCHED_ALGO": "mlfq",
            "COW_MODE": "cow",
            "MLFQ_BOOST_US": 200000,
            "TIMER_HZ": 100,
        }
    ],
    "eager_mlfq": [{"SCHED_ALGO": "mlfq", "COW_MODE": "eager"}],
    "boost_ablation": [
        {"SCHED_ALGO": "mlfq", "COW_MODE": "cow", "MLFQ_BOOST_US": value}
        for value in (0, 100000, 200000, 500000)
    ],
    "timer_ablation": [
        {"SCHED_ALGO": "mlfq", "COW_MODE": "cow", "TIMER_HZ": value}
        for value in (1000, 500, 200, 100)
    ],
}


def config_label(env):
    parts = []
    for key in ("SCHED_ALGO", "COW_MODE", "MLFQ_BOOST_US", "TIMER_HZ"):
        if key in env:
            parts.append(f"{key.lower()}={env[key]}")
    return ",".join(parts) if parts else "default"


def collect(env, reps, base=2):
    """编译一次并冷启动运行 ``reps`` 次，返回每次的指标列表。"""
    build_kernel(base, env)
    runs = []
    for rep in range(1, reps + 1):
        output, meta = run_app(PERF_APP, base=base, build=False, retries=0)
        parsed = parse_output(output)
        if parsed.panicked:
            raise RuntimeError(f"{config_label(env)} 第 {rep} 次运行内核 panic")
        entries = []
        for entry in parsed.metrics:
            entry = dict(entry)
            entry["rep"] = rep
            entries.append(entry)
        runs.append(entries)
        print(f"    rep {rep}/{reps}: {len(entries)} 条 [METRIC]")
    return runs


def flatten(group, label, runs):
    """把多次运行的指标展开为 CSV 行。"""
    rows = []
    for entries in runs:
        for entry in entries:
            case = entry["case"]
            for key, value in entry.items():
                if key in {"case", "rep"}:
                    continue
                rows.append(
                    {
                        "group": group,
                        "config": label,
                        "rep": entry["rep"],
                        "case": case,
                        "key": key,
                        "value": value,
                        "path": entry.get("path", ""),
                        "n": entry.get("n", ""),
                    }
                )
    return rows


def aggregate(rows):
    """按 (group, config, case, key, path, n) 聚合跨冷启动统计。"""
    buckets = {}
    for row in rows:
        key = (row["group"], row["config"], row["case"], row["key"], row["path"], row["n"])
        buckets.setdefault(key, []).append(row["value"])
    summary = []
    for key, values in buckets.items():
        numeric = [v for v in values if isinstance(v, (int, float))]
        if not numeric:
            continue
        stats = summarize(numeric)
        summary.append(
            {
                "group": key[0],
                "config": key[1],
                "case": key[2],
                "key": key[3],
                "path": key[4],
                # 指标自身的维度（如 A1 的脏页数、B3 的队列长度）必须保留为 n，
                # 冷启动样本数单独记为 samples，否则两者会互相覆盖。
                "n": key[5],
                **{k: v for k, v in stats.items() if k != "n"},
                "samples": stats.get("n", 0),
            }
        )
    return summary


def write_csv(path, rows, fieldnames):
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", newline="", encoding="utf-8") as handle:
        writer = csv.DictWriter(handle, fieldnames=fieldnames)
        writer.writeheader()
        writer.writerows(rows)


#: 图 1 / 图 3 只画四个核心对照组；消融组在专门的图里呈现。
CORE_GROUPS = ("eager_stride", "eager_rr", "eager_mlfq", "cow_mlfq")


def plot(summary, out_dir):
    """输出 4 组核心图表。"""
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    out_dir.mkdir(parents=True, exist_ok=True)
    produced = []

    def pick(case, key, path=None, n=None):
        result = {}
        for entry in summary:
            if entry["case"] != case or entry["key"] != key:
                continue
            if path is not None and entry["path"] != path:
                continue
            if n is not None and str(entry["n"]) != str(n):
                continue
            result[(entry["group"], entry["config"])] = entry
        return result

    # 图 1：模块 A1 进程创建（延迟 + 物理帧分配随脏页数 N 变化）
    fig, axes = plt.subplots(1, 2, figsize=(12, 4.5))
    for group in CORE_GROUPS:
        path_name = "cow_fork_exec" if group == "cow_mlfq" else "eager_fork_exec"
        sizes = []
        latency = []
        frames = []
        for n in (16, 64, 256, 1024):
            hit = None
            allocation = None
            for entry in summary:
                if (
                    entry["group"] != group
                    or entry["case"] != "perf.a1"
                    or entry["path"] != path_name
                    or str(entry["n"]) != str(n)
                ):
                    continue
                if entry["key"] == "avg_us":
                    hit = entry["median"]
                elif entry["key"] == "alloc_frames":
                    allocation = entry["median"]
            if hit is None:
                continue
            sizes.append(n)
            latency.append(hit)
            frames.append(allocation if allocation is not None else 0)
        if not sizes:
            continue
        axes[0].plot(sizes, latency, marker="o", label=group)
        axes[1].plot(sizes, frames, marker="s", label=group)
    axes[0].set_title("A1 fork+exec latency (us)")
    axes[0].set_xlabel("dirty pages N")
    axes[0].set_ylabel("avg_us (median of cold runs)")
    axes[1].set_title("A1 physical frames allocated per fork")
    axes[1].set_xlabel("dirty pages N")
    axes[1].set_ylabel("alloc_frames (log)")
    for axis in axes:
        axis.set_xscale("log", base=2)
        axis.grid(alpha=0.3, which="both")
        axis.legend(fontsize=8)
    axes[1].set_yscale("log")
    fig.tight_layout()
    path = out_dir / "fig1_a1_fork_cost.png"
    fig.savefig(path, dpi=140)
    plt.close(fig)
    produced.append(path)

    # 图 2：模块 A2 Copy vs Reuse
    fig, axis = plt.subplots(figsize=(7, 4.5))
    labels = []
    instret = []
    cycles = []
    for group_config in sorted(
        {(e["group"], e["config"]) for e in summary if e["case"] == "perf.a2"}
    ):
        for path_name in ("copy", "reuse"):
            entry = pick("perf.a2", "net_mean_instret", path=path_name).get(group_config)
            entry_c = pick("perf.a2", "net_mean_cycles", path=path_name).get(group_config)
            if entry is None:
                continue
            labels.append(f"{group_config[0]}\n{path_name}")
            instret.append(entry["median"])
            cycles.append(entry_c["median"] if entry_c else 0)
    positions = range(len(labels))
    axis.bar([p - 0.2 for p in positions], instret, width=0.4, label="net instret")
    axis.bar([p + 0.2 for p in positions], cycles, width=0.4, label="net cycles")
    axis.set_xticks(list(positions))
    axis.set_xticklabels(labels, fontsize=7)
    axis.set_title("A2 COW fault recovery: Copy vs Reuse")
    axis.grid(alpha=0.3, axis="y")
    axis.legend()
    fig.tight_layout()
    path = out_dir / "fig2_a2_copy_vs_reuse.png"
    fig.savefig(path, dpi=140)
    plt.close(fig)
    produced.append(path)

    # 图 3：模块 B1 混合负载 + B3 选队复杂度
    fig, axes = plt.subplots(1, 2, figsize=(12, 4.5))
    b1_labels = []
    b1_switch = []
    b1_resp = []
    for group in CORE_GROUPS:
        switch = None
        resp = None
        for entry in summary:
            if entry["case"] != "perf.b1" or entry["group"] != group:
                continue
            if entry["key"] == "ctx_switch_cnt":
                switch = entry["median"]
            elif entry["key"] == "short_resp_us":
                resp = entry["median"]
        if switch is None:
            continue
        b1_labels.append(group)
        b1_switch.append(switch)
        b1_resp.append(resp if resp is not None else 0)

    positions = list(range(len(b1_labels)))
    bars = axes[0].bar(positions, b1_switch, width=0.5, color="#4C78A8", label="ctx_switch_cnt")
    axes[0].set_ylabel("ctx_switch_cnt")
    axes[0].set_xticks(positions)
    axes[0].set_xticklabels(b1_labels, fontsize=8)
    for rect, value in zip(bars, b1_switch):
        axes[0].text(rect.get_x() + rect.get_width() / 2, value, str(int(value)),
                     ha="center", va="bottom", fontsize=7)
    twin = axes[0].twinx()
    twin.plot(positions, b1_resp, marker="s", color="#E45756", linestyle="--",
              label="short_resp_us")
    twin.set_ylabel("short_resp_us (ms)")
    axes[0].set_title("B1 mixed workload: switches vs short-task response")
    axes[0].grid(alpha=0.3, axis="y")
    lines, labels = axes[0].get_legend_handles_labels()
    lines2, labels2 = twin.get_legend_handles_labels()
    axes[0].legend(lines + lines2, labels + labels2, fontsize=7, loc="upper left")

    for group in CORE_GROUPS:
        sizes = []
        values = []
        for n in (1, 10, 50, 100, 200):
            for entry in summary:
                if (
                    entry["case"] == "perf.b3"
                    and entry["group"] == group
                    and entry["key"] == "avg_instret"
                    and str(entry["n"]) == str(n)
                ):
                    sizes.append(n)
                    values.append(entry["median"])
        if sizes:
            axes[1].plot(sizes, values, marker="o", label=group)
    axes[1].set_title("B3 fetch cost vs ready-queue size")
    axes[1].set_xlabel("N (ready tasks)")
    axes[1].set_ylabel("avg_instret per enqueue+fetch (log)")
    axes[1].set_yscale("log")
    axes[1].grid(alpha=0.3, which="both")
    axes[1].legend(fontsize=8)
    fig.tight_layout()
    path = out_dir / "fig3_b1_b3.png"
    fig.savefig(path, dpi=140)
    plt.close(fig)
    produced.append(path)

    # 图 4：模块 B2 Boost 消融 + B4 TIMER_HZ 消融
    fig, axes = plt.subplots(1, 2, figsize=(12, 4.5))

    def param_of(config, key):
        for part in config.split(","):
            name, _, value = part.partition("=")
            if name.strip() == key:
                return value.strip()
        return None

    def boost_text(value):
        try:
            number = int(value)
        except (TypeError, ValueError):
            return str(value)
        return "off" if number == 0 else f"{number // 1000}ms"

    boost_x = []
    boost_wait = []
    for entry in summary:
        if entry["case"] != "perf.b2" or entry["key"] != "long_max_wait_us":
            continue
        value = param_of(entry["config"], "mlfq_boost_us")
        if value is None or entry["group"] not in ("boost_ablation", "cow_mlfq"):
            continue
        label = boost_text(value)
        if label in boost_x:
            continue
        boost_x.append(label)
        boost_wait.append(entry["median"])
    order = ["off", "100ms", "200ms", "500ms"]
    pairs = sorted(zip(boost_x, boost_wait), key=lambda item: order.index(item[0]) if item[0] in order else 99)
    bars = axes[0].bar(range(len(pairs)), [value for _, value in pairs], color="#4C78A8")
    for rect, (_, value) in zip(bars, pairs):
        axes[0].text(rect.get_x() + rect.get_width() / 2, value, str(int(value)),
                     ha="center", va="bottom", fontsize=7)
    axes[0].set_xticks(range(len(pairs)))
    axes[0].set_xticklabels([label for label, _ in pairs], fontsize=8)
    axes[0].set_xlabel("MLFQ_BOOST_US")
    axes[0].set_ylabel("long_max_wait_us")
    axes[0].set_title("B2 boost period ablation: long-task max wait")
    axes[0].grid(alpha=0.3, axis="y")

    hz_x = []
    overrun = []
    overhead = []
    for entry in summary:
        if entry["case"] != "perf.b4" or entry["group"] not in ("timer_ablation", "cow_mlfq"):
            continue
        hz = param_of(entry["config"], "timer_hz")
        if hz is None:
            continue
        if entry["key"] == "max_overrun_us" and hz not in hz_x:
            hz_x.append(hz)
            overrun.append(entry["median"])
        elif entry["key"] == "irq_overhead_pct" and hz in hz_x:
            overhead.append(entry["median"])
    order_hz = sorted(hz_x, key=lambda value: int(value), reverse=True)
    index_of = {hz: hz_x.index(hz) for hz in hz_x}
    overrun = [overrun[index_of[hz]] for hz in order_hz]
    if len(overhead) == len(hz_x):
        overhead = [overhead[index_of[hz]] for hz in order_hz]
    positions = range(len(order_hz))
    axes[1].bar([p - 0.2 for p in positions], overrun, width=0.4, label="max_overrun_us")
    if len(overhead) == len(order_hz):
        axes[1].bar(
            [p + 0.2 for p in positions],
            [value * 1000 for value in overhead],
            width=0.4,
            label="irq_overhead_pct x1000",
        )
    axes[1].set_xticks(list(positions))
    axes[1].set_xticklabels([f"{hz}Hz" for hz in order_hz], fontsize=8)
    axes[1].set_xlabel("TIMER_HZ")
    axes[1].set_title("B4 timer check period ablation")
    axes[1].grid(alpha=0.3, axis="y")
    axes[1].legend(fontsize=8)
    fig.tight_layout()
    path = out_dir / "fig4_b2_b4.png"
    fig.savefig(path, dpi=140)
    plt.close(fig)
    produced.append(path)

    return produced


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--all", action="store_true", help="跑完整编译开关矩阵")
    parser.add_argument("--plot", action="store_true", help="输出 matplotlib 图表")
    parser.add_argument("--reps", type=int, default=5)
    parser.add_argument("--groups", help="只跑指定对照组（逗号分隔）")
    parser.add_argument("--base", type=int, default=2)
    parser.add_argument("--out-dir", default=str(OUT_DIR))
    parser.add_argument(
        "--from-raw",
        nargs="?",
        const="",
        default=None,
        help="不跑 QEMU，直接从已有的 bench_raw.csv 重新聚合（可配合 --plot）",
    )
    args = parser.parse_args()

    out_dir = Path(args.out_dir)
    if args.from_raw is not None:
        raw_path = Path(args.from_raw) if args.from_raw else out_dir / "bench_raw.csv"
        with raw_path.open(encoding="utf-8") as handle:
            rows = []
            for row in csv.DictReader(handle):
                value = row["value"]
                try:
                    value = float(value) if "." in value else int(value)
                except ValueError:
                    pass
                rows.append({**row, "value": value, "rep": int(row["rep"])})
        summary = aggregate(rows)
        write_csv(
            out_dir / "bench_summary.csv",
            summary,
            ["group", "config", "case", "key", "path", "n", "median", "iqr", "cv", "unstable", "samples"],
        )
        (out_dir / "bench_summary.json").write_text(
            json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
        )
        print(f"从 {raw_path} 重新聚合 {len(summary)} 条汇总")
        if args.plot:
            for path in plot(summary, out_dir):
                print(f"图表：{path}")
        return 0
    selected = (
        [g for g in args.groups.split(",") if g] if args.groups else list(GROUPS)
    )
    if not args.all and not args.groups:
        selected = ["cow_mlfq"]

    rows = []
    started = time.time()
    for group in selected:
        if group not in GROUPS:
            print(f"[SKIP] 未知对照组 {group}")
            continue
        for env in GROUPS[group]:
            label = config_label(env)
            print(f"\n### {group} / {label}")
            runs = collect(env, args.reps, base=args.base)
            rows.extend(flatten(group, label, runs))

    raw_path = out_dir / "bench_raw.csv"
    write_csv(
        raw_path,
        rows,
        ["group", "config", "rep", "case", "key", "value", "path", "n"],
    )
    summary = aggregate(rows)
    summary_path = out_dir / "bench_summary.csv"
    write_csv(
        summary_path,
        summary,
        ["group", "config", "case", "key", "path", "n", "median", "iqr", "cv", "unstable", "samples"],
    )
    (out_dir / "bench_summary.json").write_text(
        json.dumps(summary, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(f"\n原始指标：{raw_path}")
    print(f"跨冷启动汇总：{summary_path}")

    unstable = [e for e in summary if e["unstable"]]
    if unstable:
        print(f"⚠️ {len(unstable)} 项指标 CV > 20%，已标记 unstable=1")

    if args.plot:
        for path in plot(summary, out_dir):
            print(f"图表：{path}")
    print(f"总耗时 {time.time() - started:.1f}s")
    return 0


if __name__ == "__main__":
    sys.exit(main())
