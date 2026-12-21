"""Collect course sources and package the exact revision used for local grading."""

from datetime import datetime, timezone
import json
from pathlib import Path
import platform
import re
import subprocess
from tempfile import NamedTemporaryFile
from zipfile import ZIP_DEFLATED, ZipFile

from UTtests.score_model import grade_hash, grader_hash, scores, source_hash

SOURCE_LIMIT = 512 * 1024
DOCUMENT_LIMIT = 2 * 1024 * 1024


def _read_text(root, name, limit):
    parts = name.split("/")
    if (len(name) > 512 or any(p in ("", ".", "..") for p in parts)
            or ":" in name or "\\" in name or any(ord(c) < 32 for c in name)):
        raise ValueError(f"提交路径不合法：{name!r}")
    path = root
    for part in parts:
        path = path / part
        if path.is_symlink():
            raise ValueError(f"提交路径不能包含符号链接：{name}")
    if not path.is_file():
        raise ValueError(f"请提交普通文件：{name}")
    with path.open("rb") as stream:
        data = stream.read(limit + 1)
    if len(data) > limit:
        raise ValueError(f"{name} 超过 {limit // 1024} KiB。")
    try:
        data.decode("utf-8")
    except UnicodeDecodeError as error:
        raise ValueError(f"文件必须使用 UTF-8：{name}") from error
    if b"\x00" in data:
        raise ValueError(f"文件含空字节：{name}")
    return data


def collect(root: Path, lab: dict) -> dict[str, bytes]:
    files = {}
    total = 0
    for rule in lab["required_files"] + lab.get("optional_files", []):
        if not rule.endswith(".rs"):
            continue
        for path in root.glob(rule):
            relative = path.relative_to(root)
            name = relative.as_posix()
            if name in files or {"target", ".git", "__pycache__"}.intersection(relative.parts):
                continue
            files[name] = _read_text(root, name, SOURCE_LIMIT)
            total += len(files[name])
            if len(files) > 128 or total > 6 * 1024 * 1024:
                raise ValueError("最多提交 128 个源码文件，合计不超过 6 MiB。")
    missing = [name for name in lab["required_files"] if name not in files]
    if missing:
        raise ValueError("缺少必需文件：" + "、".join(missing))
    return files


def _environment(raw):
    env = dict(raw.get("env", {}))
    if not env.get("cpu"):
        info = Path("/proc/cpuinfo")
        if info.is_file():
            with info.open(encoding="utf-8", errors="replace") as stream:
                env["cpu"] = next((line.partition(":")[2].strip() for line in stream
                                   if line.startswith("model name")), "")
        env["cpu"] = env.get("cpu") or platform.processor() or platform.machine()
    env["os"] = platform.platform()
    if not env.get("qemu"):
        try:
            version = subprocess.check_output(["qemu-system-riscv64", "--version"],
                                              text=True, timeout=3, stderr=subprocess.STDOUT)
            env["qemu"] = version.partition("\n")[0].strip()
        except (OSError, subprocess.SubprocessError):
            env["qemu"] = "unavailable"
    return env


def local_grade(root: Path, lab: dict, files: dict, raw: dict, full: bool) -> dict:
    if (raw.get("error") or raw.get("infrastructure_error")
            or raw.get("status") not in (None, "ok", "graded")
            or full and raw.get("is_full_run", True) is not True):
        raise ValueError("评测未完成，请检查评分日志。")
    grade = scores(raw, lab, full=full)
    if any(grade[key] != value for key, value in raw.items()):
        raise ValueError("评测结果与实验配置的分值不一致。")
    grade.update(mode="local", is_full_run=full, env=_environment(raw),
                 generated_at=datetime.now(timezone.utc).isoformat(timespec="seconds"),
                 source_sha256=source_hash(files),
                 grader_sha256=grader_hash(root / lab["local"]["script"]))
    grade["grade_json_sha256"] = grade_hash(grade)
    return grade


def pack(root: Path, lab: dict, files: dict, grade: dict) -> Path:
    key = lab["key"]
    if (not re.fullmatch(r"[a-z][a-z0-9_-]{1,31}", key) or grade.get("lab_key") != key
            or grade.get("mode") != "local" or grade.get("is_full_run") is not True):
        raise ValueError("只能打包当前实验的完整本地评测结果。")
    checksum = grade_hash(grade)
    if (checksum != grade.get("grade_json_sha256")
            or checksum != grade_hash(scores(grade, lab, full=True))):
        raise ValueError("成绩或分值校验失败，请重新评测。")
    if grade.get("source_sha256") != source_hash(files):
        raise ValueError("成绩与源码不匹配，请重新评测。")
    document = (json.dumps(grade, ensure_ascii=False, indent=2, allow_nan=False) + "\n").encode()
    if len(document) > DOCUMENT_LIMIT:
        raise ValueError("local_grade.json 超过 2 MiB。")
    report = f"reports/{key}.md"
    output = root / f"submit_{key}.zip"
    temp = NamedTemporaryFile(dir=root, delete=False)
    path = Path(temp.name)
    try:
        with temp, ZipFile(temp, "w", compression=ZIP_DEFLATED) as archive:
            for name, data in sorted(files.items()):
                archive.writestr(name, data)
            archive.writestr("local_grade.json", document)
        if collect(root, lab) != files or grader_hash(root / lab["local"]["script"]) != grade.get("grader_sha256"):
            raise ValueError("评测期间源码或评分脚本有修改，请重新评测。")
        path.replace(output)
    finally:
        path.unlink(missing_ok=True)
    print("提示：实验报告无需本地上传，请在评测平台提交详情页一键生成并下载 Word 报告。")
    print("源码中的 //? 是合法 Rust 注释，打包时会原样保留。如需清理，请删除后重新运行 make pack。")
    return output
