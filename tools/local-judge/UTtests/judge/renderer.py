"""Terminal summary shared by full grading and incremental reruns.

V3 UX overhaul:
- Wide dashed/equals section banners so every module is scannable at a glance.
- Clean tabular case results without interleaving noisy hint lines inside rows.
- Independent 0-100 linear performance breakdown (5 x 20 pts) when available.
- Pinned bottom debug/hint section with smart aggregation for `not_reported`
  and prominent replay of source-triggered `//?` hints so nothing scrolls away.
"""

from collections import defaultdict
import os
import sys

from .hints import hint_lines

WIDTH = 72


def _banner(title, char="=", color=None, code="36"):
    pad = max(2, WIDTH - _disp_width(title) - 4)
    left = pad // 2
    right = pad - left
    line = f"{char * left}  {title}  {char * right}"
    return f"\033[1;{code}m{line}\033[0m" if color else line


def _rule(char="-", color=None):
    line = char * WIDTH
    return f"\033[2m{line}\033[0m" if color else line


def _disp_width(text):
    return sum(2 if ord(ch) > 127 else 1 for ch in str(text))


def _pad(text, width, align="left"):
    raw = str(text)
    gap = max(0, width - _disp_width(raw))
    return (" " * gap + raw) if align == "right" else (raw + " " * gap)


def _perf_section(lab, grade):
    try:
        from UTtests.performance import measure_detail
    except ImportError:
        return None
    metrics = lab.get("perf_board", {}).get("metrics", [])
    if not metrics:
        return None
    total, scores, raw, outlier = measure_detail(lab, grade)
    if not raw and total is None:
        return None
    return metrics, total, scores, raw, outlier


def render_triggers(root, lab, triggers, *, color=None):
    """Render pinned source //? hints as a standalone eye-catching block."""
    if not triggers:
        return
    if color is None:
        color = sys.stdout.isatty() and "NO_COLOR" not in os.environ or os.getenv("FORCE_COLOR") == "1"
    print()
    print(_banner("【源码 //? 触发提示】", "=", color, "33"))
    for entry in triggers:
        item_id = entry["item_id"]
        level = entry.get("level", 1)
        reason = entry.get("reason", "")
        source = entry.get("source", "")
        header = f"▸ {item_id} · L{level}" + (f"  (来自 {source})" if source else "")
        print(f"\033[1;33m{header}\033[0m" if color else header)
        for line in hint_lines(root, lab, item_id, level=level, reason=reason):
            print(f"    {line}")
    print(_rule("-", color))


