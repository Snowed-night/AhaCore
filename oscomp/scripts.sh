#!/usr/bin/env bash
# 用镜像自带的入口脚本复核功能组。LTP 只选跑清单中的子集，不能用完整脚本替代。
set -euo pipefail
umask 077
cd "$(dirname "$0")"
tag=${1:?指定本次脚本复核的前缀}
for lib in musl glibc; do
    for suite in basic busybox lua libctest; do
        python3 run.py "$suite-$lib" "$tag-$suite-$lib" --script --timeout 1800
    done
done
python3 run.py libctest-glibc "$tag-libctest-glibc-env" --script --timeout 1800 --supply both
# Basic 原入口执行 run-all.sh 时要求文件有执行权限，追加一组只改来宾权限的对照。
for lib in musl glibc; do
    python3 run.py "basic-$lib" "$tag-basic-$lib-exec" --script --timeout 1800 --exec-script basic/run-all.sh
done
