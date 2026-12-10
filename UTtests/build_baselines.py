"""预编译官方只读基线二进制，并在同物理机/同绑核下生成 ``baseline_metrics.json``。

OJ 模式下 ``P1`` / ``P3`` / ``P4`` 所需的对照数据必须来自**同物理机预编译的
官方只读基线二进制**，绝不能在学生提交代码上切 ``COW_MODE=eager`` 或
``SCHED_ALGO=rr/stride`` 重新编译。

用法：

    python3 UTtests/build_baselines.py --out-dir /opt/oj/base
"""

import argparse
import json
import platform
import shutil
import subprocess
import sys
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))

from gradelib import parse_output  # noqa: E402
from qemu import ROOT, build_kernel, run_app  # noqa: E402

KERNEL_BIN = ROOT / "os" / "target" / "riscv64gc-unknown-none-elf" / "release" / "os.bin"

#: 对照组标签 -> 编译期开关组合
BASELINE_CONFIGS = {
    "eager_stride": {"SCHED_ALGO": "stride", "COW_MODE": "eager"},
    "eager_rr": {"SCHED_ALGO": "rr", "COW_MODE": "eager"},
}

PERF_APP = "ch5b_lab1_perf"


def qemu_version():
    try:
        out = subprocess.check_output(
            ["qemu-system-riscv64", "--version"], text=True
        )
        return out.splitlines()[0].strip()
    except Exception:
        return None


def build_baseline(name, env, out_dir, base=2):
    """编译一个基线配置并把 ``os.bin`` 复制为只读基线二进制。"""
    print(f"### 编译基线 {name}: {env}")
    build_kernel(base, env)
    out_dir.mkdir(parents=True, exist_ok=True)
    target = out_dir / f"baseline_{name}.bin"
    shutil.copy2(KERNEL_BIN, target)
    target.chmod(0o444)
    return target


def measure(binary, base=2, reps=1):
    """在给定基线二进制上运行性能套件并返回全部 ``[METRIC]`` 行。"""
    metrics = []
    for rep in range(1, reps + 1):
        output, meta = run_app(
            PERF_APP,
            base=base,
            build=False,
            retries=0,
            kernel=str(binary),
        )
        parsed = parse_output(output)
        if parsed.panicked:
            raise RuntimeError(f"基线 {binary} 运行期间内核 panic")
        for entry in parsed.metrics:
            entry = dict(entry)
            entry["rep"] = rep
            metrics.append(entry)
    return metrics


def build_and_measure(out_dir=None, base=2, reps=1):
    """编译全部基线并返回可直接写入 ``baseline_metrics.json`` 的字典。"""
    out_dir = Path(out_dir or (ROOT / "reports" / "bench" / "baselines"))
    payload = {
        "generated_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "host": platform.node(),
        "qemu_version": qemu_version(),
        "baselines": {},
    }
    for name, env in BASELINE_CONFIGS.items():
        binary = build_baseline(name, env, out_dir, base=base)
        payload["baselines"][name] = {
            "binary": str(binary),
            "env": env,
            "metrics": measure(binary, base=base, reps=reps),
        }
    return payload


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out-dir", default=str(ROOT / "reports" / "bench" / "baselines"))
    parser.add_argument("--json", default=str(ROOT / "reports" / "bench" / "baseline_metrics.json"))
    parser.add_argument("--base", type=int, default=2)
    parser.add_argument("--reps", type=int, default=1)
    args = parser.parse_args()

    payload = build_and_measure(args.out_dir, base=args.base, reps=args.reps)
    path = Path(args.json)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        json.dumps(payload, ensure_ascii=False, indent=2) + "\n", encoding="utf-8"
    )
    print(f"\n基线指标已导出：{path}")
    for name, data in payload["baselines"].items():
        print(f"  {name}: {len(data['metrics'])} 条 [METRIC]，二进制 {data['binary']}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
