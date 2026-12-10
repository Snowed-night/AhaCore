"""AhaCore Lab 1 通用评分库。

提供：

* 串口机器解析协议（``[PASS]`` / ``[FAIL]`` / ``[METRIC]`` / ``[SKIP]`` /
  ``[RETRY]`` / ``[INPUT]`` / ``[TRACE]``）的正则解析；
* ``@test`` 装饰器登记评分条目；
* 结构化 ``reports/grade.json`` 导出与彩色终端汇总。
"""

import json
import os
import re
import statistics
import subprocess
import time
from dataclasses import dataclass, field
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]

PASS_RE = re.compile(
    r"^\[PASS\] (?P<suite>[A-Z0-9_]+)(?:\.(?P<sub>[A-Z0-9_]+))?(?: (?P<kv>.*))?$"
)
FAIL_RE = re.compile(
    r"^\[FAIL\] (?P<suite>[A-Z0-9_]+)(?:\.(?P<sub>[A-Z0-9_]+))? reason=(?P<reason>\S+)(?: (?P<kv>.*))?$"
)
METRIC_RE = re.compile(
    r"^\[METRIC\] case=(?P<case>[a-z0-9_.]+)(?P<kv>(?: [a-z0-9_]+=[^\s]+)+)$"
)
SKIP_RE = re.compile(
    r"^\[SKIP\] (?P<suite>[A-Z0-9_]+)(?:\.(?P<sub>[A-Z0-9_]+))? reason=(?P<reason>\S+)(?: (?P<kv>.*))?$"
)
RETRY_RE = re.compile(
    r"^\[RETRY\] (?P<suite>[A-Z0-9_]+)\.(?P<sub>[A-Z0-9_]+)? reason=(?P<reason>\S+)(?: (?P<kv>.*))?$"
)
TRACE_RE = re.compile(r"^\[TRACE\] (?P<kv>.*)$")
KV_RE = re.compile(r"([a-z0-9_]+)=([^\s]+)")

PANIC_RE = re.compile(r"panicked at", re.IGNORECASE)


def parse_kv(text):
    """把 ``k=v k=v`` 解析为字典（数值自动转 int/float）。"""
    result = {}
    for key, value in KV_RE.findall(text or ""):
        result[key] = _coerce(value)
    return result


def _coerce(value):
    try:
        return int(value)
    except ValueError:
        pass
    try:
        return float(value)
    except ValueError:
        return value


@dataclass
class Parsed:
    """一次 QEMU 串口输出的结构化解析结果。"""

    passes: dict = field(default_factory=dict)
    fails: dict = field(default_factory=dict)
    skips: dict = field(default_factory=dict)
    retries: list = field(default_factory=list)
    metrics: list = field(default_factory=list)
    traces: list = field(default_factory=list)
    panicked: bool = False
    raw: str = ""

    def passed(self, item_id):
        return item_id in self.passes and item_id not in self.fails

    def reason(self, item_id):
        entry = self.fails.get(item_id)
        return entry["reason"] if entry else None

    def metric(self, case, **match):
        """返回第一条满足条件的 ``[METRIC]`` 行（字典）。"""
        for entry in self.metrics:
            if entry["case"] != case:
                continue
            if all(entry.get(key) == value for key, value in match.items()):
                return entry
        return None

    def metric_all(self, case, **match):
        return [
            entry
            for entry in self.metrics
            if entry["case"] == case
            and all(entry.get(key) == value for key, value in match.items())
        ]


def parse_output(text):
    """解析一次 QEMU 串口输出。"""
    parsed = Parsed(raw=text, panicked=bool(PANIC_RE.search(text)))
    for line in text.splitlines():
        line = line.strip()
        if not line:
            continue
        match = PASS_RE.match(line)
        if match:
            item = match.group("sub")
            key = f"{match.group('suite')}.{item}" if item else match.group("suite")
            parsed.passes[key] = parse_kv(match.group("kv"))
            continue
        match = FAIL_RE.match(line)
        if match:
            item = match.group("sub")
            key = f"{match.group('suite')}.{item}" if item else match.group("suite")
            parsed.fails[key] = {
                "reason": match.group("reason"),
                "kv": parse_kv(match.group("kv")),
            }
            continue
        match = METRIC_RE.match(line)
        if match:
            entry = {"case": match.group("case")}
            entry.update(parse_kv(match.group("kv")))
            parsed.metrics.append(entry)
            continue
        match = SKIP_RE.match(line)
        if match:
            item = match.group("sub")
            key = f"{match.group('suite')}.{item}" if item else match.group("suite")
            parsed.skips[key] = match.group("reason")
            continue
        match = RETRY_RE.match(line)
        if match:
            parsed.retries.append(
                {
                    "suite": match.group("suite"),
                    "sub": match.group("sub"),
                    "reason": match.group("reason"),
                }
            )
            continue
        match = TRACE_RE.match(line)
        if match:
            parsed.traces.append(match.group("kv"))
    return parsed


