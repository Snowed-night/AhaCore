#!/bin/bash
set -eu
cd "$(dirname "$0")"
export PATH="$HOME/.cargo/bin:$PWD/tools/usr/bin:$PATH" CARGO_NET_OFFLINE=true RUSTUP_TOOLCHAIN=nightly-2024-05-02
variant(){
 local d=$1 name=$2 flag=$3
 shift 3
 mkdir -p "$d/user/build/elf"
 riscv64-unknown-elf-gcc -march=rv64gc -mabi=lp64d -O2 -mcmodel=medany -mno-relax -msmall-data-limit=0 -ffreestanding -nostdlib -static -Wl,--defsym=BASE=0,-T,user.ld,-z,max-page-size=4096 -DPAGES=32 -D"$flag" extra.c -o "out/$name-32.elf"
 cp "out/$name-32.elf" "$d/user/build/elf/ch5b_initproc.elf"
 (cd "$d/os";env "$@" cargo build --release; riscv64-unknown-elf-objcopy -O binary target/riscv64gc-unknown-none-elf/release/os "../../out/$name-32.bin")
}
if [ "$1" = ipc ];then
 for m in block poll;do for c in slice byte;do variant ipc ipc-$m-$c IPC PIPE_MODE=$m PIPE_COPY=$c;done;done
elif [ "$1" = io ];then
 for mode in A B C;do variant aha aha-$mode IO UTCORE_IO_MODE=$mode;done
elif [ "$1" = sched ];then
 for alg in rr stride mlfq;do variant mm sched-$alg SCHED SCHED_ALGO=$alg COW_MODE=cow;done
elif [ "$1" = fs ];then
 for cache in fifo lru; do
  FS_CACHE=$cache cargo test --manifest-path fs/easy-fs/Cargo.toml --test lab3_perf perf_a_cache_observation -- --nocapture > "cache-$cache.log"
 done
fi
