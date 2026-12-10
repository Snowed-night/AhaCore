"""AhaCore Lab 1 的 100 分制自动评分脚本。

双轨模式：

* **OJ 模式**（``--oj --baseline-json <path>``）：学生提交的内核仅以默认配置
  编译两次（Phase 1 无日志、Phase 2 ``LOG=DEBUG``），**绝不在学生代码上切
  ``COW_MODE=eager`` 或 ``SCHED_ALGO=rr/stride``**；``P1`` / ``P3`` / ``P4``
  所需的基线对照数据来自同物理机预编译官方只读基线二进制生成的
  ``baseline_metrics.json``。
* **本地 / 团队完整模式**：与 OJ 模式相同的两次构建，但允许
  ``--local-baselines`` 在本机现场编译官方基线。

输出 ``reports/grade.json``：显式分离 ``auto_score``（机评满分 95）与
``report_score``（实验报告满分 5）。
"""

import argparse
import json
import os
import platform
import re
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

import gradelib  # noqa: E402
from gradelib import Item, Report, parse_output, print_summary  # noqa: E402
from qemu import build_kernel, run_app  # noqa: E402

ROOT = Path(__file__).resolve().parents[1]
REPORT_PATH = ROOT / "reports" / "grade.json"

PHASE1_APPS = [
    "ch5b_usertest",
    "ch5b_utbase_perf",
    "ch5b_cow_probe",
    "ch5b_cow_suite",
    "ch5b_mlfq_probe",
    "ch5b_mlfq_stage1",
    "ch5b_lab1_perf",
]
PHASE2_APPS = ["ch5b_mlfq_probe", "ch5b_mlfq_stage2", "ch5b_mlfq_stage3"]

PHASE1_TIMEOUT = {
    "ch5b_usertest": 90,
    "ch5b_utbase_perf": 120,
    "ch5b_cow_probe": 60,
    "ch5b_cow_suite": 120,
    "ch5b_mlfq_probe": 60,
    "ch5b_mlfq_stage1": 120,
    "ch5b_lab1_perf": 300,
}
PHASE2_TIMEOUT = {
    "ch5b_mlfq_probe": 60,
    "ch5b_mlfq_stage2": 120,
    "ch5b_mlfq_stage3": 120,
}


class Context:
    """一次评分运行的共享上下文。"""

    def __init__(self, baseline=None):
        self.parsed = {}
        self.raw = {}
        self.meta = {}
        self.baseline = baseline or {}
        self.phase_panicked = {"phase1": False, "phase2": False}
        self.duration = {}

    def get(self, app, phase):
        return self.parsed.get((app, phase))

    def raw_text(self, app, phase):
        return self.raw.get((app, phase), "")


