"""验证 Lab3 起始分支的文件描述符和同步块设备。"""
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

from qemu import ROOT, run_tests


if __name__ == "__main__":
    with TemporaryDirectory(prefix="ahacore-flat-") as temp:
        root = Path(temp)
        source = root / "empty"
        source.mkdir()
        subprocess.run(
            ["cargo", "run", "--manifest-path", str(ROOT / "easy-fs-fuse/Cargo.toml"),
             "--", "-s", str(source) + "/", "-t", str(root) + "/"],
            check=True,
        )
        run_tests((("ch5b_flat_fs_probe", "FLAT_FS PASS"),), disk=root / "fs.img")
