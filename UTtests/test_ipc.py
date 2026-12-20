"""验证 Lab2 原版用例或某个新增阶段。"""

import argparse
from pathlib import Path

from grade_lab2 import LEGACY, grade
from qemu import run_tests


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    selection = parser.add_mutually_exclusive_group()
    selection.add_argument("--legacy-only", action="store_true")
    selection.add_argument("--stage", type=int, choices=[1, 2, 3])
    parser.add_argument("--kernel", type=Path, help="复用已构建的同版内核")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if args.stage is None:
        run_tests(tuple((case.app, case.legacy) for case in LEGACY), chapter=8, kernel=args.kernel)
        return 0
    return grade(argparse.Namespace(only=None, stage=args.stage, kernel=args.kernel, oj=False,
                                    baseline_json=None, output=args.output or Path(f"reports/stage{args.stage}.json"),
                                    submission_commit=None))


if __name__ == "__main__":
    raise SystemExit(main())
