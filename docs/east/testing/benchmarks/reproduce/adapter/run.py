"""把原始 ELF 和命令清单交给来宾，主机只负责准备输入、收集串口和判分。"""

import argparse
import hashlib
import json
import mmap
import os
import re
import struct
import subprocess as sp
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
root = Path(os.environ["OSCOMP_HOME"]).resolve()
sys.path.insert(0, str(root / "tools"))
os.chdir(root)


def sha(b):
    return hashlib.sha256(b).hexdigest()


def archive_address(kernel):
    marker = b"AhaCore-LTP-addr"
    index = kernel.find(marker)
    if index < 0:
        return 0x98000000
    address = struct.unpack_from("<Q", kernel, index + len(marker))[0]
    if address % 4096 or address < 0x88000000 or address + 0x18000000 > 0xBFE00000:
        raise ValueError(f"Invalid archive address in the kernel: {address:#x}")
    return address


def interp(b):
    """从 ELF 程序头读解释器，仅在动态段声明依赖时加载。"""
    if b[:4] != b"\x7fELF":
        return ""
    off = struct.unpack_from("<Q", b, 32)[0]
    ents, count = struct.unpack_from("<HH", b, 54)
    name = ""
    needed = False
    for j in range(count):
        t, _, pos, _, _, n, _, _ = struct.unpack_from("<II6Q", b, off + ents * j)
        if t == 3:
            name = b[pos : pos + n].rstrip(b"\0").decode()
        if t == 2:
            for k in range(pos, pos + n, 16):
                tag, val = struct.unpack_from("<QQ", b, k)
                if tag == 0:
                    break
                if tag == 1:
                    needed = True
    return name if needed else ""


