#!/usr/bin/env bash
# 在独立目录编译国赛入口，不把它复制到教学子模块。
set -euo pipefail
cd "$(dirname "$0")"
target=riscv64gc-unknown-none-elf
mkdir -p target/elf
RUSTFLAGS="-Clink-args=-T../user/src/linker.ld" \
    cargo build --locked --target "$target" --release --bin contest_runner
cp "target/$target/release/contest_runner" target/elf/contest_runner.elf
(
    cd ../os
    OSCOMP_RUNNER=1 cargo build --locked --release
)
cp "../os/target/$target/release/os" target/kernel-rv
sha256sum target/kernel-rv
