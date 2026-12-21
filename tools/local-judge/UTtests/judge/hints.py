"""Resolve short case IDs and print progressive hints without changing Rust sources."""

import json
import re

from UTtests.score_model import item_weights


def select(lab, names):
    ids = list(item_weights(lab))
    selected = []
    for name in names:
        key = name.upper()
        matches = [item for item in ids if item.upper() == key or
                   item.upper().endswith("." + key) or item.upper().startswith(key + ".")]
        if not matches:
            raise ValueError(f"找不到用例或套件 {name}。可选项目为 " + "、".join(ids))
        selected.extend(matches)
    return list(dict.fromkeys(selected))


def hint_lines(root, lab, item_id, level=1, reason=""):
    """Return progressive hint lines without printing directly."""
    book = json.loads((root / lab["hints_file"]).read_text(encoding="utf-8"))
    code = re.split(r"[:=\s]", reason or "", 1)[0]
    try:
        item = select(lab, [item_id])[0]
    except ValueError:
        return [f"未找到 {item_id} 对应的用例。"]
    idx = max(0, min(2, level - 1))
    messages = book.get("items", {}).get(item)
    generic = book.get("reasons", {}).get(reason) or book.get("reasons", {}).get(code)
    lines = []
    if messages:
        lines.append(messages[idx])
    if generic and generic != messages:
        lines.append(f"[{code}] {generic[idx]}")
    return lines or ["暂无该用例的额外提示。"]


def show_hint(root, lab, item_id, level=1, reason=""):
    lines = hint_lines(root, lab, item_id, level=level, reason=reason)
    width = 72
    print("=" * width, flush=True)
    print(f"  【提示】 {item_id} · L{level}", flush=True)
    print("-" * width, flush=True)
    for line in lines:
        print(f"  {line}", flush=True)
    print("=" * width, flush=True)
