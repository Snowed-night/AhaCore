"""使用临时 easy-fs 镜像验证 QEMU 中的目录与重启持久化。"""
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

from qemu import ROOT, run_tests


if __name__ == "__main__":
    with TemporaryDirectory(prefix="utcore-fs-") as temp:
        image_root = Path(temp)
        empty = image_root / "empty"
        empty.mkdir()
        subprocess.run(
            ["cargo", "run", "--manifest-path", str(ROOT / "easy-fs-fuse/Cargo.toml"),
             "--", "-s", str(empty) + "/", "-t", str(image_root) + "/"],
            check=True,
        )
        disk = image_root / "fs.img"
        run_tests((
            ("ch5b_fs_write", "FS_WRITE PASS"),
            ("ch5b_fs_extensions", "FS_EXTENSIONS PASS"),
        ), disk=disk)
        run_tests((("ch5b_fs_read", "FS_READ PASS"),), disk=disk, rebuild=False)