def pack(
    out, group, items, unix_data=False, supply=None, exec_scripts=(),
    as_mib=None, full_ltp=False, basic_shell=False,
):
    # 清单保存来宾路径、工作目录和原始参数，宿主机不解释 shell 命令。
    suite, lib = group.rsplit("-", 1)
    base = (root / "image" / lib).resolve()
    prefix = "@!" if basic_shell else "@" if items[0]["id"] == "@script" else ""
    commands = [prefix + group]
    paths = {}
    for row in items:
        fields = [
            row["id"],
            row.get("prefix", ""),
            row.get("label", row["id"]),
            row["cwd"] + "\0",
            row["argv"][0] + "\0",
            "\0".join(row["argv"]) + "\0",
        ]
        assert all("\n" not in a and "\x1e" not in a for a in fields), fields
        commands.append("\x1e".join(fields))
    for p in sorted(base.iterdir()):
        if p.is_file() and (
            not p.read_bytes().startswith(b"\x7fELF")
            or p.suffix == ".so"
            or any(p.name == Path(row["argv"][0]).name for row in items)
            or p.name
            in ("busybox", "hello", "lua", "entry-static.exe", "entry-dynamic.exe", "runtest.exe")
            or any(p.name in row["command"] for row in items)
            or suite in ["unixbench", "lmbench"]
            or items[0]["id"] == "@script"
        ):
            paths[f"/{lib}/{p.name}"] = p
    for p in (base / "lib").iterdir():
        if p.is_file():
            paths[f"/lib/{p.name}"] = paths[f"/{lib}/lib/{p.name}"] = p
    if lib == "musl":
        paths["/lib/ld-musl-riscv64-sf.so.1"] = base / "lib/libc.so"
        paths["/lib/ld-musl-riscv64.so.1"] = base / "lib/libc.so"
    for k in [
        "/bin/busybox",
        "/busybox",
        "/bin/sh",
        "/bin/ash",
        "/bin/ls",
        "/bin/sleep",
        "/bin/cat",
        "/bin/echo",
        "/bin/rm",
        "/bin/true",
        "/bin/false",
        "/bin/cp",
        "/bin/grep",
        "/bin/sort",
        "/bin/awk",
        "/bin/wc",
        "/bin/sed",
        "/bin/date",
        "/bin/mkdir",
        "/usr/bin/sort",
    ]:
        paths[k] = base / "busybox"
    if suite == "ltp":
        # 这些工具来自同一镜像中的 BusyBox，供 LTP 的 shell 测例调用。
        for name in (
            "basename", "chgrp", "chmod", "chown", "cmp", "cut", "dd", "df",
            "dirname", "du", "env", "expr", "find", "head", "kill", "ln",
            "md5sum", "mktemp", "mount", "mountpoint", "printf", "readlink",
            "realpath", "rmdir", "seq", "stat", "sync", "tail", "tar", "tee",
            "test", "timeout", "touch", "tr", "umount", "uname", "uniq",
            "unzip", "usleep", "which", "xargs", "yes",
        ):
            paths[f"/bin/{name}"] = base / "busybox"
    if unix_data:
        assert suite == "unixbench"
        extra = root / "tools/fixtures/unixbench/sort.src"
        assert (
            sha(extra.read_bytes())
            == "1feb22f7597b95f7e37f41c36bfe0b713f68cd37666b3125df01e01a875cdf81"
        )
        paths[f"/{lib}/sort.src"] = extra
    if suite == "lmbench":
        paths["/code/lmbench_src/bin/build/lmbench_all"] = base / "lmbench_all"
    if suite == "basic":
        for p in (base / "basic").iterdir():
            if p.is_file() and p.name != "text.txt":
                paths[f"/{lib}/basic/{p.name}"] = p
    if full_ltp:
        # 保留原脚本所遍历的整个目录，测试数据和辅助程序也按原路径提供。
        ltp = base / "ltp"
        if not (ltp / "testcases/bin").is_dir():
            raise FileNotFoundError(ltp / "testcases/bin")
        for p in sorted(ltp.rglob("*")):
            if p.is_file() and p.resolve().is_relative_to(base):
                paths[f"/{lib}/{p.relative_to(base)}"] = p
        paths["/bin/basename"] = base / "busybox"
    elif suite == "ltp":
        metadata = json.loads((base / "ltp/metadata/ltp.json").read_text())["tests"]
        # 原脚本扫描整个 bin 目录。这里只装入选测清单及其助手，不冒充全量 LTP。
        ltp_cases = items
        if items[0]["id"] == "@script":
            ltp_cases = json.loads((root / "manifest.json").read_text())[group]
            paths["/bin/basename"] = base / "busybox"
        for row in ltp_cases:
            p = (base / row["argv"][0]).resolve()
            for name in metadata.get(row["id"], {}).get("resource_files", []):
                # 部分 LTP 元数据保留了宏名，辅助程序与测例放在同一目录。
                if name == "TEST_APP":
                    name = row["id"] + "_child"
                q = (p.parent / name).resolve()
                if q.is_file() and q.parent == p.parent:
                    paths[f"/{lib}/" + str(q.relative_to(base))] = q
                    paths[f"/{lib}/" + q.name] = q
            if p.is_file() and p.is_relative_to(base):
                paths[f"/{lib}/" + str(p.relative_to(base))] = p
        for p in sorted((base / "ltp/testcases/data").rglob("*")):
            if p.is_file() and p.resolve().is_relative_to(base):
                paths[f"/{lib}/{p.relative_to(base)}"] = p
    if items[0]["id"] == "diagnostic" and "probe_elf" in items[0]:
        paths["/probe"] = Path(items[0]["probe_elf"])
    if supply:
        if group != "libctest-glibc":
            raise ValueError("glibc LibcTest only")
        extra = root / "followup16/lib/overlay"
        for section in (
            ["lib", "usr"] if supply == "both" else ["lib" if supply == "unwind" else "usr"]
        ):
            entries = sorted(p for p in (extra / section).rglob("*") if p.is_file())
            if not entries:
                raise FileNotFoundError(extra / section)
            for p in entries:
                name = "/" + str(p.relative_to(extra))
                if name in paths:
                    raise ValueError("Cannot replace " + name)
                paths[name] = p
    grants = set()
    for script in exec_scripts:
        path = f"/{lib}/{script}"
        # 只改变本次来宾目录项的执行位，原始脚本内容和工作区权限保持不变。
        if path not in paths or not paths[path].read_bytes().startswith(b"#!"):
            raise ValueError("Expected a packaged script with a shebang")
        grants.add(path)
    table = []
    hashes = {}
    disk_names = (
        {name for name in paths if name.startswith(f"/{lib}/ltp/")}
        if full_ltp else set()
    )
    header_size = 2 * 1024 * 1024 if full_ltp else 262144
    with (out / "archive").open("wb") as f, (
        (out / "assets.img").open("wb") if full_ltp else open(os.devnull, "wb")
    ) as disk:
        # 磁盘数据以扇区对齐，内存索引保留原始路径和文件长度。
        if full_ltp:
            disk.write(b"AhaCore-asset-v1".ljust(512, b"\0"))
        f.seek(header_size)
        unique = {}

        def add(name, data):
            h = sha(data)
            on_disk = name in disk_names
            key = (on_disk, h)
            if key not in unique:
                stream, align = (disk, 512) if on_disk else (f, 16)
                pos = stream.tell()
                unique[key] = f"disk:{pos}" if on_disk else pos
                stream.write(data)
                stream.write(b"\0" * (-len(data) % align))
            if name[0] == "/":
                hashes[name] = h
            table.append(f"{name}\t{unique[key]}\t{len(data)}\t{interp(data)}\n")

        for name, path in paths.items():
            if name in disk_names and path.stat().st_size:
                with path.open("rb") as source, mmap.mmap(
                    source.fileno(), 0, access=mmap.ACCESS_READ
                ) as data:
                    add(name, data)
            else:
                add(name, path.read_bytes())
        add(
            "@executable",
            "\n".join(
                k for k, v in paths.items() if k in grants or v.stat().st_mode & 0o111
            ).encode(),
        )
        add("@commands", "\n".join(commands).encode())
        if as_mib is not None:
            add("@rlimit-as", struct.pack("<Q", as_mib << 20))
        add("@random", os.urandom(1024 * 1024))

        assert f.tell() < 0x18000000
        header = "".join(table).encode()
        if len(header) + 16 > header_size:
            raise ValueError(f"Input index requires {len(header) + 16} bytes")
        f.seek(0)
        f.write(b"OSCRV002" + struct.pack("<Q", len(header)) + header)
    (out / "inputs.json").write_text(json.dumps(hashes, indent=2))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("group")
    ap.add_argument("name")
    ap.add_argument("ids", nargs="*")
    ap.add_argument("--timeout", type=float, default=10)
    ap.add_argument("--probe", action="store_true", help="单跑额外的 RV64 接口断言，不进入成绩")
    ap.add_argument("--diag", nargs=argparse.REMAINDER)
    ap.add_argument("--kernel", default=here / "target/kernel-rv")
    ap.add_argument("--direct", action="store_true")
    ap.add_argument("--script", action="store_true")
    ap.add_argument("--full-ltp", action="store_true", help="用只读输入盘运行完整 LTP 目录")
    ap.add_argument("--basic-shell", action="store_true", help="通过解释器运行 Basic 的原始子脚本")
    ap.add_argument("--native-qemu", action="store_true", help="使用本机 QEMU，记录版本")
    ap.add_argument("--manifest", type=Path, default=Path("manifest.json"), help="逐项诊断清单")
    ap.add_argument("--unix-data", action="store_true")
    ap.add_argument("--no-score", action="store_true")
    ap.add_argument("--supply", choices=["unwind", "locale", "both"])
    ap.add_argument("--prepare-exec", action="store_true")
    ap.add_argument("--exec-script", action="append", default=[])
    ap.add_argument("--as-mib", type=int, help="诊断用的每进程地址空间上限，单位 MiB")
    args = ap.parse_args()
    if args.basic_shell and (
        not args.script or args.group not in ("basic-musl", "basic-glibc")
        or args.exec_script or args.ids or args.diag or args.probe
    ):
        ap.error("--basic-shell 只与 Basic 原脚本模式一起使用")
    if args.full_ltp and (
        not args.group.startswith("ltp-") or not args.script or args.ids or args.diag or args.probe
    ):
        ap.error("--full-ltp 仅用于完整 LTP 原脚本")
    if args.as_mib is not None and not 0 < args.as_mib < (1 << 44):
        ap.error("--as-mib 必须是可用 64 位字节数表示的正整数")
    if args.script and args.manifest != Path("manifest.json"):
        ap.error("原脚本运行使用默认清单")
    m = json.loads(args.manifest.read_text())[args.group]
    items = [x for x in m if not args.ids or x["id"] in args.ids]
    if args.probe:
        if args.diag or args.script or args.ids or args.direct:
            ap.error("独立接口断言不能与测例混跑")
        args.diag = ["/probe"]
    if args.diag:
        items = [
            dict(id="diagnostic", cwd=m[0]["cwd"], command=" ".join(args.diag), argv=args.diag)
        ]
    if args.probe:
        items[0]["probe_elf"] = str(here / "target/probe")
    if args.script:
        suite, lib = args.group.rsplit("-", 1)
        if suite == "ltp" and args.ids:
            ap.error("LTP 原脚本统一运行选测目录，不支持同时指定测例")
        if suite not in [
            "ltp",
            "basic",
            "busybox",
            "lua",
            "libctest",
            "libcbench",
            "lmbench",
            "iozone",
            "unixbench",
            "cyclictest",
            "iperf",
            "netperf",
        ]:
            raise ValueError("Requires an explicit selection for this suite")
        cwd = "/" + lib
        if args.basic_shell:
            cwd += "/basic"
            argv = ["../busybox", "sh", "./run-all.sh"]
        else:
            argv = ["./busybox", "sh", "./" + suite + "_testcode.sh"]
        items = [
            dict(
                id="@script",
                cwd=cwd,
                command=" ".join(argv),
                argv=argv,
            )
        ]
    if args.prepare_exec:
        if not args.group.startswith("lmbench-") or [i["id"] for i in items] != ["lat_proc-exec"]:
            raise ValueError("Use with lmbench-<libc> lat_proc-exec")
        items.insert(0, next(i for i in m if i["id"] == "setup-cp"))
    if args.direct:
        for row in items:
            row["argv"] = row.get("direct_argv", row["argv"])
    assert items and (
        args.diag or not args.ids or len(items) == len(args.ids) + int(args.prepare_exec)
    )
    if not re.fullmatch(r"[a-zA-Z0-9_-][a-zA-Z0-9._-]*", args.name):
        ap.error("invalid run name")
    binary = Path(args.kernel).read_bytes()
    kh = sha(binary)
    address = archive_address(binary)
    out = Path("results") / args.name
    out.mkdir(parents=True)
    try:
        pack(
            out, args.group, items, args.unix_data, args.supply, args.exec_script,
            args.as_mib, args.full_ltp, args.basic_shell,
        )
    except BaseException:
        (out / "archive").unlink(missing_ok=True)
        (out / "assets.img").unlink(missing_ok=True)
        raise
    (out / "selected.json").write_text(json.dumps(items, indent=2))
    (out / "params.json").write_text(
        json.dumps(
            dict(
                group=args.group,
                selected=[x["id"] for x in items],
                kernel=kh,
                archive_address=address,
                disk=sha(Path("bin/large-disk.img").read_bytes()),
                limit=args.timeout,
                script=args.script,
                full_ltp=args.full_ltp,
                basic_shell=args.basic_shell,
                native_qemu=args.native_qemu,
                unix_data=args.unix_data,
                exec_scripts=args.exec_script,
                supply=args.supply,
                prepare_exec=args.prepare_exec,
                as_mib=args.as_mib,
                diagnostic=bool(
                    args.as_mib is not None
                    or args.supply
                    or args.prepare_exec
                    or args.diag
                    or args.direct
                    or args.unix_data
                    or args.exec_script
                    or args.basic_shell
                    or args.manifest != Path("manifest.json")
                ),
            )
        )
    )
    (out / "kernel-rv").write_bytes(binary)
    try:
        if args.native_qemu:
            sp.run([sys.executable, str(here / "vm.py"), str(out)], check=True)
        else:
            sp.run(
                [
                    "sudo", "-n", "docker", "run", "--rm", "--network", "none",
                    "-e", "TMPDIR=/tmp", "--cpus=1",
                    "--mount", f"type=bind,src={here}/vm.py,dst=/guest-vm.py,readonly",
                    "--pids-limit=64", "--memory=1600m",
                    "--mount", f"type=bind,src={root},dst=/test,readonly",
                    "--mount", f"type=bind,src={out.resolve()},dst=/test/{out}",
                    "--workdir", "/test",
                    "--user", f"{os.getuid()}:{os.getgid()}",
                    "oj-grader-lab4:8.2.2", "python3", "/guest-vm.py", str(out),
                ],
                cwd=root,
                check=True,
            )
    finally:
        (out / "archive").unlink(missing_ok=True)
        (out / "assets.img").unlink(missing_ok=True)
        (out / "kernel-rv").unlink(missing_ok=True)
    info = json.loads((out / "run.json").read_text())
    if info["qemu_exit"] and not info.get("timeout"):
        raise SystemExit(f"QEMU exited {info['qemu_exit']}: {out}/serial.log")
    if args.probe:
        lines = (out / "serial.log").read_bytes().splitlines()
        if f"@@END {args.group} diagnostic 0".encode() not in lines:
            raise SystemExit(f"独立接口检查失败 {out}/serial.log")
    if args.as_mib is not None:
        marker = f"@@RLIMIT_AS {args.as_mib << 20}".encode()
        with (out / "serial.log").open("rb") as log:
            if not any(line.rstrip() == marker for line in log):
                raise SystemExit(f"来宾未确认地址空间上限 {out}/serial.log")
    if args.script and not args.no_score:
        from score import run_judge, sections

        lines = (out / "serial.log").read_bytes().decode(errors="replace").splitlines()
        if args.full_ltp:
            bin_dir = root / "image" / lib / "ltp/testcases/bin"
            expected = {
                path.name for path in bin_dir.iterdir()
                if path.is_file() and not path.name.startswith(".")
            }
            started = {
                line.removeprefix("RUN LTP CASE ")
                for line in lines if line.startswith("RUN LTP CASE ")
            }
            finished = {
                match[1] for line in lines
                if (match := re.fullmatch(r"FAIL LTP CASE (.+) : \d+", line))
            }
            (out / "ltp-coverage.json").write_text(
                json.dumps(
                    dict(
                        expected=len(expected),
                        started=len(started),
                        finished=len(finished),
                        not_started=sorted(expected - started),
                        interrupted=sorted(started - finished),
                    ),
                    indent=2,
                )
            )
            if expected != started or expected != finished or info.get("timeout"):
                raise SystemExit(f"Incomplete LTP coverage: {out}/ltp-coverage.json")
        errors = []
        sec = sections(lines, {args.group: m}, errors).get(args.group)
        if not sec or not sec["ended"] or errors:
            raise SystemExit(f"Script interrupted {errors}: {out}/serial.log")
        body = lines[sec["start"] : sec["stop"]]
        raw, state = run_judge(
            Path("judge") / ("judge_" + args.group + ".py"), body, out / "official"
        )
        if suite in ("cyclictest", "netperf", "iperf"):
            sp.run([sys.executable, "tools/score.py", str(out)], check=True)
        print(
            args.group,
            state,
            len(raw),
            sum(x.get("pass", 0) for x in raw),
            sum(x.get("all", x.get("total", 0)) for x in raw),
        )
        return
    if not args.no_score and not args.diag:
        sp.run([sys.executable, "tools/score.py", str(out)], check=True)


if __name__ == "__main__":
    main()
