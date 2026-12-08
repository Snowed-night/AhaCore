"""检查三种 I/O 模式、描述符耗尽、同块读取合并及写后读。"""
import os
import re
import subprocess
from pathlib import Path
from tempfile import TemporaryDirectory

from qemu import ROOT, run_tests


def make_image(root):
    empty = root / "empty"
    empty.mkdir()
    subprocess.run(
        ["cargo", "run", "--manifest-path", str(ROOT / "easy-fs-fuse/Cargo.toml"),
         "--", "-s", str(empty) + "/", "-t", str(root) + "/"],
        check=True,
    )
    return root / "fs.img"


if __name__ == "__main__":
    os.environ["LOG"] = "DEBUG"
    counts = {}
    for mode in ("A", "B", "C"):
        os.environ["UTCORE_IO_MODE"] = mode
        with TemporaryDirectory(prefix=f"ahacore-io-{mode}-") as temp:
            disk = make_image(Path(temp))
            output = run_tests((("ch5b_fs_write", "FS_WRITE PASS"),), disk=disk)["ch5b_fs_write"]
            groups = [int(n) for n in re.findall(r"notify requests=(\d+)", output)]
            assert groups, output
            counts[mode] = (len(groups), sum(groups))
            if mode in ("A", "B"):
                assert max(groups) == 1, output
            else:
                assert max(groups) == 5, output
                assert "descriptor wait free=1 pending=" in output, output
                os.environ["UTCORE_IO_TEST"] = "1"
                result = run_tests((("ch5b_fs_parallel", "FS_PARALLEL PASS"),), disk=disk)["ch5b_fs_parallel"]
                coalesced = re.findall(r"coalesced block=(\d+)", result)
                assert coalesced, result
                assert any(len(re.findall(r"read submit block=" + n + r"\b", result)) == 1 for n in coalesced), result
                os.environ["UTCORE_IO_TEST"] = "fail"
                failed = run_tests((("ch5b_fs_fault", "FS_FAULT PASS"),), disk=disk)["ch5b_fs_fault"]
                assert "coalesced block=" in failed, failed
                os.environ["UTCORE_IO_TEST"] = "order"
                run_tests((("ch5b_fs_read_after_write", "FS_READ_AFTER_WRITE PASS"),), disk=disk)
                del os.environ["UTCORE_IO_TEST"]
    assert counts["A"][1] == counts["B"][1] == counts["C"][1], counts
    assert counts["C"][0] < counts["B"][0] == counts["A"][0], counts
    print("I/O mode: (notifications, requests)", counts)