def panel(root, lab, grade, triggers=None):
    color = sys.stdout.isatty() and "NO_COLOR" not in os.environ or os.getenv("FORCE_COLOR") == "1"
    palette = {"PASS": "32", "FAIL": "31", "SKIP": "33", "INFRA_ERROR": "31"}
    status_zh = {"PASS": "PASS 通过", "FAIL": "FAIL 未过", "SKIP": "SKIP 跳过", "INFRA_ERROR": "ERR  异常"}

    run_kind = "完整评测" if grade.get("is_full_run") else "增量评测"
    print()
    print(_banner(f"{lab['title']} · {run_kind}结果汇总", "=", color, "36"))

    items = grade.get("items", [])
    mandatory_keys = set(lab.get("scoring", {}).get("mandatory_items", {}))
    extra_keys = set(lab.get("scoring", {}).get("extra_items", {}))
    func_items = [i for i in items if i["id"] in mandatory_keys or i["id"] in extra_keys]
    if not func_items and not lab.get("perf_board", {}).get("metrics"):
        func_items = items

    passed = sum(1 for i in func_items if i["status"] == "PASS")
    failed = sum(1 for i in func_items if i["status"] == "FAIL")
    skipped = sum(1 for i in func_items if i["status"] == "SKIP")
    perf_info = _perf_section(lab, grade)

    if grade.get("is_full_run"):
        extra_str = ""
        if lab.get("scoring", {}).get("extra_bonus_max"):
            extra_str = f"  |  选做 +{grade.get('extra_bonus_score', 0)}/{lab['scoring']['extra_bonus_max']}"
        print(
            f"  必做功能 : {grade.get('mandatory_score', 0)} / {grade.get('mandatory_max', 100)}"
            f"{extra_str}  |  功能总分 : {grade.get('final_score', grade.get('mandatory_score', 0))} / {lab.get('scoring', {}).get('total_cap', 100)}"
        )
        if perf_info is not None:
            _m, total, _s, _r, outlier = perf_info
            perf_str = f"{total:.2f} / 100.00" if total is not None else "数据不完整（未计总分）"
            flag = " [存在异常读数]" if outlier else ""
            print(f"  性能得分 : {perf_str}{flag}  (独立 100 分性能榜，不计入功能总分)")
        print(f"  用例统计 : 通过 {passed}  |  未过 {failed}  |  跳过 {skipped}")
        print("  实验报告 : 无需本地上传，请在评测平台提交详情页一键生成并下载 Word 报告")
    else:
        sel_score = sum(i["score"] for i in items)
        sel_max = sum(i["max_score"] for i in items)
        print(f"  本次所选 : {sel_score} / {sel_max}  |  通过 {passed}  |  未过 {failed}  |  跳过 {skipped}")

    # Module 2: Clean functional test table
    if func_items:
        print()
        print(_banner("【功能用例明细】", "-", color, "34"))
        print(f"  {_pad('用例 ID', 22)}  {_pad('状态', 10)}  {_pad('得分', 7, 'right')}  用例说明")
        print(f"  {_rule('-', color)[:WIDTH - 2]}")
        for item in func_items:
            status = item["status"]
            st_raw = status_zh.get(status, status)
            st_disp = _pad(st_raw, 10)
            if color:
                st_disp = f"\033[{palette.get(status, '0')}m{st_disp}\033[0m"
            score = _pad(f"{item['score']}/{item['max_score']}", 7, "right")
            name = item.get("name", "")
            if name == item["id"]:
                name = ""
            print(f"  {_pad(item['id'], 22)}  {st_disp}  {score}  {name}")

    # Module 3: Independent 0-100 linear performance table
    if perf_info is not None:
        metrics, total, scores, raw, _outlier = perf_info
        print()
        print(_banner("【性能测试线性得分 (独立 0~100)】", "-", color, "35"))
        print(f"  {_pad('测试点', 26)}  {_pad('实测值', 11, 'right')}  {_pad('理论区间(方向)', 18)}  {_pad('得分', 9, 'right')}")
        print(f"  {_rule('-', color)[:WIDTH - 2]}")
        for metric in metrics:
            mid = metric["id"]
            label = metric.get("label", mid)
            val = raw.get(mid)
            val_str = f"{val:g}" if isinstance(val, (int, float)) else "未测"
            low, high = metric["clip"]
            arrow = "↑" if metric.get("direction", "higher") == "higher" else "↓"
            rng = f"{low:g}~{high:g} ({arrow})"
            pts = scores.get(mid)
            max_pts = metric.get("max_points", 20)
            pts_str = f"{pts:.2f}/{max_pts:g}" if pts is not None else f"—/{max_pts:g}"
            print(f"  {_pad(label, 26)}  {_pad(val_str, 11, 'right')}  {_pad(rng, 18)}  {_pad(pts_str, 9, 'right')}")
        print(f"  {_rule('-', color)[:WIDTH - 2]}")
        total_str = f"{total:.2f}/100" if total is not None else "待完整评测"
        print(f"  {_pad('独立性能榜预估总分（正式榜单以服务器同机复评为准）', 58)}  {_pad(total_str, 9, 'right')}")

    # Module 4: Pinned debug & hints block (always at the very bottom!)
    failed_items = [i for i in func_items if i["status"] == "FAIL"]
    if failed_items or triggers:
        print()
        print(_banner("【调试提示与建议（置底显示）】", "=", color, "33"))

    if failed_items:
        # Collapse repeated not_reported failures per suite so students immediately see the root cause.
        not_rep_by_suite = defaultdict(list)
        other_fails = []
        for item in failed_items:
            reason = (item.get("reason") or "").strip()
            if reason == "not_reported":
                suite = item["id"].split(".", 1)[0]
                not_rep_by_suite[suite].append(item)
            else:
                other_fails.append(item)

        if not_rep_by_suite:
            for suite, group in not_rep_by_suite.items():
                ids = ", ".join(i["id"].split(".", 1)[-1] for i in group)
                msg = (
                    f"  [!] 套件 {suite} 有 {len(group)} 项未上报结果 ({ids})："
                    "通常是测试程序提前退出、缺页/断言崩溃或未实现该关入口。\n"
                    f"      请先排查该组首个失败项 {group[0]['id']} 或查看上方构建/串口日志，不要逐条盲查。"
                )
                print(f"\033[1;31m{msg}\033[0m" if color else msg)
                print(f"  ▸ {group[0]['id']} · L1")
                for line in hint_lines(root, lab, group[0]["id"], level=1, reason="not_reported"):
                    print(f"      {line}")
                print()

        shown = 0
        for item in other_fails:
            if shown >= 5:
                rest = len(other_fails) - shown
                print(f"  … 其余 {rest} 项未展开，可用 //? <ID> 或 --hint <ID> --hint-level 2 查看。")
                break
            reason = item.get("reason") or ""
            print(f"  ▸ {item['id']} · 原因: {reason or '未通过'}")
            for line in hint_lines(root, lab, item["id"], level=1, reason=reason):
                print(f"      {line}")
            shown += 1

        if failed_items:
            tip = "  更多提示：在源码写入 //?2 <用例ID> 并保存，或运行 python3 -m UTtests.judge --hint <用例ID> --hint-level 2"
            print(_rule("-", color))
            print(tip)

    if triggers:
        render_triggers(root, lab, triggers, color=color)

    if failed_items or triggers:
        print(_rule("=", color))
