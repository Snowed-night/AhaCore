"""Skip the course's unconditional cargo clean when only kernel sources changed."""

import hashlib
import os
from pathlib import Path
import subprocess
import sys


def main():
    root = Path(__file__).resolve().parents[2]
    user = root / "user"
    original = root / "UTtests/build_user.py"
    stamp = user / "build/.inputs"
    digest = hashlib.sha256()
    digest.update(subprocess.check_output(["rustc", "-vV"], cwd=user))
    digest.update(repr((sys.argv[1:], os.getenv("RUSTFLAGS"), os.getenv("CARGO_ENCODED_RUSTFLAGS"))).encode())
    paths = [original, *user.glob("*"), *(user / "src").rglob("*"),
             *(user / ".cargo").rglob("*"), *(root / "UTtests/user").rglob("*")]
    for path in sorted(paths):
        if path.is_file():
            digest.update(os.fsencode(path.relative_to(root)) + bytes(1))
            digest.update(hashlib.sha256(path.read_bytes()).digest())
    key = digest.hexdigest()
    if stamp.is_file() and stamp.read_text() == key and any((user / "build/elf").glob("*.elf")):
        print("复用已构建的用户程序")
        return 0
    stamp.unlink(missing_ok=True)
    status = subprocess.call([sys.executable, str(original), *sys.argv[1:]])
    if status == 0:
        stamp.write_text(key)
    return status


if __name__ == "__main__":
    sys.exit(main())
