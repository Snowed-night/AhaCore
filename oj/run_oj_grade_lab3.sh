#!/usr/bin/env bash
set -euo pipefail

out=$(realpath -m -- "$1")
shift
if [[ $(stat -f -c %T /work) != tmpfs ]]; then
    echo 'Lab 3 评测工作区要求 tmpfs /work。' >&2
    exit 2
fi
mkdir -p -- "$out"
base=/opt/oj/official
work=/work/run
mkdir -- "$work"
cp -a -- "$base/." "$work/"
cd "$work"
PYTHONPATH=UTtests python3 - <<'PY'
from pathlib import Path
from fs_lab3 import overlay

overlay(Path('/src'), Path.cwd())
PY
unset FS_CACHE FS_WAL FS_LINKS
export CARGO_NET_OFFLINE=true
grader_commit=$(< /opt/oj/official-commit)
exec timeout -k 10 1800 python3 UTtests/grade_lab3.py --oj \
    --grader-commit "$grader_commit" --baseline-json /opt/oj/baselines/baseline_lab3_fifo.json \
    --output "$out/grade.json" "$@"
