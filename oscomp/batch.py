"""按清单顺序执行，来宾中断后从尚未启动的命令继续，保留失败项的日志。"""

from pathlib import Path
import argparse
import json
import re
import subprocess as sp
import sys

p = argparse.ArgumentParser()
p.add_argument("group")
p.add_argument("name")
p.add_argument("--kernel", default=str(Path(__file__).parent / "target/kernel-rv"))
p.add_argument("--timeout", default="25")
p.add_argument("ids", nargs="*")
args = p.parse_args()
all_items = json.loads(Path("manifest.json").read_text())[args.group]
todo = [row["id"] for row in all_items if not args.ids or row["id"] in args.ids]
assert todo and (not args.ids or len(args.ids) == len(todo))
runs = []
while todo:
    name = f"{args.name}-{len(runs)+1:02d}"
    sp.run(
        [
            sys.executable,
            str(Path(__file__).with_name("run.py")),
            args.group,
            name,
            *todo,
            "--kernel",
            args.kernel,
            "--timeout",
            args.timeout,
            "--no-score",
        ],
        check=True,
    )
    d = Path("results") / name
    runs.append(d)
    raw = (d / "serial.log").read_bytes().decode(errors="replace")
    begun = re.findall(r"^@@BEGIN " + args.group + r" (\S+)", raw, re.M)
    if begun != todo[: len(begun)] or not begun:
        raise SystemExit(f"boot or order failure: {d}/serial.log")
    todo = todo[len(begun) :]
    print("last started", begun[-1], len(todo), "remain", flush=True)
sp.run([sys.executable, "tools/score.py", "-o", "results/" + args.name, *runs], check=True)
