"""Package the whitelisted Rust files from each configured student revision."""

import argparse
from io import BytesIO
from pathlib import Path
import subprocess
from tempfile import NamedTemporaryFile
import zipfile

from course import HERE, artifact_name, catalogue, permits, resolve


def git_start(lab):
    grader = lab["grader"]
    repo = grader["base_repo"]
    return ["git", "-c", f"safe.directory={repo}", "-C", repo], grader["base_commit"]


def starter_files(lab):
    git, revision = git_start(lab)
    paths = subprocess.check_output([*git, "ls-tree", "-r", "--name-only", revision],
                                    text=True, encoding="utf-8").splitlines()
    selected = [path for path in paths if permits(lab, path)]
    missing = set(lab["required_files"]) - set(selected)
    if missing:
        raise ValueError(f"{lab['key']} 起点缺少 {sorted(missing)}")
    return {path: subprocess.check_output([*git, "show", f"{revision}:{path}"])
            for path in selected}


def starter(lab, outdir):
    files = starter_files(lab)
    name = artifact_name(lab)
    outdir.mkdir(parents=True, exist_ok=True)
    with NamedTemporaryFile(dir=outdir, prefix=name + "-", delete=False) as file:
        temp = Path(file.name)
    try:
        with zipfile.ZipFile(temp, "w", compression=zipfile.ZIP_DEFLATED) as bundle:
            for path, content in files.items():
                bundle.writestr(path, content)
        temp.chmod(0o644)
        temp.replace(outdir / f"{name}.zip")
    finally:
        temp.unlink(missing_ok=True)
    print(f"{lab['key']}: {len(files)} files ({lab['grader']['base_commit'][:8]})")


def include_sources(bundle, repo, revision, paths, prefix=""):
    contents = subprocess.check_output([
        "git", "-c", f"safe.directory={repo}", "-C", str(repo), "archive", "--format=zip",
        revision, "--", *paths,
    ])
    with zipfile.ZipFile(BytesIO(contents)) as source:
        for entry in source.infolist():
            if entry.is_dir() or entry.filename == "UTtests/_run_suite.py":
                continue
            entry.filename = prefix + entry.filename
            bundle.writestr(entry, source.read(entry.orig_filename))


def judge_bundle(lab, outdir):
    """Distribute a runnable workspace, including the pinned user submodule."""
    info = lab["grader"]
    repo = Path(info["judge_repo"])
    revision = info["judge_commit"]
    git = ["git", "-c", f"safe.directory={repo}", "-C", str(repo)]
    submodule = subprocess.check_output([*git, "rev-parse", revision + ":user"], text=True).strip()
    entries = subprocess.check_output([*git, "ls-tree", "--name-only", revision], text=True).splitlines()
    include = [name for name in entries if name in {
        "UTtests", "Makefile", "Makefile.judge", "os", "bootloader", "rust-toolchain.toml", "easy-fs",
        "easy-fs-fuse", "third_party", "LICENSE", ".gitignore", ".cargo"
    }]
    name = artifact_name(lab)
    with NamedTemporaryFile(dir=outdir, prefix=name, delete=False) as handle:
        temp = Path(handle.name)
    try:
        with zipfile.ZipFile(temp, "w", compression=zipfile.ZIP_DEFLATED) as bundle:
            include_sources(bundle, repo, revision, include)
            include_sources(bundle, repo / "user", submodule, [], "user/")
        temp.chmod(0o644)
        temp.replace(outdir / f"{name}-judge.zip")
    finally:
        temp.unlink(missing_ok=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--lab")
    parser.add_argument("--output", type=Path, default=HERE / "starters")
    args = parser.parse_args()
    for lab in [resolve(args.lab)] if args.lab else catalogue():
        if lab["enabled"] and lab.get("grader"):
            starter(lab, args.output)
            if lab["grader"].get("judge_commit"):
                judge_bundle(lab, args.output)