# ---------------------------------------------------------------------------
# 条目定义（23 项，合计机评 95 分 + 报告 5 分）
# ---------------------------------------------------------------------------
ITEM_SPECS = [
    ("USERTEST", "基线前向兼容回归 ch5b_usertest", 10, "ch5b_usertest", "phase1"),
    ("UTBASE_PERF.U1", "exec() 后用户堆边界重置", 2, "ch5b_utbase_perf", "phase1"),
    ("UTBASE_PERF.U2", "mmap/munmap 正确性与微基准", 2, "ch5b_utbase_perf", "phase1"),
    ("UTBASE_PERF.U3", "10MHz 时钟校准与跨页写回", 2, "ch5b_utbase_perf", "phase1"),
    ("UTBASE_PERF.U4", "getpid/yield 基础延迟", 2, "ch5b_utbase_perf", "phase1"),
    ("UTBASE_PERF.U5", "spawn/exec 非法指针安全", 2, "ch5b_utbase_perf", "phase1"),
    ("COW_SUITE.C1A", "物理帧共享证明（1024 页 fork）", 3, "ch5b_cow_suite", "phase1"),
    ("COW_SUITE.C1B", "多子进程只读 fork 不耗尽内存", 3, "ch5b_cow_suite", "phase1"),
    ("COW_SUITE.C2A", "写时分离与三代隔离", 3, "ch5b_cow_suite", "phase1"),
    ("COW_SUITE.C2B", "跨页内核写回不污染共享页", 3, "ch5b_cow_suite", "phase1"),
    ("COW_SUITE.C3A", "唯一持有者原地复用（子先退）", 2, "ch5b_cow_suite", "phase1"),
    ("COW_SUITE.C3B", "唯一持有者原地复用（子已写）", 2, "ch5b_cow_suite", "phase1"),
    ("COW_SUITE.C4A", "只读页与代码段写保护", 2, "ch5b_cow_suite", "phase1"),
    ("COW_SUITE.C4B", "munmap 引用释放与帧归还", 2, "ch5b_cow_suite", "phase1"),
    ("MLFQ_STAGE1.S1A", "三子进程同级 Q0 严格 FIFO 轮转", 5, "ch5b_mlfq_stage1", "phase1"),
    ("MLFQ_STAGE1.S1B", "新进程入 Q0 队尾与防重复入队", 3, "ch5b_mlfq_stage1", "phase1"),
    ("MLFQ_STAGE1.S1C", "兼容原 ch5b_mlfq_probe 次序", 2, "ch5b_mlfq_probe", "phase1"),
    ("MLFQ_STAGE2.2A", "逐级降级与 10/20/40ms 时间片", 10, "ch5b_mlfq_stage2", "phase2"),
    ("MLFQ_STAGE2.2B", "频繁 yield 分段累计配额", 10, "ch5b_mlfq_stage2", "phase2"),
    ("MLFQ_STAGE3.3A", "抢占回队首与保留余额", 10, "ch5b_mlfq_stage3", "phase2"),
    ("MLFQ_STAGE3.3B", "200ms 周期提升与防饥饿", 10, "ch5b_mlfq_stage3", "phase2"),
    ("LAB1_PERF.P0", "性能套件全场景完整性", 1, "ch5b_lab1_perf", "phase1"),
    ("LAB1_PERF.P1", "模块 A1 COW 帧节省收益", 1, "ch5b_lab1_perf", "phase1"),
    ("LAB1_PERF.P2", "模块 A2 Copy/Reuse 指令数", 1, "ch5b_lab1_perf", "phase1"),
    ("LAB1_PERF.P3", "模块 B1 混合负载收益", 1, "ch5b_lab1_perf", "phase1"),
    ("LAB1_PERF.P4", "模块 B3 O(1) 选队复杂度", 1, "ch5b_lab1_perf", "phase1"),
]

REPORT_ITEM = ("REPORT", "实验报告 reports/lab1.md", 5, None, None)


def _fail(item, reason):
    item.status = "FAIL"
    item.score = 0
    item.reason = reason
    return item


def _pass(item, metrics=None):
    item.status = "PASS"
    item.score = item.max_score
    item.reason = ""
    if metrics:
        item.metrics.update(metrics)
    return item


def check_usertest(item, ctx):
    parsed = ctx.get("ch5b_usertest", "phase1")
    if parsed is None:
        return _fail(item, "no_output")
    if ctx.phase_panicked["phase1"]:
        return _fail(item, "kernel_panic")
    if "Basic usertests passed!" not in parsed.raw:
        return _fail(item, "usertests_not_passed")
    base = ctx.get("ch5b_utbase_perf", "phase1")
    if base is None or "USERTEST" in base.fails:
        return _fail(item, "set_priority_semantics")
    return _pass(item)


def check_subitem(item, ctx, app, phase, key):
    parsed = ctx.get(app, phase)
    if parsed is None:
        return _fail(item, "no_output")
    if ctx.phase_panicked[phase]:
        return _fail(item, "kernel_panic")
    if key in parsed.fails:
        return _fail(item, parsed.fails[key]["reason"])
    if key not in parsed.passes:
        return _fail(item, "not_reported")
    return _pass(item, parsed.passes[key])


def check_s1a(item, ctx):
    base = check_subitem(item, ctx, "ch5b_mlfq_stage1", "phase1", "MLFQ_STAGE1.S1A")
    if base.status != "PASS":
        return base
    parsed = ctx.get("ch5b_mlfq_stage1", "phase1")
    order = re.findall(r"\[TRACE\] S1A id=([ABC]) r=(\d)", parsed.raw)
    expected = ["A", "B", "C"] * 4
    actual = [label for label, _ in order]
    if actual != expected:
        return _fail(item, f"rotation_order={actual}")
    rounds = [int(round) for _, round in order]
    # 轮转序列是 A0,B0,C0,A1,B1,C1,... 因此轮次序列为 [0,0,0,1,1,1,2,2,2,3,3,3]
    if rounds != [0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 3]:
        return _fail(item, "round_sequence")
    item.metrics["rotation"] = "".join(actual)
    return item


