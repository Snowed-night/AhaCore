#!/usr/bin/env bash
set -euo pipefail
out=$(realpath -m -- "$1")
shift
[[ "$(stat -f -c %T /work)" == tmpfs ]] || exit 2
mkdir -p -- "$out"
mkdir /work/run
cp -a -- /opt/oj/official/. /work/run/
cd /work/run
PYTHONPATH=UTtests python3 - <<'PY'
from pathlib import Path
from fs_lab4 import overlay
overlay(Path('/src'), Path.cwd())
PY
unset UTCORE_IO_MODE UTCORE_IO_TEST UTCORE_IO_COALESCE LOG
export CARGO_NET_OFFLINE=true
commit=$(< /opt/oj/official-commit)
exec timeout -k 10 1800 python3 UTtests/grade_lab4.py --oj --grader-commit "$commit" \
    --baseline-json /opt/oj/baselines/baseline_lab4_mode_a.json --output "$out/grade.json" "$@"
