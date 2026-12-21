"""Run the course grader or prepare a source-bound submission."""

import argparse
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import NamedTemporaryFile, TemporaryDirectory

from UTtests.score_model import item_weights
from .hints import select, show_hint
from .packer import collect, local_grade, pack
from .renderer import panel
from .workspace import exclusive, prepare

ROOT = Path(__file__).resolve().parents[2]


def save(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(dir=path.parent, delete=False) as file:
        temp = Path(file.name)
    try:
        temp.write_text(json.dumps(data, ensure_ascii=False, indent=2, allow_nan=False) + "\n",
                        encoding="utf-8")
        temp.replace(path)
    finally:
        temp.unlink(missing_ok=True)


def run_grade(lab, args, work):
    local = lab["local"]
    selected = select(lab, args.only) if args.only else list(item_weights(lab))
    full = args.only is None
    with TemporaryDirectory(dir=work.parent, prefix="grade-") as folder:
        output = Path(folder) / "grade.json"
        cmd = [sys.executable, local["script"], "--output", str(output), *local.get("args", [])]
        if not full:
            cmd += ["--only", *([",".join(selected)] if local["only_format"] == "csv" else selected)]
        if not (work / local["baseline_path"]).is_file() and full:
            cmd.extend(local["baseline_required_args"])
        env = dict(os.environ, CARGO_NET_OFFLINE="true", PYTHONDONTWRITEBYTECODE="1")
        env.pop("CARGO_TARGET_DIR", None)
        env.pop("MAKEFLAGS", None)
        env.pop("MFLAGS", None)
        print(f"[评测] 正在构建并运行 {'完整评测' if full else '增量评测'} ({lab['title']})…", flush=True)
        result = subprocess.run(cmd, cwd=work, env=env,
                                stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                                encoding="utf-8", errors="replace")
        if result.returncode not in (0, 1) or not output.is_file():
            tail = "\n".join((result.stdout or "").splitlines()[-35:])
            if tail:
                print("=" * 72, file=sys.stderr)
                print("  【错误日志摘要（末 35 行）】", file=sys.stderr)
                print("-" * 72, file=sys.stderr)
                print(tail, file=sys.stderr)
                print("=" * 72, file=sys.stderr)
            raise RuntimeError(f"评分未完成，退出码 {result.returncode}。请检查上方首条构建或运行错误。")
        raw = json.loads(output.read_text(encoding="utf-8"))
        if {item["id"] for item in raw["items"]} != set(selected):
            raise RuntimeError("判分器返回的用例与请求不一致。")
        if raw.get("error") or raw.get("infrastructure_error") or any(
            item.get("reason") == "guest_build_failed" or item["status"] == "INFRA_ERROR"
            for item in raw["items"]
        ):
            tail = "\n".join((result.stdout or "").splitlines()[-35:])
            if tail:
                print("=" * 72, file=sys.stderr)
                print("  【错误日志摘要（末 35 行）】", file=sys.stderr)
                print("-" * 72, file=sys.stderr)
                print(tail, file=sys.stderr)
                print("=" * 72, file=sys.stderr)
            raise RuntimeError("编译或执行失败，请查看上方日志。")
        return raw


def main():
    lab = json.loads((ROOT / "UTtests/lab.json").read_text(encoding="utf-8"))
    parser = argparse.ArgumentParser(description="AhaCore 本地评测")
    parser.add_argument("--lab", default="auto", choices=("auto", lab["key"]))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--watch", action="store_true")
    mode.add_argument("--only", nargs="+", metavar="ITEM")
    mode.add_argument("--hint", metavar="ITEM")
    mode.add_argument("--all", action="store_true")
    parser.add_argument("--hint-level", type=int, choices=(1, 2, 3), default=1)
    parser.add_argument("--pack", action="store_true")
    parser.add_argument("--json", type=Path)
    args = parser.parse_args()
    if args.pack and (args.only or args.watch or args.hint):
        parser.error("打包需要完整评测，请使用 make pack。")
    if args.watch:
        from .watcher import watch
        return watch(ROOT, lab)
    if args.hint:
        for key in select(lab, [args.hint]):
            show_hint(ROOT, lab, key, args.hint_level)
        return 0
    with exclusive(ROOT, lab):
        files = collect(ROOT, lab)
        work = prepare(ROOT, lab)
        if collect(work, lab) != files:
            raise RuntimeError("复制过程中源码已变化，请重新评测。")
        raw = run_grade(lab, args, work)
        if collect(ROOT, lab) != files:
            raise RuntimeError("评测期间源码有修改，请重新评测最新版本。")
        grade = local_grade(work, lab, files, raw, args.only is None)
        panel(ROOT, lab, grade)
        if grade["is_full_run"]:
            save(ROOT / "local_grade.json", grade)
        if args.json:
            save(args.json, grade)
        if args.pack:
            print("提交包　" + str(pack(ROOT, lab, files, grade)))
        return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"本地评测失败　{error}", file=sys.stderr)
        sys.exit(2)