def check_s1c(item, ctx):
    parsed = ctx.get("ch5b_mlfq_probe", "phase1")
    if parsed is None:
        return _fail(item, "no_output")
    if ctx.phase_panicked["phase1"]:
        return _fail(item, "kernel_panic")
    children = re.search(r"MLFQ_TEST CHILDREN first=(\d+) second=(\d+)", parsed.raw)
    if not children:
        return _fail(item, "missing_children_record")
    first, second = children.groups()
    started = re.findall(r"MLFQ_TEST RUN pid=(\d+)", parsed.raw)
    if started != [first, second]:
        return _fail(item, f"run_order={started}")
    if "MLFQ_TEST PASS" not in parsed.raw:
        return _fail(item, "probe_not_passed")
    item.metrics["first"] = int(first)
    item.metrics["second"] = int(second)
    return _pass(item)


SEG_RE = re.compile(r"\[TRACE\] 2A pid=(\d+)((?: seg\d+=\d+)+)")
SEGK_RE = re.compile(r"seg(\d+)=(\d+)")


def check_2a(item, ctx):
    base = check_subitem(item, ctx, "ch5b_mlfq_stage2", "phase2", "MLFQ_STAGE2.2A")
    if base.status != "PASS":
        return base
    parsed = ctx.get("ch5b_mlfq_stage2", "phase2")
    # 机制判据：Q0/Q1 配额 10/20ms → seg0 ≥7ms、seg1 ≥15ms（Q2 可能被截断）。
    # "每 tick 切换"的假 MLFQ 三段都 ≈10ms，必在 seg1 被击穿；不设上界。
    FLOORS = (7_000, 15_000)
    matched = 0
    for pid, blob in SEG_RE.findall(parsed.raw):
        segments = {int(k): int(v) for k, v in SEGK_RE.findall(blob)}
        if len(segments) < 2:
            return _fail(item, f"pid={pid} segments={len(segments)}")
        for index, value in segments.items():
            if index < len(FLOORS) and value < FLOORS[index]:
                return _fail(item, f"pid={pid} seg{index}={value}")
    matched += 1
    if matched == 0:
        return _fail(item, "no_segment_trace")
    demotions = re.findall(r"\[mlfq\] demote pid=(\d+) from=(\d+) to=(\d+)", parsed.raw)
    pairs = {(int(f), int(t)) for _, f, t in demotions}
    if (0, 1) not in pairs or (1, 2) not in pairs:
        return _fail(item, "missing_demote_log")
    if any(f == "2" for _, f, _ in demotions):
        return _fail(item, "demote_from_q2")
    item.metrics["tasks"] = matched
    return item


def check_2b(item, ctx):
    base = check_subitem(item, ctx, "ch5b_mlfq_stage2", "phase2", "MLFQ_STAGE2.2B")
    if base.status != "PASS":
        return base
    parsed = ctx.get("ch5b_mlfq_stage2", "phase2")
    demotions = re.findall(r"\[mlfq\] demote pid=(\d+) from=(\d+) to=(\d+)", parsed.raw)
    pairs = {(int(f), int(t)) for _, f, t in demotions}
    if (0, 1) not in pairs or (1, 2) not in pairs:
        return _fail(item, "missing_demote_log")
    cum = re.search(r"\[TRACE\] 2B cum_q0=(\d+) cum_q0_q1=(\d+)", parsed.raw)
    if not cum:
        return _fail(item, "no_cum_trace")
    q0, q01 = int(cum.group(1)), int(cum.group(2))
    # 机制判据：降级必须发生在"累计 CPU 时间刚越过配额"的那一轮，
    # 允许最多 3 轮的结算粒度（TCG 下每轮 charge 约 3.0～3.1ms）。
    if not 10_000 <= q0 <= 25_000:
        return _fail(item, f"cum_q0={q0}")
    if not 30_000 <= q01 <= 50_000:
        return _fail(item, f"cum_q0_q1={q01}")
    item.metrics["cum_q0"] = q0
    item.metrics["cum_q0_q1"] = q01
    return item


