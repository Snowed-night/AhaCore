#!/usr/bin/env bash
# 单学生提交的沙箱评测流程。
#
#   /opt/oj/run_oj_grade.sh /out
#
# 环境变量：
#   SRC_DIR        学生提交根目录（只读挂载），默认 /src
#   WORK_DIR       工作区（应在 tmpfs 上），默认 /work/run
#                  （tmpfs 挂在 /work 上时，不能把挂载点本身删掉）
#   OJ_BASE        只读基座目录，默认 /opt/oj/base
#   OJ_OFFICIAL    官方源码树（提供官方 user/、bootloader/ 与预热 target）
#   BASELINE_JSON  同机基线指标，默认 $OJ_BASE/baseline_metrics.json
#   HARD_TIMEOUT   整个评测的硬超时（秒），默认 900
#
# 安全边界（必须由宿主机 docker run 提供，本脚本只做二次校验）：
#   --cpuset-cpus=<单核> --memory=2g --pids-limit=256 --network=none
#   --tmpfs /work:rw,size=2g,exec  -v <提交>:/src:ro  -v <结果>:/out:rw
#
# 步骤：复制提交 → 只读覆写基座 → 断网构建 → grade_lab1.py --oj → 导出
# grade.json（附 sha256 便于宿主机校验）。
set -euo pipefail

OUT_DIR="${1:-/out}"
SRC_DIR="${SRC_DIR:-/src}"
BASE_DIR="${OJ_BASE:-/opt/oj/base}"
OFFICIAL_DIR="${OJ_OFFICIAL:-/opt/oj/official}"
WORK_DIR="${WORK_DIR:-/work/run}"
BASELINE_JSON="${BASELINE_JSON:-$BASE_DIR/baseline_metrics.json}"
HARD_TIMEOUT="${HARD_TIMEOUT:-900}"

log() { printf '[oj] %s\n' "$*"; }

if [ ! -d "$SRC_DIR" ]; then
    log "ERROR: 提交目录不存在：$SRC_DIR"
    exit 2
fi
mkdir -p "$OUT_DIR"

log "submission : $SRC_DIR"
log "readonly   : $BASE_DIR"
log "official   : $OFFICIAL_DIR"
log "workdir    : $WORK_DIR"

# ---- 1. 把提交复制进工作区（不修改只读挂载） --------------------------------
rm -rf "$WORK_DIR"
mkdir -p "$WORK_DIR"
cp -a "$SRC_DIR/." "$WORK_DIR/"

# ---- 2. 官方组件强制覆写（防作弊矩阵核心） --------------------------------
# 2.1 只读基座：评测系统调用、帧计数、写回观测、构建开关透传
log "force-overwrite readonly base"
rm -rf "$WORK_DIR/os/src/eval"
cp -a "$BASE_DIR/os/src/eval"              "$WORK_DIR/os/src/eval"
cp -f "$BASE_DIR/os/src/mm/frame_allocator.rs" "$WORK_DIR/os/src/mm/frame_allocator.rs"
cp -f "$BASE_DIR/os/src/syscall/mod.rs"    "$WORK_DIR/os/src/syscall/mod.rs"
cp -f "$BASE_DIR/os/build.rs"              "$WORK_DIR/os/build.rs"
cp -f "$BASE_DIR/Makefile"                 "$WORK_DIR/Makefile"
cp -f "$BASE_DIR/os/Makefile"               "$WORK_DIR/os/Makefile"

# 2.2 测例与评测脚本：学生不得改判定逻辑
rm -rf "$WORK_DIR/UTtests"
cp -a "$BASE_DIR/UTtests" "$WORK_DIR/UTtests"

# 2.3 用户态库与 SBI 固件：防止用改过的 user_lib 伪造输出
rm -rf "$WORK_DIR/user" "$WORK_DIR/bootloader" "$WORK_DIR/rust-toolchain.toml"
cp -a "$OFFICIAL_DIR/user"       "$WORK_DIR/user"
cp -a "$OFFICIAL_DIR/bootloader" "$WORK_DIR/bootloader"
cp -a "$OFFICIAL_DIR/rust-toolchain.toml" "$WORK_DIR/rust-toolchain.toml"

# 2.4 预热编译缓存（官方 target 目录），显著缩短评测时间
if [ -d "$OFFICIAL_DIR/os/target" ]; then
    rm -rf "$WORK_DIR/os/target"
    cp -a "$OFFICIAL_DIR/os/target" "$WORK_DIR/os/target"
fi
if [ -d "$OFFICIAL_DIR/user/target" ]; then
    rm -rf "$WORK_DIR/user/target"
    cp -a "$OFFICIAL_DIR/user/target" "$WORK_DIR/user/target"
fi

# ---- 3. 断网可构建性自检 ---------------------------------------------------
export CARGO_NET_OFFLINE=true
export AHA_QEMU_TIMEOUT="${AHA_QEMU_TIMEOUT:-20}"

# ---- 4. 机评 ---------------------------------------------------------------
log "running grade_lab1.py --oj"
cd "$WORK_DIR"
set +e
timeout -k 10 "$HARD_TIMEOUT" python3 UTtests/grade_lab1.py --oj \
    --baseline-json "$BASELINE_JSON" \
    --output "$OUT_DIR/grade.json"
STATUS=$?
set -e
log "grade_lab1 exit status: $STATUS"

if [ ! -f "$OUT_DIR/grade.json" ]; then
    log "ERROR: 未生成 grade.json（评测崩溃或被超时终止）"
    printf '{"auto_score": 0, "auto_max": 95, "report_score": null, "report_max": 5, "total_score": 0, "items": [], "error": "grader_crashed", "status": %s}\n' \
        "$STATUS" > "$OUT_DIR/grade.json"
    exit 1
fi

# ---- 5. 追加摘要，便于宿主机校验 ------------------------------------------
python3 - "$OUT_DIR/grade.json" <<'PY'
import hashlib
import json
import sys

path = sys.argv[1]
raw = open(path, "rb").read()
data = json.loads(raw)
data["grade_json_sha256"] = hashlib.sha256(raw).hexdigest()
data["grader_status"] = "ok"
with open(path, "w", encoding="utf-8") as handle:
    json.dump(data, handle, ensure_ascii=False, indent=2)
    handle.write("\n")
print("[oj] auto_score =", data.get("auto_score"), "/", data.get("auto_max"))
PY

# 清理注入残留，保证工作区可重复使用
python3 UTtests/build_user.py --clean >/dev/null 2>&1 || true
log "done"
