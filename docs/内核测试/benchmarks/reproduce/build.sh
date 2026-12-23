#!/bin/bash
set -eu
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PWD/tools/usr/bin:$PATH" CARGO_NET_OFFLINE=true RUSTUP_TOOLCHAIN=nightly-2024-05-02
mkdir -p out
pages=${1:-256}
shift || true
for sys in "$@";do
 base=0; ld=user.ld
 dir=$sys
 case $sys in
  xv6) flags=-DXV;;
  linux) flags=-DLINUX;base=0x10000; ld=linux.ld;;
  rc9*) flags=-DRC9;dir=rc9;;
  rc5) flags=-DRC5;;
  mm*) flags=-DMM;dir=mm;;
  aha*) flags=-DAHA;dir=aha;;
 esac
 out=$PWD/out/$sys-$pages
 riscv64-unknown-elf-gcc -march=rv64gc -mabi=lp64d -O2 -mcmodel=medany -mno-relax -msmall-data-limit=0 -ffreestanding -nostdlib -static -Wl,--defsym=BASE=$base,-T,$ld,-z,max-page-size=4096 -DPAGES=$pages $flags bench.c -o "$out.elf"
 case $dir in
  rc5|aha|mm)
    mkdir -p $dir/user/build/elf
    cp "$out.elf" "$dir/user/build/elf/ch5b_initproc.elf"
    (cd $dir/os; export SCHED_ALGO=mlfq COW_MODE=cow UTCORE_IO_MODE=C
    case $sys in mm-rr) export SCHED_ALGO=rr;; mm-stride) export SCHED_ALGO=stride;; mm-eager) export COW_MODE=eager;; aha-A) export UTCORE_IO_MODE=A;; aha-B) export UTCORE_IO_MODE=B;;esac
    cargo build --release; riscv64-unknown-elf-objcopy -O binary target/riscv64gc-unknown-none-elf/release/os "$out.bin");;
  xv6) (cd xv6; cp "$out.elf" user/_init; mkfs/mkfs "$out.img" user/_init);;
  rc9) mkdir -p src app; touch src/initproc.rs; cp "$out.elf" app/initproc
    rc9/easy-fs-fuse/target/release/easy-fs-fuse -s src/ -t app/; mv app/fs.img "$out.img";;
  linux) python3 init.py "$out";;
 esac
done