def check_3a(item, ctx):
    base = check_subitem(item, ctx, "ch5b_mlfq_stage3", "phase2", "MLFQ_STAGE3.3A")
    if base.status != "PASS":
        return base
    parsed = ctx.get("ch5b_mlfq_stage3", "phase2")
    preempts = re.findall(
        r"\[mlfq\] preempt pid=(\d+) level=([12]) remaining_us=(\d+)", parsed.raw
    )
    if not preempts:
        return _fail(item, "no_preempt_log")
    # 抢占时刻的余额取决于 A 进入 Q1 时相对 10ms 时钟检查点的相位
    # （Q1 配额 20ms，检查点可能落在进入后 1～10ms 的任意位置），
    # 因此窗口放宽到 [4ms, 20ms]；余额是否被错误重置由测例自测（退出码 39）判定。
    ok = any(
        level == "1" and 4_000 <= int(remaining) <= 20_000
        for _, level, remaining in preempts
    )
    if not ok:
        return _fail(item, f"preempt_remaining={preempts}")
    item.metrics["preempt"] = [
        {"pid": int(pid), "level": int(level), "remaining_us": int(remaining)}
        for pid, level, remaining in preempts
    ]
    return item


def check_3b(item, ctx):
    base = check_subitem(item, ctx, "ch5b_mlfq_stage3", "phase2", "MLFQ_STAGE3.3B")
    if base.status != "PASS":
        return base
    parsed = ctx.get("ch5b_mlfq_stage3", "phase2")
    if not re.search(r"\[mlfq\] boost pid=\d+ from=[12]", parsed.raw):
        return _fail(item, "no_boost_log")
    return item


def check_p0(item, ctx):
    parsed = ctx.get("ch5b_lab1_perf", "phase1")
    if parsed is None:
        return _fail(item, "no_output")
    if ctx.phase_panicked["phase1"]:
        return _fail(item, "kernel_panic")
    required = {
        "perf.a1": ["avg_us", "p99_us", "alloc_frames", "peak_new_frames"],
        "perf.a2": ["net_mean_instret", "kernel_avg_instret", "copy_cnt", "reuse_cnt"],
        "perf.a3": ["mmap16_us", "sbrk16_us", "getpid_ns", "yield_us"],
        "perf.b1": ["short_resp_us", "short_tat_us", "med_tat_us", "long_tat_us", "ctx_switch_cnt"],
        "perf.b2": ["long_max_wait_us", "long_starved", "long_boost_cnt"],
        "perf.b3": ["n", "avg_instret", "avg_cycles"],
        "perf.b4": ["avg_overrun_us", "max_overrun_us", "timer_irq_cnt"],
    }
    for case, fields in required.items():
        entries = parsed.metric_all(case)
        if not entries:
            return _fail(item, f"missing_case={case}")
        for entry in entries:
            for field in fields:
                if field not in entry:
                    return _fail(item, f"{case}.{field}_missing")
                value = entry[field]
                if isinstance(value, (int, float)) and value < 0:
                    return _fail(item, f"{case}.{field}_negative")
    return _pass(item, {"cases": sorted(required)})


def _baseline_metric(ctx, name, case, **match):
    data = ctx.baseline.get("baselines", {}).get(name)
    if not data:
        return None
    for entry in data.get("metrics", []):
        if entry.get("case") != case:
            continue
        if all(entry.get(key) == value for key, value in match.items()):
            return entry
    return None


def check_p1(item, ctx):
    parsed = ctx.get("ch5b_lab1_perf", "phase1")
    if parsed is None:
        return _fail(item, "no_output")
    cow = parsed.metric("perf.a1", path="cow_fork_exec", n=1024)
    if cow is None:
        return _fail(item, "no_cow_a1_1024")
    base = _baseline_metric(ctx, "eager_stride", "perf.a1", path="eager_fork_exec", n=1024)
    if base is None:
        base = _baseline_metric(ctx, "eager_rr", "perf.a1", path="eager_fork_exec", n=1024)
    if base is None:
        return _fail(item, "baseline_missing")
    item.metrics.update(
        {
            "cow_peak_new_frames": cow["peak_new_frames"],
            "baseline_peak_new_frames": base["peak_new_frames"],
            "cow_alloc_frames": cow["alloc_frames"],
            "baseline_alloc_frames": base["alloc_frames"],
            "cow_avg_us": cow["avg_us"],
            "baseline_avg_us": base["avg_us"],
        }
    )
    if not cow["peak_new_frames"] < 0.25 * base["peak_new_frames"]:
        return _fail(item, "peak_frames_not_saved")
    if not cow["alloc_frames"] < 0.25 * base["alloc_frames"]:
        return _fail(item, "alloc_frames_not_saved")
    if base["avg_us"]:
        item.metrics["speedup"] = round(base["avg_us"] / max(cow["avg_us"], 1), 3)
    return _pass(item)


