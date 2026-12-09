"""Read-ahead and group-commit guest evidence for Lab 3."""

from collections import Counter
from pathlib import Path

from fs_lab3 import BLOCK, Image, events, trace_valid

APP = "ch5b_lab3_perf"
READ = 63
WRITE = 64


def _row(parsed, case, **key):
    rows = parsed.metric_all(case, **key)
    return dict(rows[0]) if len(rows) == 1 else {}


def _actor(entry):
    return entry.get("pid"), entry.get("tid"), entry.get("call")


def _phase_lengths(row, fields):
    counts = [row.get(field) for field in fields]
    if any(type(count) is not int or count < 0 for count in counts):
        return None
    return counts


def _single_block(entry):
    return entry.get("count") == entry.get("completed") == 1


def sample_ra(ctx, disk, *, control=False, prefetch=True):
    if control and not prefetch:
        raise ValueError("the separate-open control requires the normal read-ahead kernel")
    case, path, key = ("perf.d_ra", "separate_open", "9") if control else (
        "ext4.e2", "readahead", "4")
    image = Image(disk)
    _, size, record = image.file("record")
    _, _, other = image.file("other")
    if (size != 3 * BLOCK or len(record) != 3 or len(set(record)) != 3
            or set(record).intersection(other) or abs(record[2] - record[1]) <= 1):
        return {}, "ra_fixture_layout"

    parsed, reason = ctx.guest(f"{path}_{Path(disk).stem}", APP, disk, key, "EXT4.E2")
    row = _row(parsed, case, path=path)
    if reason:
        return row, reason
    if row.get("data_ok") != 1:
        return row, "ra_guest_metrics"

    counts = _phase_lengths(row, ("read1_blocks", "read2_blocks", "read3_blocks", "eof_blocks"))
    trace = events(parsed, case)
    if (counts is None or not trace_valid(trace) or sum(counts) != len(trace)
            or any(entry.get("event") != "read" or entry.get("syscall") != READ
                   or not _single_block(entry) for entry in trace)):
        return row, "ra_trace_accounting"

    windows = []
    actors = set()
    cursor = 0
    for count in counts:
        window = trace[cursor:cursor + count]
        cursor += count
        calls = {_actor(entry) for entry in window}
        if len(calls) > 1 or actors.intersection(calls):
            return row, "ra_call_boundary"
        actors.update(calls)
        windows.append([entry.get("block") for entry in window])

    if len({actor[:2] for actor in actors}) != 1:
        return row, "ra_call_boundary"
    if any(set(window).intersection(other) for window in windows):
        return row, "physical_neighbor_prefetched"

    data_windows = [[block for block in window if block in record] for window in windows]
    row.update(
        prefetched_next=data_windows[1].count(record[2]),
        next_demand_reads=data_windows[2].count(record[2]),
        eof_data_reads=len(data_windows[3]),
        total_data_reads=sum(map(len, data_windows)),
        dev_read_blocks=len(trace),
    )
    if control:
        if counts[3] != 0 or data_windows != [[record[0]], [], [], []]:
            return row, "first_read_prefetched"
    elif prefetch:
        if data_windows != [[record[0]], record[1:], [], []]:
            return row, "next_logical_not_prefetched"
    elif data_windows != [[record[0]], [record[1]], [record[2]], []]:
        return row, "next_logical_not_read_on_demand"
    return row, ""

def _writer_calls(trace):
    enters = {}
    exits = {}
    for entry in trace:
        if entry.get("syscall") != WRITE:
            continue
        kind = entry.get("event")
        if kind not in ("sys_enter", "sys_exit"):
            continue
        table = enters if kind == "sys_enter" else exits
        key = _actor(entry)
        if key in table or None in key:
            return {}
        table[key] = entry

    if enters.keys() != exits.keys() or any(
        enters[key]["seq"] >= exits[key]["seq"] for key in enters
    ):
        return {}

    result = {}
    for key, entry in exits.items():
        count = entry.get("ret")
        if count == 1:
            continue
        if count not in (4, 5) or count in result:
            return {}
        result[count] = (key, enters[key]["seq"], entry["seq"])
    return result


def _flush_phases(trace, calls):
    phases = []
    current = []
    boundaries = {actor: (start, end) for actor, start, end in calls.values()}
    for entry in trace:
        kind = entry.get("event")
        if kind not in ("write", "flush"):
            continue
        bounds = boundaries.get(_actor(entry))
        if (entry.get("syscall") != WRITE or bounds is None
                or not bounds[0] < entry["seq"] < bounds[1] or not _single_block(entry)):
            return []
        if kind == "flush":
            phases.append((current, entry["seq"]))
            current = []
        else:
            current.append(entry)
    if current or len(phases) % 4:
        return []
    return phases


