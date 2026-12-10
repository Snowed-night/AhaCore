"""Validate the inherited thread-level MLFQ trace."""

from gradelib import parse_kv

def mlfq_reason(parsed):
    phases = ("demote", "preempt", "boost", "same_epoch")
    metrics = [r for r in parsed.metric_all("lab2_reg.r2") if "phase" in r]
    rows = {r["phase"]: r for r in metrics}
    if set(rows) != set(phases) or len(metrics) != 4:
        return "missing_mlfq_window"
    events = [parse_kv(t) for t in parsed.traces]
    prefix = {
        phase: [r for r in events if r.get("case") == "lab2_reg.r2" and r.get("phase") == phase]
        for phase in phases
    }
    for phase, row in rows.items():
        if row.get("workers_ok") != 1 or row.get("trace_ok") != 1 or not prefix[phase]:
            return "invalid_mlfq_window"
        if [r["seq"] for r in prefix[phase]] != list(range(len(prefix[phase]))):
            return "invalid_mlfq_trace"
    demote = rows["demote"]
    for tid in (demote["a_tid"], demote["b_tid"]):
        task = [e for e in prefix["demote"] if (e["pid"], e["tid"]) == (demote["pid"], tid)]
        charges = [e for e in task if e["event"] == "charge"]
        for level in (0, 1):
            if not any(e["level"] == level and e["exhausted"] == 1 for e in charges):
                return "missing_demotion"
            if not any(e["event"] == "dispatch" and e["level"] == level + 1 for e in task):
                return "missing_lower_dispatch"
        if not all(e["remaining_us_after"] == max(e["remaining_us_before"] - e["run_us"], 0)
                   for e in charges):
            return "wrong_charge"
    preempt = rows["preempt"]
    history = prefix["preempt"]
    victims = [e for e in history if e["pid"] == preempt["pid"]
               and e["tid"] in (preempt["a_tid"], preempt["b_tid"])
               and e["event"] == "enqueue" and e.get("reason") == "preempt" and e.get("level") == 1]
    valid_preempt = False
    for event in victims:
        before = [e for e in history if e["seq"] < event["seq"]]
        after = [e for e in history if e["seq"] > event["seq"]]
        if not any(e["event"] == "feed" and e["pid"] == preempt["c_pid"] for e in before):
            continue
        workers = [e for e in after if e["event"] == "dispatch" and e["pid"] == preempt["pid"]
                   and e["tid"] in (preempt["a_tid"], preempt["b_tid"])]
        child_dispatched = any(e["event"] == "dispatch" and e["pid"] == preempt["c_pid"]
                               for e in after if not workers or e["seq"] < workers[0]["seq"])
        if (event["position"] == "front" and event["remaining_us"] > 0 and workers
                and workers[0]["tid"] == event["tid"] and workers[0]["remaining_us"] == event["remaining_us"]
                and child_dispatched):
            valid_preempt = True
            break
    if not valid_preempt:
        return "preempt_not_front"
    for phase in ("boost", "same_epoch"):
        row = rows[phase]
        task = [e for e in prefix[phase] if (e["pid"], e["tid"]) == (row["pid"], row["a_tid"])]
        wakes = [e for e in task if e["event"] == "wake" and e["level_before"] == 2]
        if row.get("block_delta") != 1 or row.get("wake_delta") != 1 or len(wakes) != 1:
            return "missing_block_wake"
        w = wakes[0]
        crossed = w["blocked_at"] <= w["last_boost_us"]
        if phase == "boost":
            if not crossed or w["level_after"] != 0 or w["remaining_us_after"] != 10_000:
                return "missing_boost_catchup"
        elif crossed or w["level_after"] != 2 or w["remaining_us_after"] != w["remaining_us_before"]:
            return "unexpected_boost_on_wake"
    return ""


