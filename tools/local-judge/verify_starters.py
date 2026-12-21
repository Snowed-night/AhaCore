"""校验发布包的课程序号、评分入口、测例、提示与起始源码。"""

from hashlib import sha256
import json
from pathlib import Path
from zipfile import ZipFile

ROOT = Path(__file__).resolve().parent
STARTERS = ROOT / "starters"


def verify(number, key):
    branch = f"lab{number}"
    lab = json.loads((ROOT / "labs" / f"{key}.json").read_text(encoding="utf-8"))
    assert lab["course_branch"] == branch and lab["key"] == key
    script = f"UTtests/grade_{branch}.py"
    with ZipFile(STARTERS / f"{branch}-judge.zip") as full, ZipFile(STARTERS / f"{branch}.zip") as small:
        assert full.testzip() is None and small.testzip() is None
        config = json.loads(full.read("UTtests/lab.json"))
        assert all(config[k] == lab[k] for k in config)
        assert config["local"]["script"] == script
        for path in lab["required_files"]:
            assert path in small.namelist()
        for path in small.namelist():
            assert small.read(path) == full.read(path), path
        hints = lab["hints_file"]
        assert full.read(hints) == (ROOT / hints).read_bytes()
        for source in (ROOT / "UTtests/judge").glob("*.py"):
            assert full.read(source.relative_to(ROOT).as_posix()) == source.read_bytes()
        digest = sha256()
        for path in (script, "UTtests/gradelib.py", "UTtests/qemu.py"):
            data = full.read(path).replace(b"\r\n", b"\n")
            digest.update(len(data).to_bytes(8, "big"))
            digest.update(data)
        assert digest.hexdigest() in lab["grader"]["grader_sha256_allowlist"]
        scoring = lab["scoring"]
        ids = set(scoring["mandatory_items"]) | set(scoring["perf_items"]) | set(scoring["extra_items"])
        if number >= 3:
            for suite in ("REG", "PERF"):
                assert any(k.startswith(f"LAB{number}_{suite}.") for k in ids)
                assert not any(k.startswith(f"LAB{number-1}_{suite}.") for k in ids)
        print(branch, key, script, len(ids), "OK")


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit("请使用 python3 运行，勿启用 -O。")
    checks = (STARTERS / "SHA256SUMS.txt").read_text(encoding="utf-8").splitlines()
    assert len(checks) == 10
    assert checks == [f"{sha256(p.read_bytes()).hexdigest()}  {p.name}" for p in sorted(STARTERS.glob("*.zip"))]
    for number, key in enumerate(("proc", "mm", "ipc", "fs", "io"), 1):
        verify(number, key)
