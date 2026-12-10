"""将 AhaCore 的用户态测例临时交给上游的用户程序构建流程。

除 `eval_abi.rs` 之外的所有 `UTtests/user/*.rs` 都会注入到 `user/src/bin/`；
`eval_abi.rs` 是被各测例以 `#[path = "../eval_abi.rs"] mod eval_abi;` 引用的
**共享内联模块**，注入到 `user/src/`（而非 `bin/`，否则会被 cargo 当成独立
可执行文件编译）。构建结束后一律清理，保证 `user/` 子模块工作区干净。

若上一次构建被强杀（Ctrl-C、容器被 kill），注入的文件会残留。本脚本在注入前
会先做一次**自愈清理**：只删除与 `UTtests/user/` 下同名源文件逐字节一致的
残留文件，绝不触碰子模块自身的任何代码。

用法::

    python3 UTtests/build_user.py --clean   # 仅清理残留
    python3 UTtests/build_user.py make build BASE=2 UT_TESTS=1
"""

import subprocess
import sys
from pathlib import Path


TEST_DIR = Path(__file__).resolve().parent

# 被各测例以 #[path] 引用的共享模块，注入到 user/src/ 而不是 user/src/bin/。
SHARED_MODULES = {"eval_abi.rs"}


def _targets():
    """返回 [(注入源, 目标路径)]。"""
    user_dir = TEST_DIR.parent / "user"
    for source in sorted((TEST_DIR / "user").glob("*.rs")):
        if source.name in SHARED_MODULES:
            destination = user_dir / "src" / source.name
        else:
            destination = user_dir / "src" / "bin" / source.name
        yield source, destination


def clean_stale():
    """删除上一次构建残留的注入文件（仅当内容与源文件完全一致）。"""
    removed = []
    for source, destination in _targets():
        if not destination.exists():
            continue
        if destination.read_bytes() == source.read_bytes():
            try:
                destination.unlink()
                removed.append(destination.name)
            except FileNotFoundError:
                pass
    return removed


def build_user(command):
    """构建课程与自有测例，并清理临时加入子模块的源码。"""
    user_dir = TEST_DIR.parent / "user"
    if not (user_dir / "Makefile").is_file():
        raise SystemExit("请先运行 git submodule update --init")
    clean_stale()
    staged = []
    try:
        for source, destination in _targets():
            if destination.exists():
                if destination.read_bytes() == source.read_bytes():
                    # 上一次构建的残留（内容一致），复用即可，且不要归入 staged，
                    # 以免与并发构建互相删除对方的注入文件。
                    continue
                raise SystemExit(f"已有同名用户程序：{destination}")
            destination.parent.mkdir(parents=True, exist_ok=True)
            with destination.open("xb") as target:
                staged.append(destination)
                target.write(source.read_bytes())
        return subprocess.run(command).returncode
    finally:
        for destination in staged:
            try:
                destination.unlink()
            except FileNotFoundError:
                # 并发的 clean 已经删除了它，属正常情况。
                pass


if __name__ == "__main__":
    if sys.argv[1:] == ["--clean"]:
        removed = clean_stale()
        print(f"已清理 {len(removed)} 个残留注入文件")
        sys.exit(0)
    sys.exit(build_user(sys.argv[1:]))
