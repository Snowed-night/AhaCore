"""将 AhaCore 的用户态测例临时交给上游的用户程序构建流程。"""

import subprocess
import sys
from pathlib import Path


TEST_DIR = Path(__file__).resolve().parent


def build_user(command):
    """构建课程与自有测例，并清理临时加入子模块的源码。"""
    user_dir = TEST_DIR.parent / "user"
    if not (user_dir / "Makefile").is_file():
        raise SystemExit("请先运行 git submodule update --init")
    staged = []
    try:
        for source in sorted((TEST_DIR / "user").glob("*.rs")):
            destination = user_dir / "src" / source.name
            if source.name != "eval_abi.rs":
                destination = user_dir / "src" / "bin" / source.name
            try:
                with destination.open("xb") as target:
                    staged.append(destination)
                    target.write(source.read_bytes())
            except FileExistsError:
                raise SystemExit(f"已有同名用户程序：{destination}") from None
        return subprocess.run(command).returncode
    finally:
        for destination in staged:
            destination.unlink()


if __name__ == "__main__":
    sys.exit(build_user(sys.argv[1:]))