def check_p2(item, ctx):
    parsed = ctx.get("ch5b_lab1_perf", "phase1")
    if parsed is None:
        return _fail(item, "no_output")
    copy = parsed.metric("perf.a2", path="copy")
    reuse = parsed.metric("perf.a2", path="reuse")
    if copy is None or reuse is None:
        return _fail(item, "no_a2_metrics")
    item.metrics.update(
        {
            "copy_net_instret": copy["net_mean_instret"],
            "reuse_net_instret": reuse["net_mean_instret"],
            "copy_kernel_avg_instret": copy["kernel_avg_instret"],
            "reuse_kernel_avg_instret": reuse["kernel_avg_instret"],
            "copy_cnt": copy["copy_cnt"],
            "reuse_cnt": reuse["reuse_cnt"],
            "copy_net_cycles": copy["net_mean_cycles"],
            "reuse_net_cycles": reuse["net_mean_cycles"],
        }
    )
    # Copy 路径允许子进程自身的栈/控制台页产生极少量原地复用（<= 2）
    if copy["copy_cnt"] != 256 or copy["reuse_cnt"] > 2:
        return _fail(item, f"copy_cnt={copy['copy_cnt']} reuse={copy['reuse_cnt']}")
    if reuse["reuse_cnt"] != 256 or reuse["copy_cnt"] != 0:
        return _fail(item, f"reuse_cnt={reuse['reuse_cnt']}")
    if not copy["net_mean_instret"] > reuse["net_mean_instret"]:
        return _fail(item, "copy_not_slower_than_reuse")
    if not copy["kernel_avg_instret"] > reuse["kernel_avg_instret"]:
        return _fail(item, "kernel_copy_not_slower_than_reuse")
    return _pass(item)


def check_p3(item, ctx):
    parsed = ctx.get("ch5b_lab1_perf", "phase1")
    if parsed is None:
        return _fail(item, "no_output")
    mlfq = parsed.metric("perf.b1")
    if mlfq is None:
        return _fail(item, "no_b1_metrics")
    base = _baseline_metric(ctx, "eager_rr", "perf.b1")
    if base is None:
        return _fail(item, "baseline_missing")
    item.metrics.update(
        {
            "mlfq_ctx_switch_cnt": mlfq["ctx_switch_cnt"],
            "baseline_ctx_switch_cnt": base["ctx_switch_cnt"],
            "mlfq_short_resp_us": mlfq["short_resp_us"],
            "baseline_short_resp_us": base["short_resp_us"],
            "mlfq_throughput_tps": mlfq.get("throughput_tps"),
            "mlfq_short_tat_us": mlfq["short_tat_us"],
        }
    )
    if not mlfq["ctx_switch_cnt"] < base["ctx_switch_cnt"]:
        return _fail(item, "ctx_switch_not_reduced")
    if not mlfq["short_resp_us"] <= 1.25 * base["short_resp_us"]:
        return _fail(item, "short_resp_not_improved")
    return _pass(item)


def check_p4(item, ctx):
    parsed = ctx.get("ch5b_lab1_perf", "phase1")
    if parsed is None:
        return _fail(item, "no_output")
    mlfq_200 = parsed.metric("perf.b3", n=200)
    mlfq_1 = parsed.metric("perf.b3", n=1)
    if mlfq_200 is None or mlfq_1 is None:
        return _fail(item, "no_b3_metrics")
    base_200 = _baseline_metric(ctx, "eager_stride", "perf.b3", n=200)
    if base_200 is None:
        return _fail(item, "baseline_missing")
    ratio = mlfq_200["avg_instret"] / max(mlfq_1["avg_instret"], 1)
    item.metrics.update(
        {
            "mlfq_avg_instret_n1": mlfq_1["avg_instret"],
            "mlfq_avg_instret_n200": mlfq_200["avg_instret"],
            "baseline_avg_instret_n200": base_200["avg_instret"],
            "scale_ratio_200_1": round(ratio, 4),
        }
    )
    if not ratio <= 1.5:
        return _fail(item, f"not_o1_ratio={ratio:.3f}")
    if not base_200["avg_instret"] > mlfq_200["avg_instret"]:
        return _fail(item, "stride_not_slower_at_n200")
    return _pass(item)