@dataclass
class Item:
    """一个评分条目。"""

    id: str
    name: str
    max_score: int
    status: str = "FAIL"
    score: int = 0
    reason: str = ""
    duration_s: float = 0.0
    metrics: dict = field(default_factory=dict)

    def to_json(self):
        return {
            "id": self.id,
            "name": self.name,
            "score": self.score,
            "max_score": self.max_score,
            "status": self.status,
            "reason": self.reason,
            "duration_s": round(self.duration_s, 3),
            "metrics": self.metrics,
        }


class Report:
    """评分报告：分离机评 95 分与报告 5 分。"""

    def __init__(self, auto_max=95, report_max=5):
        self.items = []
        self.auto_max = auto_max
        self.report_max = report_max
        self.report_score = None
        self.extra = {}

    def add(self, item):
        self.items.append(item)
        return item

    @property
    def auto_score(self):
        """机评得分：不含实验报告条目（报告由人工/规则单独评）。"""
        return sum(item.score for item in self.items if item.id != "REPORT")

    @property
    def total_score(self):
        return self.auto_score + (self.report_score or 0)

    def to_json(self, meta=None):
        payload = {
            "auto_score": self.auto_score,
            "auto_max": self.auto_max,
            "report_score": self.report_score,
            "report_max": self.report_max,
            "total_score": self.total_score,
            "items": [item.to_json() for item in self.items],
        }
        if meta:
            payload.update(meta)
        payload.update(self.extra)
        return payload

    def write(self, path, meta=None):
        path = Path(path)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(
            json.dumps(self.to_json(meta), ensure_ascii=False, indent=2) + "\n",
            encoding="utf-8",
        )
        return path


GREEN = "\033[32m"
RED = "\033[31m"
YELLOW = "\033[33m"
RESET = "\033[0m"


def colored(text, color):
    if os.environ.get("NO_COLOR"):
        return text
    return f"{color}{text}{RESET}"


def print_summary(report):
    """打印彩色逐项汇总。"""
    print()
    print("=" * 78)
    for item in report.items:
        mark = "OK" if item.status == "PASS" else ("SKIP" if item.status == "SKIP" else "FAIL")
        color = GREEN if item.status == "PASS" else (YELLOW if item.status == "SKIP" else RED)
        line = f"[{mark:>4}] {item.id:<24} {item.score:>3}/{item.max_score:<3} {item.name}"
        if item.reason:
            line += f"  ({item.reason})"
        print(colored(line, color))
    print("-" * 78)
    print(
        f"机评得分：{report.auto_score}/{report.auto_max}"
        f"    报告得分：{report.report_score if report.report_score is not None else 'N/A'}"
        f"/{report.report_max}"
        f"    总分：{report.total_score}"
    )
    print("=" * 78)


# ---------------------------------------------------------------------------
# 统计工具
# ---------------------------------------------------------------------------
def quantile(values, q):
    """按 ``k = max(0, ceil(q*n) - 1)`` 取分位数。"""
    if not values:
        return 0
    ordered = sorted(values)
    n = len(ordered)
    k = max(0, -(-int(q * n * 1000) // 1000) - 1)
    return ordered[min(k, n - 1)]


def summarize(values):
    """返回中位数 / IQR / CV，用于跨冷启动汇总。"""
    if not values:
        return {"median": 0, "iqr": 0, "cv": 0.0, "unstable": 0, "n": 0}
    ordered = sorted(values)
    median = statistics.median(ordered)
    q1 = quantile(ordered, 0.25)
    q3 = quantile(ordered, 0.75)
    mean = statistics.fmean(ordered)
    std = statistics.pstdev(ordered) if len(ordered) > 1 else 0.0
    cv = (std / mean) if mean else 0.0
    return {
        "median": median,
        "iqr": q3 - q1,
        "cv": round(cv, 4),
        "unstable": 1 if cv > 0.20 else 0,
        "n": len(ordered),
    }


# ---------------------------------------------------------------------------
# 评分条目登记
# ---------------------------------------------------------------------------
REGISTRY = []


def test(item_id, name, max_score, *, app=None, phase="phase1", timeout=None, order=0):
    """登记一个评分条目。

    被装饰函数签名：``check(parsed, context) -> (status, reason, metrics)``，
    其中 ``status ∈ {"PASS", "FAIL", "SKIP"}``。
    """

    def decorator(func):
        REGISTRY.append(
            {
                "id": item_id,
                "name": name,
                "max_score": max_score,
                "app": app,
                "phase": phase,
                "timeout": timeout,
                "order": order,
                "check": func,
            }
        )
        return func

    return decorator


def git_commit():
    try:
        return (
            subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True)
            .strip()
        )
    except Exception:
        return None


def git_dirty():
    try:
        out = subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT, text=True)
        return bool(out.strip())
    except Exception:
        return None


def now():
    return time.time()
