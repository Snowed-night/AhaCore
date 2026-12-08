"""使用临时 easy-fs 镜像验证 QEMU 中的目录与重启持久化。"""
import argparse
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

from qemu import ROOT, run_tests


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--extensions", action="store_true", help="同时验证第六关的文件链接和并发写入")
    args = parser.parse_args()
    write_cases = [("ch5b_fs_write", "FS_WRITE PASS")]
    read_cases = [("ch5b_fs_read", "FS_READ PASS")]
    if args.extensions:
        write_cases.append(("ch5b_fs_extensions", "FS_EXTENSIONS PASS"))
        read_cases.append(("ch5b_fs_extensions_read", "FS_EXTENSIONS_READ PASS"))

    with TemporaryDirectory(prefix="ahacore-fs-") as temp:
        image_root = Path(temp)
        empty = image_root / "empty"
        empty.mkdir()
        subprocess.run(
            ["cargo", "run", "--manifest-path", str(ROOT / "easy-fs-fuse/Cargo.toml"),
             "--", "-s", str(empty) + "/", "-t", str(image_root) + "/"],
            check=True,
        )
        disk = image_root / "fs.img"
        run_tests(write_cases, disk=disk)
        run_tests(read_cases, disk=disk, rebuild=False)
