"""Measure Lab 4 workloads against actual device and scheduler events."""
from collections import Counter

from fs_lab4 import Image, events, trace_valid

PERF = "ch5b_lab4_perf"


def physical(trace, row):
    """Reconcile the observed queue with the guest snapshots."""
    if not trace_valid(trace, allow_errors=True):
        return "invalid_trace"
    names = Counter(e["event"] for e in trace)
    requests = Counter(e["kind"] for e in trace if e["event"] == "publish")
    counts = {
        **{f"virtio_{kind}_publishes": requests[kind] for kind in ("read", "write", "flush")},
        "virtio_notify_cnt": names["notify"],
        "virtio_completed_cnt": names["complete"],
        "virtio_error_cnt": sum(e["event"] == "result" and e["ok"] == 0 for e in trace),
        "virtio_max_in_flight": max(e["in_flight"] for e in trace),
        "virtio_max_batch_per_notify": max((e["count"] for e in trace if e["event"] == "notify"), default=0),
        "ext_irq_cnt": names["irq"],
        "virtio_desc_backpressure_cnt": names["backpressure"],
        "io_block_cnt": names["block"],
        "io_wakeup_cnt": names["wake"],
    }
    if any(row.get(key) != value for key, value in counts.items()):
        return "counter_trace_mismatch"
    in_flight = {}
    for event in trace:
        token = event["token"]
        if event["event"] == "publish":
            if token in in_flight:
                return "inflight_token_alias"
            in_flight[token] = (event["kind"], event["sector"])
        elif event["event"] == "complete":
            if in_flight.pop(token, None) != (event["kind"], event["sector"]):
                return "completion_token_mismatch"
    if in_flight or row.get("virtio_free_desc_now") != 16 or sum(requests.values()) != names["complete"]:
        return "descriptor_leak"
    return ""


def counts_for(trace, sector):
    return {
        "logical_reads": sum(e["event"] == "upper" and e["kind"] == "read" and e["sector"] == sector for e in trace),
        "target_reads": sum(e["event"] == "publish" and e["kind"] == "read" and e["sector"] == sector for e in trace),
    }


def wal_epochs(trace, first):
    """Each flush follows the expected region of one transaction."""
    epochs = []
    writes = []
    for e in trace:
        if e["event"] != "publish":
            continue
        if e["kind"] == "write":
            writes.append(e["sector"])
        elif e["kind"] == "flush":
            epochs.append(writes)
            writes = []
    if writes or not epochs or len(epochs) % 4:
        return 0
    for index in range(0, len(epochs), 4):
        slots, commit, home, clear = epochs[index:index + 4]
        if (not slots or not home or commit != [first] or clear != [first]
                or any(not first < sector <= first + 24 for sector in slots)
                or any(not 0 < sector < first for sector in home) or len(slots) != len(home)):
            return 0
    return len(epochs) // 4


def two_boots(ctx, disk, seed, label, app, keys, marker, case):
    written, error = ctx.guest(f"{label}-write", app, disk, keys[0], marker, seed=seed)
    reboot, reboot_error = ctx.guest(f"{label}-reboot", app, disk, keys[1], marker, seed=seed)
    restarted = reboot.metric(case, phase="restart_read") or {}
    return written, restarted, error or reboot_error or (
        "" if restarted.get("data_ok") == 1 else "missing_reboot_data"
    )


def sample_a(ctx, disk, seed, *, stage=False):
    image = Image(disk)
    if stage:
        app, marker, case, selector, number = "ch5b_io_stage3", "IO_STAGE3.I3A", "io_stage3.i3a", "12", 31
    else:
        app, marker, case, selector, number = PERF, "LAB4_PERF.A", "lab4_perf.a", "ar", 45
    recorded, restarted, reason = two_boots(ctx, disk, seed, f"{disk.stem}-a", app, selector, marker, case)
    row = recorded.metric(case, phase="write") or {}
    trace = events(recorded, number)
    txns = wal_epochs(trace, image.journal)
    row.update(reboot_ok=restarted.get("data_ok", 0), wal_txns=txns, exit_ok=int(not reason))
    reason = reason or physical(trace, row)
    if not reason and (row.get("bytes") != 32768 or row.get("data_ok") != 1
                       or not txns or restarted.get("bytes") != 32768
                       or row.get("logical_flushes") != row.get("virtio_flush_publishes")):
        reason = "wal_order"
    return row, reason


def sample_b(ctx, disk, sector, k):
    parsed, reason = ctx.guest(f"{disk.stem}-b-{k}", PERF, disk, str(k), "LAB4_PERF.B", seed=sector)
    row = parsed.metric("lab4_perf.b") or {}
    trace = events(parsed, 40 + k)
    row.update(counts_for(trace, sector), k=k, exit_ok=int(not reason))
    reason = reason or physical(trace, row)
    if not reason and (row.get("data_ok") != 1 or row["logical_reads"] != k
                       or not 1 <= row["target_reads"] <= k):
        reason = "read_overlap"
    return row, reason


def sample_c(ctx, disk, sector):
    parsed, reason = ctx.guest(f"{disk.stem}-c", PERF, disk, "3", "LAB4_PERF.C", seed=sector)
    row = parsed.metric("lab4_perf.c") or {}
    trace = events(parsed, 43)
    row.update(counts_for(trace, sector), compute_steps=row.get("compute_progress", 0),
               exit_ok=int(not reason))
    reason = reason or physical(trace, row)
    if not reason and (row.get("data_ok") != 1 or row["compute_steps"] <= 0
                       or not 0 <= row.get("irq_pct_x100", -1) <= 10000
                       or not row.get("virtio_write_publishes") or not row.get("target_reads")):
        reason = "mixed_progress"
    return row, reason
