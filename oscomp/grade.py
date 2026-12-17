"""从同一内核的来宾日志生成本地覆盖分和判分器明细。保留原输入与补环境两套结果。"""

import argparse
import csv
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys

HERE = Path(__file__).resolve().parent


def read(path):
    return json.loads(path.read_bytes())


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def table(path, header, rows):
    with path.open("w", encoding="utf-8-sig", newline="") as stream:
        writer = csv.writer(stream)
        writer.writerow(header.split("|"))
        writer.writerows(rows)


def boots(tag, kernel, disk, diagnostic):
    if not re.fullmatch(r"[A-Za-z0-9_-][A-Za-z0-9._-]*", tag):
        raise ValueError(tag)
    paths = []
    for path in sorted(Path("results").glob(tag + "-*")):
        if not (path / "run.json").exists():
            if (path / "params.json").exists():
                raise ValueError(f"运行尚未结束 {path}")
            continue
        info = read(path / "run.json")
        if (info["kernel"], info["disk"]) != (kernel, disk):
            raise ValueError(f"内核或工作盘不一致 {path}")
        if info.get("as_mib") is not None:
            raise ValueError(f"地址空间限额诊断需单独统计 {path}")
        if diagnostic is not None and info["diagnostic"] != diagnostic:
            raise ValueError(f"原输入与补环境结果混用 {path}")
        paths.append(path)
    if not paths:
        raise ValueError(f"未找到日志 {tag}")
    return paths


def score(out, mode, runs):
    # 保持原判分程序和命令顺序。重复 ID 由 score.py 记录所有尝试，取最后一次。
    (out / (mode + ".txt")).write_text("".join(str(x) + "\n" for x in runs))
    folder = out / mode
    cmd = [sys.executable, "tools/score.py", "-o", folder, *runs]
    if mode == "standard":
        cmd.append("--all")
    subprocess.run(cmd, check=True)
    summary = read(folder / "summary.json")
    cases = {}
    for group in summary["groups"]:
        for item in read(folder / (group + ".cases.json")):
            if item["role"] == "case" and (mode == "standard" or item.get("segment")):
                cases[group, item["id"]] = item
    return summary, cases


def valid(item):
    if not item.get("segment") or not item["valid_output"]:
        return False
    if item["status"] == "measured":
        return (
            item.get("exit") == 0
            and bool(item["metrics"])
            and all(m["value"] > 0 for m in item["metrics"])
        )
    if item["status"] != "full" or not item["judged"]:
        return False
    judge = item["judge"]
    return judge["pass"] == judge.get("all", judge.get("total")) > 0


def checks(item):
    judge = item.get("judge", {})
    if item.get("judged") and "pass" in judge:
        return judge["pass"], judge.get("all", judge.get("total"))
    return 0, 0


def ratio(item):
    got, total = checks(item)
    return f"{got}/{total}" if total else ""


def log(summary, item):
    if not item.get("segment"):
        return ""
    path = Path(summary["runs"][item["segment"] - 1]["serial"])
    return f'logs/{path.parent.name}/serial.log#L{item["line_start"]}-L{item["line_end"]}'


def issue(summary, item):
    if valid(item):
        return ""
    if item.get("ltp_summary"):
        path = Path(summary["runs"][item["segment"] - 1]["serial"])
        lines = path.read_bytes().decode(errors="replace").splitlines()
        section = lines[item["line_start"] - 1 : item["line_end"]]
        for tag in ("TFAIL:", "TBROK:", "TCONF:"):
            match = next((s for s in section if tag in s), None)
            if match:
                return match[:300]
    return item.get("first_issue", "")


def scope(group, name):
    if (
        group in {"iperf", "netperf"}
        or (group == "libctest" and name.endswith("-socket"))
        or (group == "ltp" and name in {"close01", "fsync03", "ftruncate03"})
    ):
        return "Socket"
    if group == "basic" and name in {"mount", "umount"}:
        return "挂载"
    return ""


def breakdown(out, summaries, controls):
    # 官方判分器会返回默认零项，且各组单位不同。分段展示，不跨段累加。
    rows = []

    def add(mode, group, path, source):
        judges = read(path) if path.is_file() else []
        count = sum(r.get("pass", 0) for r in judges)
        total = sum(r.get("all", r.get("total", 0)) for r in judges)
        points = sum(r["score"] for r in judges) if judges else None
        rows.append(
            [
                mode,
                group,
                source,
                len(judges),
                count if total else "",
                total or "",
                points,
                str(path.relative_to(out)) if judges else "",
            ]
        )

    for mode, summary in summaries.items():
        for group, stats in summary["groups"].items():
            for part in stats["segments"]:
                index = part["segment"]
                folder = out / mode
                if len(summary["runs"]) > 1:
                    folder /= f"segments/{index:03}"
                source = Path(summary["runs"][index - 1]["serial"]).parent.name
                add(mode, group, folder / (group + ".json"), source)
    for path in controls:
        meta = read(path / "run.json")
        judges = path / "official.json"
        mode = "补环境脚本" if meta["diagnostic"] else "原脚本"
        if not judges.exists():
            raise ValueError(f"脚本未完成判分 {path}")
        group = meta["group"]
        data = read(judges)
        total = sum(r.get("all", r.get("total", 0)) for r in data)
        rows.append(
            [
                mode,
                group,
                path.name,
                len(data),
                sum(r["pass"] for r in data),
                total,
                sum(r["score"] for r in data),
                f"logs/{path.name}/official.json",
            ]
        )
    table(
        out / "分段判分.csv",
        "方式|组|启动目录|判分条数|通过检查点|检查点上限|score之和|判分文件",
        rows,
    )


