#!/usr/bin/env python3
"""AhaCore Lab 1 反作弊负向击穿自检。

对内核做**受控的语义破坏**，确认对应测例必然 FAIL —— 用来证明评分不是"能跑
就给分"，而是真的在检查机制。

四个必测项（规格书 6.2）：

====  ==============================================  ==================
编号  破坏方式                                        期望结果
====  ==============================================  ==================
N1    ``COW_MODE=eager``：fork 立即整页复制              ``C1A`` / ``C1B`` FAIL
N2    抢占时把当前任务放回**队尾**而不是队首              ``3A`` FAIL
N3    ``sys_read`` 写回错误内容（破坏写回语义）           ``C2B`` FAIL
N4    主动让出时不做配额结算                             ``2B`` FAIL
====  ==============================================  ==================

用法::

    python3 UTtests/negative_checks.py            # 全部四项
    python3 UTtests/negative_checks.py --only N2  # 单项

脚本会在每个用例结束后恢复源文件；全部结束时重新编译一次，确保工作树回到
可评测状态。
"""

import argparse
import os
import shutil
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, os.path.join(ROOT, "UTtests"))

from qemu import run_app  # noqa: E402

RESET = "\033[0m"
RED = "\033[31m"
GREEN = "\033[32m"


def build(env=None):
    """按默认配置（或指定编译开关）重建内核。"""
    command = ["make", "build", "BASE=2", "UT_TESTS=1"]
    environ = dict(os.environ)
    environ.setdefault("CARGO_NET_OFFLINE", "true")
    if env:
        environ.update(env)
    result = subprocess.run(
        command, cwd=ROOT, env=environ, capture_output=True, text=True
    )
    if result.returncode != 0:
        tail = "\n".join((result.stdout + result.stderr).splitlines()[-25:])
        raise SystemExit(f"构建失败:\n{tail}")
    return environ


def run(app, retries=0, env=None):
    old = {}
    if env:
        for key, value in env.items():
            old[key] = os.environ.get(key)
            os.environ[key] = value
    try:
        output, meta = run_app(app, base=2, retries=retries)
    finally:
        for key, value in old.items():
            if value is None:
                os.environ.pop(key, None)
            else:
                os.environ[key] = value
    return output, meta


def failed_items(output):
    return [
        line.split()[1]
        for line in output.splitlines()
        if line.startswith("[FAIL]") and len(line.split()) > 1
    ]


def passed_items(output):
    return [
        line.split()[1]
        for line in output.splitlines()
        if line.startswith("[PASS]") and len(line.split()) > 1
    ]


class Mutation:
    """对某个源文件做一次可回滚的文本替换。"""

    def __init__(self, path, old, new):
        self.path = os.path.join(ROOT, path)
        self.old = old
        self.new = new
        self.backup = self.path + ".negbak"

    def __enter__(self):
        shutil.copy2(self.path, self.backup)
        with open(self.path, "r", encoding="utf-8") as handle:
            text = handle.read()
        if self.old not in text:
            shutil.move(self.backup, self.path)
            raise SystemExit(f"锚点未命中: {self.path}\n{self.old}")
        with open(self.path, "w", encoding="utf-8") as handle:
            handle.write(text.replace(self.old, self.new, 1))
        return self

    def __exit__(self, *exc):
        shutil.move(self.backup, self.path)
        return False


CASES = []


def case(name, title, expected, app):
    def register(function):
        CASES.append((name, title, expected, app, function))
        return function

    return register


@case("N1", "COW_MODE=eager 立即复制", ["COW_SUITE.C1A", "COW_SUITE.C1B"], "ch5b_cow_suite")
def _n1():
    """无需改源码：编译期开关切到 eager，fork 必须真的整页复制。"""
    build({"COW_MODE": "eager"})
    output, _ = run("ch5b_cow_suite")
    build()  # 立刻恢复默认构建
    return output


@case("N2", "抢占回队尾而非队首", ["MLFQ_STAGE3.3A"], "ch5b_mlfq_stage3")
def _n2():
    mutation = Mutation(
        "os/src/task/mod.rs",
        "task_cx_ptr = Some(requeue_current(true));",
        "task_cx_ptr = Some(requeue_current(false));",
    )
    with mutation:
        build()
        output, _ = run("ch5b_mlfq_stage3", retries=0)
    build()
    return output


@case("N3", "sys_read 写回内容被破坏", ["COW_SUITE.C2B"], "ch5b_cow_suite")
def _n3():
    mutation = Mutation(
        "os/src/syscall/fs.rs",
        "if current_task().unwrap().inner_exclusive_access().memory_set.copy_to_user(buf as usize, &[ch]) {",
        "if current_task().unwrap().inner_exclusive_access().memory_set.copy_to_user(buf as usize, &[b'X']) {",
    )
    with mutation:
        build()
        output, _ = run("ch5b_cow_suite")
    build()
    return output


@case("N4", "主动让出不做配额结算", ["MLFQ_STAGE2.2B"], "ch5b_mlfq_stage2")
def _n4():
    mutation = Mutation(
        "os/src/task/mod.rs",
        "    let exhausted = charge_current(now);",
        "    let exhausted = !matches!(reason, RescheduleReason::Yield) && charge_current(now);",
    )
    with mutation:
        build()
        output, _ = run("ch5b_mlfq_stage2", retries=0)
    build()
    return output


def main():
    parser = argparse.ArgumentParser(description="AhaCore Lab1 反作弊负向击穿自检")
    parser.add_argument("--only", default=None, help="只跑指定编号，如 N2")
    parser.add_argument(
        "--keep",
        action="store_true",
        help="保留最后一次构建产物（默认也会保留，此处仅作语义说明）",
    )
    args = parser.parse_args()

    selected = [item for item in CASES if args.only is None or item[0] == args.only]
    if not selected:
        raise SystemExit(f"未知用例: {args.only}")

    print("=" * 78)
    print("AhaCore Lab1 反作弊负向击穿自检")
    print("=" * 78)

    failures = []
    for name, title, expected, app, function in selected:
        print(f"\n[{name}] {title}  →  期望 {', '.join(expected)} FAIL")
        output = function()
        failed = failed_items(output)
        passed = passed_items(output)
        hit = [item for item in expected if item in failed]
        if len(hit) == len(expected):
            print(f"{GREEN}  ✓ 如期失败: {', '.join(hit)}{RESET}")
            for item in expected:
                for line in output.splitlines():
                    if line.startswith(f"[FAIL] {item}"):
                        print(f"    {line.strip()}")
        else:
            print(f"{RED}  ✗ 未按预期失败 (FAIL={failed}, PASS={passed}){RESET}")
            failures.append((name, expected, failed))

    print("\n" + "=" * 78)
    if failures:
        for name, expected, failed in failures:
            print(f"{RED}[{name}] 期望 {expected} 失败，实际失败项 {failed}{RESET}")
        raise SystemExit(1)
    print(f"{GREEN}全部 {len(selected)} 项负向击穿验证通过：错误实现均被击穿{RESET}")


if __name__ == "__main__":
    main()
