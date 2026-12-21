"""启动单核 QEMU。交换盘由本次运行独占，工作盘和国赛镜像使用快照。"""

import json
import os
import select
import subprocess as sp
import sys
import time
from pathlib import Path

out = Path(sys.argv[1])
cfg = json.loads((out / "params.json").read_text())
# 与 Lab2 的 UTtests/test_vm.py 保持一致，槽 0 只存交换盘签名。
swap = out / "swap.img"
with swap.open("xb") as disk:
    disk.write(b"AhaCore-SWAP-v1")
    disk.truncate(2049 * 4096)
cmd = [
    "qemu-system-riscv64",
    "-machine",
    "virt",
    "-kernel",
    str(out / "kernel-rv"),
    "-m",
    os.getenv("CROSS_GUEST_RAM", "1G"),
    "-nographic",
    "-smp",
    "1",
    "-bios",
    "default",
    "-no-reboot",
    "-global",
    "virtio-mmio.force-legacy=true",
    "-rtc",
    "base=utc",
    "-drive",
    f"file={swap},if=none,format=raw,id=swap,snapshot=on",
    "-device",
    "virtio-blk-device,drive=swap,bus=virtio-mmio-bus.0",
    "-drive",
    "file=bin/large-disk.img,if=none,format=raw,id=x1,snapshot=on",
    "-device",
    "virtio-blk-device,drive=x1,bus=virtio-mmio-bus.1",
    "-device",
    f"loader,file={out}/archive,addr={cfg.get('archive_address', 0x98000000):#x},force-raw=on",
]
if cfg.get("full_ltp"):
    cmd += [
        "-drive", f"file={out / 'assets.img'},if=none,format=raw,id=x0,readonly=on",
        "-device", "virtio-blk-device,drive=x0,bus=virtio-mmio-bus.2",
    ]
else:
    cmd += [
        "-drive", "file=contest.img,if=none,format=raw,id=x0,snapshot=on",
        "-device", "virtio-blk-device,drive=x0,bus=virtio-mmio-bus.2",
    ]
version = sp.check_output([cmd[0], "--version"], text=True).splitlines()[0]
start = time.monotonic()
limit = start + max(cfg["limit"], 10)
timeout = False
buf = b""
with (out / "serial.log").open("wb", buffering=0) as log, sp.Popen(
    cmd, stdin=sp.DEVNULL, stdout=sp.PIPE, stderr=sp.STDOUT
) as vm:
    while True:
        left = limit - time.monotonic()
        if left <= 0 or not select.select([vm.stdout], [], [], max(left, 0))[0]:
            timeout = True
            vm.terminate()
            break
        chunk = os.read(vm.stdout.fileno(), 65536)
        if not chunk:
            break
        log.write(chunk)
        prev = buf
        buf = (buf + chunk)[-512:]
        # 每条命令各自计时，串口持续输出不能延长单项限时。
        if b"@@BEGIN " in prev[-7:] + chunk and not cfg["script"]:
            limit = time.monotonic() + cfg["limit"]
        if log.tell() > 64 * 1024 * 1024:
            vm.terminate()
            cfg["output_limit"] = True
            break
    try:
        vm.wait(3)
    except sp.TimeoutExpired:
        vm.kill()
        vm.wait()
swap.unlink()
cfg.update(
    cmd=cmd,
    qemu_version=version,
    elapsed_s=round(time.monotonic() - start, 3),
    qemu_exit=vm.returncode,
    timeout=timeout,
)
(out / "run.json").write_text(json.dumps(cfg, indent=2))
print(out, cfg["qemu_exit"], timeout, cfg["elapsed_s"], flush=True)