def report(out, kernel, summaries, standard, extra):
    normal = summaries["standard"]
    supplied = summaries.get("supplied", {})
    combined = {**standard, **extra}
    groups, rows, metrics = [], [], []
    if extra.keys() - standard.keys():
        raise ValueError("补环境的测例不在原始清单内")
    for group, stat in normal["groups"].items():
        keys = [key for key in standard if key[0] == group]
        suite, lib = group.split("-")
        passed, maximum = map(sum, zip(*(checks(standard[k]) for k in keys)))
        got = sum(valid(standard[k]) for k in keys)
        after = sum(valid(combined[k]) for k in keys)
        measured = sum(len(standard[k].get("metrics", [])) for k in keys if valid(standard[k]))
        groups.append(
            [
                suite,
                lib,
                len(keys),
                stat["attempted"],
                got,
                after,
                after - got,
                passed if maximum else "",
                maximum or "",
                measured or "",
            ]
        )
        for key in keys:
            a = standard[key]
            b = extra.get(key, {})
            ltp = a.get("ltp_summary", {})
            rows.append(
                [
                    suite,
                    lib,
                    a["order"],
                    a["id"],
                    a["command"],
                    scope(suite, a["id"]),
                    a["status"],
                    int(valid(a)),
                    ratio(a),
                    a.get("exit"),
                    log(normal, a),
                    issue(normal, a),
                    b.get("status"),
                    ratio(b),
                    log(supplied, b),
                    issue(supplied, b),
                    int(valid(combined[key])),
                    " | ".join(log(normal, prev) for prev in a.get("prior_attempts", [])),
                    *[ltp.get(t) for t in ("passed", "failed", "broken", "skipped", "warnings")],
                ]
            )
            for label, item, summary in [("原输入", a, normal), ("补环境", b, supplied)]:
                for m in item.get("metrics", []):
                    j = m.get("judge", {})
                    metrics.append(
                        [
                            label,
                            suite,
                            lib,
                            a["id"],
                            item["status"],
                            int(valid(item)),
                            m["name"],
                            m.get("value"),
                            m.get("unit"),
                            j.get("baseline"),
                            j.get("score"),
                            m["line"],
                            log(summary, item),
                        ]
                    )
    table(
        out / "分组评分.csv",
        "组|库|清单|执行|原输入有效|补环境方案有效|变化|原输入通过检查点|可判检查点|原输入有效性能值数",
        groups,
    )
    table(
        out / "逐项成绩.csv",
        "组|库|序号|测例|命令|专项排除类|原输入状态|原输入得分|检查点|退出|原输入日志|首个异常|补环境单跑|补环境检查点|补环境日志|补环境异常|补环境方案得分|此前尝试|LTP通过|LTP失败|LTP中断|LTP跳过|LTP警告",
        rows,
    )
    table(
        out / "性能结果.csv",
        "方式|组|库|测例|状态|有效|指标|值|单位|判分参考值|判分器score|原文|日志",
        metrics,
    )
    totals = {
        "kernel": kernel,
        "standard_boots": len(normal["runs"]),
        "supplement_tests": len(extra),
    }
    for label, data in [("standard", standard), ("with_supplement", combined)]:
        totals[label] = {}
        for name, excluded in [
            ("all", ()),
            ("without_socket", ("Socket",)),
            ("without_socket_mount", ("Socket", "挂载")),
        ]:
            selected = [
                item
                for (group, ident), item in data.items()
                if scope(group.split("-")[0], ident) not in excluded
            ]
            total = len(selected)
            earned = sum(valid(item) for item in selected)
            functional = [x for x in selected if x["status"] == "full" and valid(x)]
            totals[label][name] = dict(
                earned=earned,
                total=total,
                full=len(functional),
                measured=earned - len(functional),
                percent=round(100 * earned / total, 2),
            )
    (out / "scores.json").write_text(json.dumps(totals, indent=2) + "\n")
    print(json.dumps(totals, indent=2))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tag", help="suite.sh 共用的批次名")
    parser.add_argument("out", type=Path)
    parser.add_argument("--supplement")
    parser.add_argument("--scripts")
    parser.add_argument("--kernel", type=Path, default=HERE / "target/kernel-rv")
    args = parser.parse_args()
    out = args.out.resolve()
    kernel = sha(args.kernel)
    os.chdir(os.environ["OSCOMP_HOME"])
    disk = sha(Path("bin/large-disk.img"))
    normal = boots(args.tag, kernel, disk, False)
    extra = boots(args.supplement, kernel, disk, True) if args.supplement else []
    controls = boots(args.scripts, kernel, disk, None) if args.scripts else []
    out.mkdir(parents=True, exist_ok=False)
    summaries = {}
    summaries["standard"], standard = score(out, "standard", normal)
    supplied = {}
    if extra:
        summaries["supplied"], supplied = score(out, "supplied", extra)
    breakdown(out, summaries, controls)
    report(out, kernel, summaries, standard, supplied)


if __name__ == "__main__":
    main()