CHECKERS = {
    "USERTEST": check_usertest,
    "MLFQ_STAGE1.S1A": check_s1a,
    "MLFQ_STAGE1.S1C": check_s1c,
    "MLFQ_STAGE2.2A": check_2a,
    "MLFQ_STAGE2.2B": check_2b,
    "MLFQ_STAGE3.3A": check_3a,
    "MLFQ_STAGE3.3B": check_3b,
    "LAB1_PERF.P0": check_p0,
    "LAB1_PERF.P1": check_p1,
    "LAB1_PERF.P2": check_p2,
    "LAB1_PERF.P3": check_p3,
    "LAB1_PERF.P4": check_p4,
}


def evaluate(item_id, ctx):
    """按条目 ID 分派检查器。"""
    spec = next(spec for spec in ITEM_SPECS if spec[0] == item_id)
    _, name, max_score, app, phase = spec
    item = Item(id=item_id, name=name, max_score=max_score)
    checker = CHECKERS.get(item_id)
    if checker is not None:
        return checker(item, ctx)
    key = item_id
    return check_subitem(item, ctx, app, phase, key)


# ---------------------------------------------------------------------------
# 运行
# ---------------------------------------------------------------------------
def run_phase(ctx, phase, apps, timeouts, base, build_env, retries):
    """构建一次内核并逐个冷启动运行测例。"""
    print(f"\n### {phase}: 编译内核（{build_env or '默认配置'}）")
    build_kernel(base, build_env)
    for app in apps:
        started = time.time()
        output, meta = run_app(
            app,
            base=base,
            timeout=timeouts.get(app),
            retries=retries,
        )
        parsed = parse_output(output)
        ctx.raw[(app, phase)] = output
        ctx.parsed[(app, phase)] = parsed
        ctx.meta[(app, phase)] = meta
        ctx.duration[(app, phase)] = time.time() - started
        if parsed.panicked:
            ctx.phase_panicked[phase] = True
        marker = "OK " if not parsed.fails and not parsed.panicked else "ERR"
        print(
            f"  [{marker}] {app:<20} {ctx.duration[(app, phase)]:6.1f}s "
            f"pass={len(parsed.passes)} fail={len(parsed.fails)} "
            f"metric={len(parsed.metrics)} retries={meta.get('retries', 0)}"
        )
        for key, entry in parsed.fails.items():
            print(f"        FAIL {key} reason={entry['reason']}")


