#!/bin/bash
set -euo pipefail
umask 077
scripts=$(cd "$(dirname "$0")" && pwd)
cd "${OSCOMP_HOME:?请指定国赛测试数据目录}"
export OSCOMP_STANDALONE=1
lib=$1
tag=$2
kernel="$scripts/target/kernel-rv"
function run_group {
    local group="$1-$lib" name="$tag-$1-$lib" timeout=$2
    shift 2
    echo "START $name $(date -u)"
    python3 -u "$scripts/batch.py" "$group" "$name" "$@" --kernel "$kernel" --timeout "$timeout"
}
for g in basic busybox lua libctest; do run_group "$g" 65; done
## 按原脚本记录不支持的功能，失败和未启动的项目都不计分。
for g in iperf cyclictest netperf; do
    python3 -u "$scripts/run.py" "$g-$lib" "$tag-$g-$lib-script" --kernel "$kernel" --script --timeout 60
done
## 将耗时较长的目录压力测试单独启动，避免耗尽同一批次的工作盘。
for part in core heavy; do
 mapfile -t ids < <(python3 - "$part" "$lib" <<'PY'
import json,sys
for row in json.load(open("manifest.json"))['ltp-'+sys.argv[2]]:
    if (row['id'] in {'creat05','link05','open04'})==(sys.argv[1]=='heavy'):
        print(row['id'])
PY
)
 echo "START $tag-ltp-$lib-$part $(date -u)"
 python3 -u "$scripts/batch.py" "ltp-$lib" "$tag-ltp-$lib-$part" "${ids[@]}" --timeout 320 --kernel "$kernel"
done
run_group unixbench 150
run_group libcbench 1200
run_group iozone 300
mapfile -t lm < <(python3 -c 'import json,sys;print(*[x["id"] for x in json.load(open("manifest.json"))["lmbench-"+sys.argv[1]] if x["id"]!="lat_fs"],sep="\n")' "$lib")
run_group lmbench 360 "${lm[@]}"
python3 -u "$scripts/run.py" "lmbench-$lib" "$tag-lmbench-$lib-fs" setup-mkdir lat_fs --timeout 620 --kernel "$kernel"
echo "FINISH $lib $(date -u)"
