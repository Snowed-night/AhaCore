"""Watch only permitted Rust sources, then check and grade a debounced batch."""

from contextlib import contextmanager
import json
import os
from pathlib import Path
import select
import signal
import stat
import subprocess
import sys
from tempfile import TemporaryDirectory
import time

from .comment_trigger import added, triggers
from .hints import select as select_items, show_hint
from .renderer import render_triggers

POLL = 0.4
DEBOUNCE = 0.5


def snapshot(root, lab):
    stamps = {}
    for rule in lab["required_files"] + lab.get("optional_files", []):
        if not rule.endswith(".rs"):
            continue
        for path in root.glob(rule):
            try:
                info = os.stat(path, follow_symlinks=False)
            except FileNotFoundError:
                continue  # An editor can replace the file between glob and stat.
            if stat.S_ISREG(info.st_mode):
                stamps[path.relative_to(root).as_posix()] = (
                    info.st_mtime_ns, info.st_size, info.st_ino
                )
    return stamps


def affected(lab, paths):
    prefixes = [prefix for rule, names in lab["local_watch_map"].items()
                if any(path == rule or rule.endswith("/") and path.startswith(rule)
                       for path in paths)
                for prefix in names]
    return select_items(lab, prefixes)


class History:
    """Keep failures outside the most recent partial run and forget repaired ones."""

    def __init__(self, lab):
        self.lab = lab
        self.failed = {}
        self.levels = {}

    def update(self, items):
        for item in reversed(items):
            key = item["id"]
            self.failed.pop(key, None)
            if item["status"] == "FAIL":
                self.failed[key] = item.get("reason") or ""
            else:
                self.levels.pop(key, None)

    def next_hint(self, path):
        candidates = affected(self.lab, [path])
        for key in reversed(self.failed):
            if key in candidates:
                level = min(3, self.levels.get(key, 0) + 1)
                self.levels[key] = level
                return key, level, self.failed[key]
        return None


EXPLANATIONS = {
    "E0308": "类型不匹配，请比较期望类型与实际类型。",
    "E0425": "找不到名称，请核对拼写和作用域。",
    "E0432": "导入失败，请核对模块路径和可见性。",
    "E0382": "值已移动，请检查所有权转移后对该值的访问。",
    "E0499": "可变借用发生重叠，请缩短前一次借用的作用域。",
    "E0502": "可变与不可变借用发生冲突，请检查借用结束的位置。",
    "E0599": "找不到方法或关联项，请检查接收者类型及 trait 导入。",
}


def first_error(output, crate):
    """Prefer the first rustc diagnostic over Cargo's final generic summary."""
    fallback = []
    for line in output.splitlines():
        if not line.startswith("{"):
            if line.strip():
                fallback.append(line)
            continue
        entry = json.loads(line)
        if entry.get("reason") != "compiler-message":
            continue
        message = entry["message"]
        if message["level"] != "error":
            continue
        code = (message.get("code") or {}).get("code", "")
        explanation = EXPLANATIONS.get(code, "请先修复以下编译错误，再保存重试。")
        span = next((s for s in message["spans"] if s["is_primary"]), None)
        position = ""
        if span:
            path = Path(os.path.normpath(os.path.join(crate, span["file_name"]))).as_posix()
            position = f"{path}:{span['line_start']}:{span['column_start']} "
        return f"{position}{code} {explanation}\n{message['message']}"
    return "构建未完成，请检查工具链和依赖。\n" + "\n".join(fallback[-10:])


