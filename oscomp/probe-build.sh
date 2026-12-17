#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")"
mkdir -p target
rustc --edition=2021 --target riscv64gc-unknown-none-elf -C panic=abort \
    -C opt-level=2 -C relocation-model=static -C link-arg=--no-relax \
    -C link-arg=-Ttext=0x20000 probe.rs -o target/probe