def _write_to(entry, block, region, header="na"):
    return (entry.get("block"), entry.get("region"), entry.get("header")) == (block, region, header)


def _commit_targets(phases, journal, allowed):
    (slots, _), (commit, _), (home, _), (clear, _) = phases
    if (len(commit) != 1 or not _write_to(commit[0], journal, "header", "commit")
            or len(clear) != 1 or not _write_to(clear[0], journal, "header", "clear")):
        return None
    try:
        targets = tuple(int(block) for block in str(commit[0]["targets"]).split(","))
    except (KeyError, ValueError):
        return None

    if not 1 <= len(targets) <= 24 or len(set(targets)) != len(targets) or not set(targets) <= allowed:
        return None
    if (len(slots) != len(targets)
            or not all(_write_to(entry, journal + i, "journal") for i, entry in enumerate(slots, 1))):
        return None
    if len(home) != len(targets) or {entry.get("block") for entry in home} != set(targets):
        return None
    if not all(entry.get("region") == "home" and entry.get("header") == "na" for entry in home):
        return None
    return targets

def sample_group(ctx, disk, *, serial=False):
    case = "ext4.e3"
    phase = "serial" if serial else "concurrent"
    stem = f"e3_{phase}_{Path(disk).stem}"
    image = Image(disk)
    left_inode, left_size, left_data = image.file("left")
    right_inode, right_size, right_data = image.file("right")
    if (left_size != BLOCK or right_size != BLOCK or len(left_data) != 1
            or len(right_data) != 1 or left_data == right_data):
        return {}, "group_fixture_layout"
    left, right = left_data[0], right_data[0]
    if any(image.block(block) != bytes(BLOCK) for block in (image.journal, left, right)):
        return {}, "group_fixture_data"

    parsed, reason = ctx.guest(stem, APP, disk, "6" if serial else "5", "EXT4.E3")
    row = _row(parsed, case, phase=phase)
    if reason:
        return row, reason
    if row.get("writes") != 2 or row.get("data_ok") != 1:
        return row, "group_guest_metrics"

    trace = events(parsed, case)
    if not trace_valid(trace):
        return row, "group_trace_accounting"
    calls = _writer_calls(trace)
    if set(calls) != {4, 5} or calls[4][0][0] == calls[5][0][0]:
        return row, "group_writer_calls"
    if serial and calls[4][2] >= calls[5][1]:
        return row, "serial_calls_overlap"
    phases = _flush_phases(trace, calls)
    if len(phases) not in (4, 8):
        return row, "group_wal_disk_order"

    commits = []
    for offset in range(0, len(phases), 4):
        stages = phases[offset:offset + 4]
        targets = _commit_targets(stages, image.journal, {left, right, left_inode, right_inode})
        if targets is None or not {left, right}.intersection(targets):
            return row, "group_wal_disk_order"
        _, clear_finished = stages[-1]
        if ((left in targets and clear_finished >= calls[4][2])
                or (right in targets and clear_finished >= calls[5][2])):
            return row, "write_returned_before_durability"
        commits.append(targets)

    target_counts = Counter(block for commit in commits for block in commit)
    if target_counts[left] != 1 or target_counts[right] != 1:
        return row, "group_data_targets"
    if serial and len(commits) != 2:
        return row, "serial_commit_count"

    row.update(
        commits=len(commits),
        physical_header_writes=2 * len(commits),
        header_clears=len(commits),
        paired=int(any({left, right} <= set(commit) for commit in commits)),
    )
    journal_blocks = sum(map(len, commits))
    expected = {
        "dev_write_blocks": 2 * journal_blocks + row["physical_header_writes"],
        "dev_flushes": len(phases),
        "journal_header_writes": len(commits),
        "journal_data_writes": journal_blocks,
        "data_area_writes": journal_blocks,
    }
    if any(row.get(field) != count for field, count in expected.items()):
        return row, "group_disk_metrics"

    reboot, reason = ctx.guest(f"{stem}_read", APP, disk, "7", "EXT4.E3")
    if reason:
        return row, reason
    proof = _row(reboot, case, phase="read")
    if proof.get("bytes_verified") != 2 * BLOCK or proof.get("data_ok") != 1:
        return row, "group_reboot_data"
    row.update(bytes_verified=proof["bytes_verified"], reboot_data_ok=1, read_us=proof.get("read_us"))
    return row, ""
