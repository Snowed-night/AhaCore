#!/usr/bin/env bash
set -euo pipefail

out=$(realpath -m -- "$1")
base=/opt/oj/official
src=/src
work=/work/run
mkdir -p -- "$out"
if [[ $(stat -f -c %T /work) != tmpfs ]]; then
    printf '%s\n' 'Lab 2 评测工作区要求 tmpfs /work。' >&2
    exit 2
fi
mkdir -- "$work"
cp -a -- "$base/." "$work/"
python3 - "$src" "$work" <<'PY'
from pathlib import Path
import shutil
import stat
import sys

source, target = map(Path, sys.argv[1:])
allowed = (
    "os/src/syscall/process.rs",
    "os/src/syscall/thread.rs",
    "os/src/fs/pipe.rs",
    "os/src/task/wait.rs",
    "os/src/mm/memory_set.rs",
)
for name in allowed:
    relative = Path(name)
    src_file = source / relative
    for parent in (src_file, *src_file.parents):
        if parent == source:
            break
        if parent.is_symlink():
            raise SystemExit(f"symlink in submitted path: {name}")
    if not stat.S_ISREG(src_file.stat().st_mode):
        raise SystemExit(f"non-regular submission file: {name}")
    with src_file.open("rb") as reader, (target / relative).open("wb") as writer:
        shutil.copyfileobj(reader, writer)
PY
unset PIPE_MODE PIPE_COPY
export CARGO_NET_OFFLINE=true
cd "$work"
exec timeout -k 10 900 python3 UTtests/grade_lab2.py --oj \
    --baseline-json /opt/oj/baselines/baseline_lab2_poll.json \
    --output "$out/grade.json"
