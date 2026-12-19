#!/usr/bin/env bash
# 镜像输入只读。新建工作盘时由 create_new 拒绝覆盖已有的测试成果。
set -euo pipefail
cd "$(dirname "$0")/.."
: "${OSCOMP_HOME:?请指定国赛数据目录}"
mkdir -p "$OSCOMP_HOME/bin"
cargo run --manifest-path easy-fs-fuse/Cargo.toml --release --bin oscomp_disk -- \
    "$OSCOMP_HOME/bin/large-disk.img" "$OSCOMP_HOME/image"
