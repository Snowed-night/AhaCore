"""Validate physical observations for required performance workloads."""
from collections import Counter
import re

from fs_lab3 import Image, events, trace_valid


def sample_cache(ctx, disk, *, require_lru=False):
    image = Image(disk)
    hot_files = [image.file(f"H{i:02}") for i in range(8)]
    cold_files = [image.file(f"C{i:02}") for i in range(64)]
    hot = {blocks[0] for _, _, blocks in hot_files}
    cold = {blocks[0] for _, _, blocks in cold_files}
    assert len(hot | cold) == 72
    parsed, reason = ctx.guest(f"{disk.stem}-cache", "ch5b_fs_stage2", disk, "1", "FS_STAGE2.L2B")
    row = parsed.metric("fs_stage2.l2b") or {}
    trace = events(parsed, "fs_stage2.l2b")
    counts = Counter(e["block"] for e in trace if e["event"] == "read")
    inode_blocks = {meta for meta, _, _ in hot_files + cold_files}
    row = dict(row, case="perf.a", engine="qemu", requests=row.get("bytes"),
               hot_data_reads=sum(counts[b] for b in hot),
               cold_data_reads=sum(counts[b] for b in cold),
               inode_reads=sum(counts[b] for b in inode_blocks),
               other_reads=sum(counts[b] for b in counts.keys() - hot - cold - inode_blocks))
    if not reason and not (trace_valid(trace) and row.get("data_ok") == 1 and row["requests"] == 576
                           and row.get("dev_read_blocks") == sum(counts.values())
                           and row.get("dev_write_blocks") == row.get("dev_flushes") == 0
                           and all(counts[b] == 1 for b in cold)):
        reason = "invalid_cache_sample"
    if require_lru and not reason:
        if row["hot_data_reads"]:
            reason = "hot_blocks_reread"
        elif row["dev_read_blocks"] > 80:
            reason = "read_budget"
    return row, reason


def write_epochs(trace):
    writes = []
    epochs = []
    for event in trace:
        if event["event"] == "write":
            writes.append(event)
        elif event["event"] == "flush":
            epochs.append(writes)
            writes = []
    return epochs, writes


def block_image(event):
    image = event.get("image")
    if isinstance(image, int):
        image = str(image).zfill(1024)
    if not isinstance(image, str) or not re.fullmatch(r"[a-f0-9]{1024}", image):
        return b""
    return bytes.fromhex(image)


def targets(head):
    value = str(head.get("targets", ""))
    return [int(v) for v in value.split(",")] if re.fullmatch(r"\d+(,\d+)*", value) else []


def wal_order(trace, first, data, inode, row):
    epochs, extra = write_epochs(trace)
    if not trace_valid(trace) or len(epochs) != 4 or extra:
        return False
    slots, commits, home, clears = epochs
    if len(commits) != 1 or len(clears) != 1:
        return False
    commit, clear = commits[0], clears[0]
    order = targets(commit)
    dirty = len(order)
    if len(set(order)) != dirty or set(order) not in ({data}, {data, inode}):
        return False
    if not (commit["block"] == clear["block"] == first and commit["header"] == "commit"
            and clear["header"] == "clear" and block_image(clear) == bytes(512)):
        return False
    if [e["block"] for e in slots] != list(range(first + 1, first + dirty + 1)):
        return False
    written = {e["block"]: block_image(e) for e in home}
    wanted = bytes((0x51 + 37 * i) & 255 for i in range(512))
    if (len(home) != dirty or set(written) != set(order) or written.get(data) != wanted
            or any(len(written[block]) != 512 or block_image(slot) != written[block]
                   for block, slot in zip(order, slots))):
        return False
    return (row.get("dev_flushes") == 4 and row.get("journal_header_writes") == 1
            and row.get("journal_data_writes") == row.get("data_area_writes") == dirty
            and row.get("dev_write_blocks") == 2 * dirty + 2)


def sample_wal(ctx, disk, *, require_wal=False):
    image = Image(disk)
    inode, length, blocks = image.file("wal_one")
    assert length == 512 and image.block(image.journal) == bytes(512)
    marker = "FS_STAGE3.J3D"
    written, reason = ctx.guest(f"{disk.stem}-wal-write", "ch5b_fs_stage3", disk, "1", marker)
    read, read_reason = ctx.guest(f"{disk.stem}-wal-reboot", "ch5b_fs_stage3", disk, "2", marker)
    row = written.metric("fs_stage3.j3d", phase="write") or {}
    reboot = read.metric("fs_stage3.j3d", phase="read") or {}
    trace = events(written, "fs_stage3.j3d")
    valid = wal_order(trace, image.journal, blocks[0], inode, row)
    row = dict(row, case="perf.b", engine="qemu", elapsed_us=row.get("write_us"),
               wal_order_ok=int(valid), reboot_data_ok=reboot.get("reboot_data_ok", 0),
               header_clears=sum(e.get("header") == "clear" for e in trace
                                 if e.get("event") == "write"),
               dirty=row.get("data_area_writes"))
    reason = reason or read_reason
    if not reason and (row.get("bytes") != 512 or row.get("data_ok") != 1
                       or reboot.get("bytes_verified") != 512 or reboot.get("eof") != 1
                       or row["reboot_data_ok"] != 1 or not trace_valid(trace)
                       or row.get("dev_write_blocks") != sum(e["event"] == "write" for e in trace)
                       or row.get("dev_flushes") != sum(e["event"] == "flush" for e in trace)):
        reason = "invalid_wal_sample"
    if require_wal and not reason and not valid:
        reason = "wal_disk_order"
    return row, reason


def sample_lookup(ctx, disk, seed):
    parsed, reason = ctx.guest(f"{disk.stem}-lookup", "ch5b_lab3_perf", disk, "1", seed=seed)
    rows = parsed.metric_all("perf.c_lookup")
    if not reason and (len(rows) != 3 or {r.get("depth") for r in rows} != {1, 4, 8}
                       or any(r.get("opens") != 32 or r.get("data_ok") != 1 for r in rows)):
        reason = "lookup_metrics"
    return rows, reason


def sample_bulk(ctx, disk, seed):
    _, length, blocks = Image(disk).file("blob")
    assert length == 65536
    rows = []
    reason = ""
    for key, path, event in (("2", "write", "write"), ("3", "restart_read", "read")):
        parsed, error = ctx.guest(f"{disk.stem}-bulk-{path}", "ch5b_lab3_perf", disk, key, seed=seed)
        row = parsed.metric("perf.c_bulk", path=path) or {}
        trace = events(parsed, "perf.c_bulk")
        found = {e["block"] for e in trace if e["event"] == event} & set(blocks)
        if not error and (not trace_valid(trace) or len(found) != 128 or row.get("bytes") != length
                          or row.get("calls") != 16 or row.get("data_ok") != 1):
            error = "bulk_coverage"
        if not error:
            rows.append(dict(row, data_blocks=len(found), direct_blocks=28, indirect_blocks=100))
        reason = reason or error
    return rows, reason