def collect_boards(ctx):
    """把指标拆成确定性机制指标与时间指标两组榜单字段。"""
    parsed = ctx.get("ch5b_lab1_perf", "phase1")
    mechanism = {}
    timing = {}
    if parsed is None:
        return mechanism, timing
    for entry in parsed.metrics:
        case = entry["case"]
        for key, value in entry.items():
            if key == "case":
                continue
            if key in {
                "alloc_frames",
                "peak_new_frames",
                "copy_cnt",
                "reuse_cnt",
                "ctx_switch_cnt",
                "avg_instret",
                "total_instret",
                "kernel_avg_instret",
                "net_mean_instret",
                "p99_instret",
                "timer_irq_cnt",
                "long_boost_cnt",
                "long_starved",
                "boost_us",
                "timer_hz",
                "n",
                "iters",
                "algo",
                "cow_mode",
                "rep",
            }:
                mechanism.setdefault(case, {})[key] = value
            else:
                timing.setdefault(case, {})[key] = value
    return mechanism, timing


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--oj", action="store_true", help="OJ 评测模式")
    parser.add_argument("--baseline-json", help="官方预编译基线指标 JSON")
    parser.add_argument("--local-baselines", action="store_true", help="现场编译官方基线")
    parser.add_argument("--base", type=int, default=2)
    parser.add_argument("--retries", type=int, default=3)
    parser.add_argument("--output", default=str(REPORT_PATH))
    parser.add_argument("--only", help="只评指定条目（逗号分隔）")
    parser.add_argument("--report-score", type=int, default=None)
    args = parser.parse_args()

    baseline = {}
    if args.baseline_json:
        baseline = json.loads(Path(args.baseline_json).read_text(encoding="utf-8"))
    elif args.local_baselines:
        import build_baselines

        baseline = build_baselines.build_and_measure(base=args.base)
    elif args.oj:
        # OJ 模式必须"一条命令可用"：优先读取镜像内置基线，其次读构建期产物；
        # 都没有时退化为现场编译（结果等价，只是更慢），绝不静默丢分。
        candidates = [
            os.environ.get("OJ_BASELINE_JSON"),
            "/opt/oj/base/baseline_metrics.json",
            str(ROOT / "reports" / "bench" / "baselines" / "baseline_metrics.json"),
        ]
        for candidate in candidates:
            if candidate and Path(candidate).is_file():
                baseline = json.loads(Path(candidate).read_text(encoding="utf-8"))
                print(f"[oj] 使用预置基线指标：{candidate}")
                break
        if not baseline:
            print("[oj] 未找到预置基线指标，改为现场编译官方基线（更慢，结果等价）")
            import build_baselines

            baseline = build_baselines.build_and_measure(base=args.base)

    ctx = Context(baseline=baseline)

    # Phase 1：无日志；Phase 2：LOG=DEBUG。两轮都只编译学生默认配置。
    run_phase(ctx, "phase1", PHASE1_APPS, PHASE1_TIMEOUT, args.base, None, args.retries)
    run_phase(
        ctx,
        "phase2",
        PHASE2_APPS,
        PHASE2_TIMEOUT,
        args.base,
        {"LOG": "DEBUG"},
        args.retries,
    )

    report = Report()
    only = set(filter(None, (args.only or "").split(",")))
    for spec in ITEM_SPECS:
        item_id = spec[0]
        if only and item_id not in only:
            continue
        item = evaluate(item_id, ctx)
        app, phase = spec[3], spec[4]
        item.duration_s = ctx.duration.get((app, phase), 0.0)
        report.add(item)

    report_item = Item(id=REPORT_ITEM[0], name=REPORT_ITEM[1], max_score=REPORT_ITEM[2])
    report_path = ROOT / "reports" / "lab1.md"
    if report_path.is_file():
        report_item.status = "PASS"
        report_item.score = report_item.max_score
    else:
        report_item.status = "SKIP"
        report_item.reason = "reports/lab1.md 不存在（OJ 机评无报告）"
    report.add(report_item)
    report.report_score = (
        args.report_score if args.report_score is not None else report_item.score
    )

    mechanism, timing = collect_boards(ctx)
    report.extra["mechanism_metrics"] = mechanism
    report.extra["time_metrics"] = timing
    report.extra["performance_board"] = {
        "p1_speedup": next(
            (i.metrics.get("speedup") for i in report.items if i.id == "LAB1_PERF.P1"), None
        ),
        "p2_copy_vs_reuse": next(
            (
                {
                    "copy_net_instret": i.metrics.get("copy_net_instret"),
                    "reuse_net_instret": i.metrics.get("reuse_net_instret"),
                }
                for i in report.items
                if i.id == "LAB1_PERF.P2"
            ),
            None,
        ),
        "p3_switch_ratio": next(
            (
                round(
                    i.metrics["mlfq_ctx_switch_cnt"]
                    / max(i.metrics["baseline_ctx_switch_cnt"], 1),
                    4,
                )
                for i in report.items
                if i.id == "LAB1_PERF.P3" and i.metrics
            ),
            None,
        ),
        "p4_scale_ratio": next(
            (i.metrics.get("scale_ratio_200_1") for i in report.items if i.id == "LAB1_PERF.P4"),
            None,
        ),
    }

    meta = {
        "mode": "oj" if args.oj else "local",
        "git_commit": gradelib.git_commit(),
        "git_dirty": gradelib.git_dirty(),
        "host": platform.node(),
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "baseline_json": args.baseline_json,
    }
    path = report.write(args.output, meta)
    print_summary(report)
    print(f"\n结构化评分明细已导出：{path}")
    return 0 if report.auto_score == report.auto_max else 1


if __name__ == "__main__":
    sys.exit(main())