def cancel(process):
    """Kill the whole session's process group, even if its leader exits on TERM."""
    try:
        os.killpg(process.pid, signal.SIGTERM)
        try:
            process.wait(timeout=0.3)
        except subprocess.TimeoutExpired:
            pass
        os.killpg(process.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    process.wait()


def check_and_grade():
    """Run setup, cargo and the grader in one cancellable process group."""
    from .workspace import ensure_check_input, exclusive, prepare

    root = Path.cwd()
    lab = json.loads((root / "UTtests/lab.json").read_text(encoding="utf-8"))
    crate = lab["local"]["crate"]
    os.environ.pop("CARGO_TARGET_DIR", None)
    print("正在运行 cargo check…", flush=True)
    with exclusive(root, lab):
        work = prepare(root, lab)
        ensure_check_input(work)
        check = subprocess.run(
            ["cargo", "check", "--offline", "--message-format=json"],
            cwd=work / crate, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
            encoding="utf-8", errors="replace",
        )
    if check.returncode:
        diagnostic = first_error(check.stdout, crate)
        if sys.stderr.isatty() and "NO_COLOR" not in os.environ:
            diagnostic = f"\033[1;31m{diagnostic}\033[0m"
        print(f"编译失败，已停止评测。{diagnostic}", file=sys.stderr)
        return 1
    if len(sys.argv) == 1:
        print("编译通过。该路径没有关联用例，按 a 可全量评测。")
        return 0
    print("编译通过，开始评测。", flush=True)
    os.execv(sys.executable, [sys.executable, "-B", "-m", "UTtests.judge", *sys.argv[1:]])


def launch(root, lab, items, result):
    args = [sys.executable, "-B", "-m", "UTtests.judge.watcher"]
    if items is None or items:
        args += ["--lab", lab["key"]]
        args += ["--all"] if items is None else ["--only", *items]
        args += ["--json", str(result)]
    return subprocess.Popen(args, cwd=root, stdin=subprocess.DEVNULL, start_new_session=True)


class Monitor:
    def __init__(self, root, lab, result):
        self.root = root
        self.lab = lab
        self.result = result
        self.process = None
        self.deadline = None
        self.dirty = set()
        self.history = History(lab)
        self.load(root / "local_grade.json")
        self.stamps = snapshot(root, lab)
        self.comments = {path: self.read(path) for path in self.stamps}
        self.waiting = {}
        self.pending_triggers = []

    def load(self, path):
        try:
            grade = json.loads(path.read_text(encoding="utf-8"))
            if grade["lab_key"] == self.lab["key"]:
                self.history.update(grade["items"])
        except FileNotFoundError:
            return
        except (ValueError, KeyError, TypeError) as error:
            print(f"无法读取上次成绩 {path}，本轮不使用该记录。{error}", file=sys.stderr)

    def read(self, path):
        try:
            return triggers((self.root / path).read_text(encoding="utf-8", errors="replace"))
        except FileNotFoundError:
            return []

    def cancel(self):
        if self.process is not None:
            cancel(self.process)
            self.process = None
            print("已取消上一轮评测。", flush=True)

    def scan(self, now):
        current = snapshot(self.root, self.lab)
        changed = {path for path in current.keys() | self.stamps.keys()
                   if current.get(path) != self.stamps.get(path)}
        if not changed:
            return
        self.cancel()
        self.dirty.update(changed)
        self.deadline = now + DEBOUNCE
        self.stamps = current
        for path in sorted(changed):
            commands = self.read(path)
            new = added(self.comments.get(path, []), commands)
            self.comments[path] = commands
            if not any(not cmd.item_id for cmd in commands):
                self.waiting.pop(path, None)
            for command in new:
                if command.item_id:
                    entry = {"item_id": command.item_id, "level": command.level, "source": path}
                    self.pending_triggers.append(entry)
                    show_hint(self.root, self.lab, command.item_id, command.level)
                elif hint := self.history.next_hint(path):
                    entry = {"item_id": hint[0], "level": hint[1], "reason": hint[2], "source": path}
                    self.pending_triggers.append(entry)
                    show_hint(self.root, self.lab, *hint)
                else:
                    self.waiting[path] = self.waiting.get(path, 0) + 1

    def advance(self, now, full=False):
        if self.process is not None and self.process.poll() is not None:
            if self.process.returncode == 0:
                self.load(self.result)
                replayed = list(self.pending_triggers)
                self.pending_triggers.clear()
                for path, count in self.waiting.items():
                    for _ in range(count):
                        if hint := self.history.next_hint(path):
                            replayed.append({"item_id": hint[0], "level": hint[1], "reason": hint[2], "source": path})
                        else:
                            print(f"{path} 暂无失败用例。可用 //? 加用例编号查看提示。", flush=True)
                            break
                self.waiting.clear()
                self.dirty.clear()
                # Re-render triggered //? hints at the very bottom so grading output never scrolls them off screen.
                if replayed:
                    render_triggers(self.root, self.lab, replayed)
            self.process = None
        if full or self.deadline is not None and now >= self.deadline:
            # The 500 ms deadline falls between regular polls. Check for late saves.
            self.scan(now)
            if not full and now < self.deadline:
                return
            self.cancel()
            self.deadline = None
            self.result.unlink(missing_ok=True)
            items = None if full else affected(self.lab, self.dirty)
            label = "全量评测" if full else "已保存 " + "、".join(sorted(self.dirty))
            print(label, flush=True)
            self.process = launch(self.root, self.lab, items, self.result)


@contextmanager
def keyboard():
    import termios
    import tty

    fd = sys.stdin.fileno()
    saved = termios.tcgetattr(fd) if os.isatty(fd) else None
    inputs = [fd]

    def read(delay):
        if not select.select(inputs, [], [], delay)[0]:
            return b""
        data = os.read(fd, 64)
        if not data:
            inputs.clear()  # Keep watching when launched without an interactive terminal.
        return data.lower()

    try:
        if saved:
            tty.setcbreak(fd)
        yield read
    finally:
        if saved:
            termios.tcsetattr(fd, termios.TCSADRAIN, saved)


def watch(root: Path, lab: dict) -> int:
    def stop(signum, frame):
        raise KeyboardInterrupt

    with TemporaryDirectory(prefix="ahacore-watch-") as tmp, keyboard() as read:
        session = Monitor(root, lab, Path(tmp) / "grade.json")
        previous = signal.signal(signal.SIGTERM, stop)
        try:
            print("保存 Rust 源码即可评测。按 a 全量评测，按 q 退出。"
                  " //? 是合法 Rust 注释，保存后可查看提示。", flush=True)
            scan_at = time.monotonic() + POLL
            while True:
                wake = min(scan_at, session.deadline or scan_at)
                key = read(max(0, wake - time.monotonic()))
                if b"q" in key:
                    return 0
                now = time.monotonic()
                session.advance(now, full=b"a" in key)
                if now >= scan_at:
                    session.scan(now)
                    scan_at = now + POLL
        except KeyboardInterrupt:
            return 0
        finally:
            signal.signal(signal.SIGTERM, previous)
            session.cancel()


if __name__ == "__main__":
    try:
        sys.exit(check_and_grade())
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"编译检查失败，已停止评测。{error}", file=sys.stderr)
        sys.exit(2)
