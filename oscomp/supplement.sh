#!/usr/bin/env bash
# 单列补环境的结果。只改变本次启动的文件清单或准备顺序，保留原始测例。
set -euo pipefail
umask 077
cd "$(dirname "$0")"
export OSCOMP_STANDALONE=1
tag=${1:?指定本次复测的前缀}
python3 run.py libctest-glibc "$tag-libctest-glibc" --supply both --timeout 65
for lib in musl glibc; do
    python3 run.py "lmbench-$lib" "$tag-lmbench-$lib" lat_proc-exec --prepare-exec --timeout 360
    python3 run.py "unixbench-$lib" "$tag-unixbench-$lib" shell1 shell8 shell16 \
        --unix-data --exec-script multi.sh --exec-script tst.sh --timeout 150
done
