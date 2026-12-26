"""Film the real `ph` in a pty and draw stills and animations with Pillow.

    uv run --with pyte --with pillow python site/media/record.py [scene ...]

`ph` comes from `PH=` or `ph` on PATH. Every run gets a throwaway HOME, XDG
folders and a small sample project; nothing of the real machine is shown.
Scenes with no argument: all of them. See `SCENES` at the bottom for names.
"""
import fcntl
import glob
import os
import random
import re
import select
import shutil
import signal
import struct
import subprocess
import sys
import tempfile
import termios
import time
from pathlib import Path

import pyte
from PIL import Image, ImageDraw, ImageFont

HERE = Path(__file__).resolve().parent
REAL_RUNTIME = Path("/Users/jenghis/code/parhelion/runtime")
ICONS_FONT = Path("/Users/jenghis/code/tools/glories/shots/SymbolsNerdFont-Regular.ttf")
FONT_DIR_CANDIDATES = ["~/Library/Fonts", "/Library/Fonts"]


def find_fonts():
    fonts = {}
    for d in FONT_DIR_CANDIDATES:
        for f in glob.glob(os.path.expanduser(d) + "/JetBrainsMono-*.ttf"):
            name = os.path.basename(f)
            if "Bold" in name and "Italic" in name:
                fonts.setdefault("bolditalic", f)
            elif "Bold" in name:
                fonts.setdefault("bold", f)
            elif "Italic" in name:
                fonts.setdefault("italic", f)
            elif "Regular" in name:
                fonts.setdefault("regular", f)
    return fonts


FONTS = find_fonts()


# ---------------------------------------------------------------------------
# The sample project: a small Python command-line tool, with git history and
# a couple of uncommitted changes, so Files, Git, Problems and folding all
# have something real to show.
# ---------------------------------------------------------------------------

def run(cmd, cwd, env):
    subprocess.run(cmd, cwd=cwd, env=env, check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


PROJECT_FILES = {
    "pyproject.toml": """\
[project]
name = "tasks"
version = "0.3.0"
description = "A small command-line task list"
requires-python = ">=3.10"

[tool.ruff]
line-length = 88
""",
    "README.md": """\
# tasks

A tiny command-line task list.

    python3 -m tasks add "Write the release notes"
    python3 -m tasks list
    python3 -m tasks done 1
""",
    "tasks/__init__.py": """\
\"\"\"A small command-line task list.\"\"\"

__version__ = "0.3.0"
""",
    "tasks/__main__.py": """\
\"\"\"Lets `python3 -m tasks ...` work.\"\"\"
import sys

from .cli import main

if __name__ == "__main__":
    sys.exit(main())
""",
    "tasks/models.py": """\
\"\"\"The Task type and the small rules around it.\"\"\"
from dataclasses import dataclass, field
from datetime import datetime


@dataclass
class Task:
    id: int
    title: str
    done: bool = False
    created: str = field(default_factory=lambda: datetime.now().isoformat(timespec="seconds"))

    def mark_done(self) -> "Task":
        self.done = True
        return self

    def as_row(self) -> tuple[int, str, str]:
        mark = "x" if self.done else " "
        return (self.id, mark, self.title)
""",
    "tasks/store.py": """\
\"\"\"Loads and saves the task list as JSON next to the project.\"\"\"
import json
from pathlib import Path
from typing import Optional

from .models import Task

DEFAULT_PATH = Path.home() / ".tasks.json"


class Store:
    def __init__(self, path: Path = DEFAULT_PATH):
        self.path = path
        self.tasks: list[Task] = []
        if self.path.exists():
            self.load()

    def load(self) -> None:
        raw = json.loads(self.path.read_text())
        self.tasks = [Task(**item) for item in raw]

    def save(self) -> None:
        payload = [vars(task) for task in self.tasks]
        self.path.write_text(json.dumps(payload, indent=2))

    def add(self, title: str) -> Task:
        next_id = max((t.id for t in self.tasks), default=0) + 1
        task = Task(id=next_id, title=title)
        self.tasks.append(task)
        self.save()
        return task

    def complete(self, task_id: int) -> Optional[Task]:
        for task in self.tasks:
            if task.id == task_id:
                task.mark_done()
                self.save()
                return task
        return None
""",
    "tasks/formatting.py": """\
\"\"\"Turns a list of tasks into text for the terminal.\"\"\"
from .models import Task

CHECK = "x"
OPEN = " "


def format_row(task: Task) -> str:
    mark = CHECK if task.done else OPEN
    return f"[{mark}] {task.id:>3}  {task.title}"


def format_list(tasks: list[Task]) -> str:
    if not tasks:
        return "Nothing here yet."
    return "\\n".join(format_row(t) for t in sorted(tasks, key=lambda t: t.id))
""",
    "tasks/cli.py": """\
\"\"\"The command-line entry point.\"\"\"
import argparse
import sys
from typing import Optional

from .formatting import format_list
from .store import Store


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="tasks")
    sub = parser.add_subparsers(dest="command", required=True)

    add = sub.add_parser("add", help="add a task")
    add.add_argument("title")

    sub.add_parser("list", help="show the task list")

    done = sub.add_parser("done", help="mark a task done")
    done.add_argument("task_id", type=int)

    return parser


def main(argv: Optional[list[str]] = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    store = Store()

    if args.command == "add":
        task = store.add(args.title)
        print(f"Added #{task.id}: {task.title}")
    elif args.command == "list":
        print(format_list(store.tasks))
    elif args.command == "done":
        task = store.complete(args.task_id)
        if task is None:
            print(f"No task #{args.task_id}", file=sys.stderr)
            return 1
        print(f"Done: {task.title}")

    return 0


if __name__ == "__main__":
    sys.exit(main())
""",
    "tests/__init__.py": "",
    "tests/test_models.py": """\
import unittest

from tasks.models import Task


class TestTask(unittest.TestCase):
    def test_mark_done(self):
        task = Task(id=1, title="Write tests")
        self.assertFalse(task.done)
        task.mark_done()
        self.assertTrue(task.done)

    def test_as_row(self):
        task = Task(id=2, title="Ship it", done=True)
        self.assertEqual(task.as_row(), (2, "x", "Ship it"))
""",
    "tests/test_store.py": """\
import tempfile
import unittest
from pathlib import Path

from tasks.store import Store


class TestStore(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.path = Path(self.tmp.name) / "tasks.json"

    def tearDown(self):
        self.tmp.cleanup()

    def test_add_and_reload(self):
        store = Store(self.path)
        store.add("Write tests")
        store.add("Ship it")

        reloaded = Store(self.path)
        self.assertEqual([t.title for t in reloaded.tasks], ["Write tests", "Ship it"])

    def test_complete(self):
        store = Store(self.path)
        task = store.add("Write tests")
        done = store.complete(task.id)
        self.assertIsNotNone(done)
        self.assertTrue(done.done)
""",
}

# Written, committed, then edited again without committing: a lint issue
# (unused import) and a type issue (comparing a title to an int) for the
# Problems panel to find through ruff and ty.
DIRTY_CLI = PROJECT_FILES["tasks/cli.py"].replace(
    "import argparse\nimport sys\n",
    "import argparse\nimport sys\nimport json\n",
).replace(
    '    elif args.command == "done":\n        task = store.complete(args.task_id)',
    '    elif args.command == "done":\n        task = store.complete(args.task_id == "all")',
)

NEW_UNTRACKED = (
    "tasks/export.py",
    """\
\"\"\"Work in progress: export the task list as plain text.\"\"\"
from .store import Store


def export(path):
    store = Store()
    with open(path, "w") as handle:
        for task in store.tasks:
            handle.write(f"{task.title}\\n")
""",
)


def build_sample_project(root: Path, env: dict) -> None:
    root.mkdir(parents=True, exist_ok=True)

    def write_all(files):
        for rel, text in files.items():
            p = root / rel
            p.parent.mkdir(parents=True, exist_ok=True)
            p.write_text(text)

    run(["git", "init", "-q", "-b", "main"], root, env)
    run(["git", "config", "user.name", "Dev"], root, env)
    run(["git", "config", "user.email", "dev@example.com"], root, env)

    write_all({k: v for k, v in PROJECT_FILES.items() if k in ("pyproject.toml", "README.md")})
    run(["git", "add", "-A"], root, env)
    run(["git", "commit", "-q", "-m", "Start the project"], root, env)

    write_all({k: v for k, v in PROJECT_FILES.items() if k.startswith("tasks/") and "formatting" not in k})
    run(["git", "add", "-A"], root, env)
    run(["git", "commit", "-q", "-m", "Add the task store and CLI"], root, env)

    write_all({"tasks/formatting.py": PROJECT_FILES["tasks/formatting.py"]})
    run(["git", "add", "-A"], root, env)
    run(["git", "commit", "-q", "-m", "Format the task list for the terminal"], root, env)

    write_all({k: v for k, v in PROJECT_FILES.items() if k.startswith("tests/")})
    run(["git", "add", "-A"], root, env)
    run(["git", "commit", "-q", "-m", "Add tests for the store and models"], root, env)

    # Uncommitted: an in-progress edit with a lint and a type issue, plus a
    # new file nobody has staged yet.
    (root / "tasks/cli.py").write_text(DIRTY_CLI)
    rel, text = NEW_UNTRACKED
    (root / rel).write_text(text)


# ---------------------------------------------------------------------------
# Isolation: a throwaway HOME, a neutral shell and git identity, no Zellij.
# ---------------------------------------------------------------------------

ZDOTRC = "unset HISTFILE\nPROMPT='$ '\nRPROMPT=''\nunset RPS1\n"


def isolated_env(tmp: Path) -> dict:
    home = tmp / "home"
    cfg = home / ".config"
    cache = home / ".cache"
    data = home / ".local/share"
    state = home / ".local/state"
    for d in (home, cfg, cache, data, state):
        d.mkdir(parents=True, exist_ok=True)

    (cfg / "parhelion").mkdir(parents=True, exist_ok=True)
    runtime_link = cfg / "parhelion/runtime"
    if not runtime_link.exists():
        runtime_link.symlink_to(REAL_RUNTIME)
    (cfg / "parhelion/config.toml").write_text(
        '[editor.file-tree]\nhide-git-ignored = true\n'
    )

    # lazygit: skip its first-run "thanks for using lazygit" notice.
    (cfg / "lazygit").mkdir(parents=True, exist_ok=True)
    (cfg / "lazygit/config.yml").write_text(
        "disableStartupPopups: true\nupdate:\n  method: never\n"
    )

    (home / ".zshrc").write_text(ZDOTRC)
    (home / ".gitconfig").write_text(
        "[user]\n\tname = Dev\n\temail = dev@example.com\n"
        "[init]\n\tdefaultBranch = main\n[core]\n\tpager = cat\n[color]\n\tui = true\n"
    )

    env = {k: v for k, v in os.environ.items() if not k.startswith("ZELLIJ")}
    env.pop("NO_COLOR", None)  # lazygit draws in reverse video with it
    env.update({
        "HOME": str(home),
        "XDG_CONFIG_HOME": str(cfg),
        "XDG_CACHE_HOME": str(cache),
        "XDG_DATA_HOME": str(data),
        "XDG_STATE_HOME": str(state),
        "SHELL": "/bin/zsh",
        "TERM": "xterm-256color",
        "COLORTERM": "truecolor",
        "LANG": "en_US.UTF-8",
        "LC_ALL": "en_US.UTF-8",
        "GIT_AUTHOR_NAME": "Dev",
        "GIT_AUTHOR_EMAIL": "dev@example.com",
        "GIT_COMMITTER_NAME": "Dev",
        "GIT_COMMITTER_EMAIL": "dev@example.com",
        "PATH": "/opt/homebrew/bin:/usr/local/bin:" + os.environ.get("PATH", "/usr/bin:/bin"),
        "PS1": "$ ",
    })
    for leak in ("TERM_PROGRAM", "TERM_PROGRAM_VERSION", "ITERM_PROFILE", "ITERM_SESSION_ID",
                 "VTE_VERSION", "TMUX", "SSH_CLIENT", "SSH_CONNECTION", "SSH_TTY", "STY"):
        env.pop(leak, None)
    return env


def ph_binary() -> str:
    ph = os.environ.get("PH") or shutil.which("ph")
    if not ph:
        raise SystemExit("No ph binary: set PH= or put ph on PATH.")
    return ph


# ---------------------------------------------------------------------------
# The pty session: spawn ph, answer the terminal questions it asks at start,
# and feed everything else to a pyte screen.
# ---------------------------------------------------------------------------

# ph's termina backend (helix-tui/src/backend/termina.rs) asks, once, at
# start: synchronized-output support, light/dark theme, true color and
# extended underlines (via a DECRQSS round trip), the background color, and
# finally the primary device attributes. pyte chokes on a couple of these
# as raw bytes (its DSR handler doesn't take the private-mode flag), so they
# are stripped out of what reaches the screen and answered on the side.
_QUERY_MARK = re.compile(rb"\x1b\[c")
_STRIP = [
    re.compile(rb"\x1b\[\?\d+\$p"),              # query a DEC private mode
    re.compile(rb"\x1b\[\?\d+n"),                # query theme / device status
    re.compile(rb"\x1bP\$q[a-zA-Z]\x1b\\"),       # DECRQSS request
    re.compile(rb"\x1b\]1[01];\?(?:\x1b\\|\x07)"),  # OSC 10/11 colour query
    re.compile(rb"\x1b\[c"),                      # primary device attributes
]
_ANSWER = (
    b"\x1b[?2026;1$y"                              # synchronized output: set
    b"\x1b[?997;1n"                                # dark theme
    b"\x1bP1$r48:2:59:34:76m\x1b\\"                 # true colour; no extended underlines
    # (deliberately NOT echoing the underline-colour SGR: ph then reports
    # `extended_underlines = false` and never emits the colon-syntax curly
    # underline / underline-colour escapes that pyte's SGR parser cannot
    # read -- it only splits CSI params on ';', not ':', and otherwise
    # leaks raw escape bytes into the screen as text.)
    b"\x1b]11;rgb:1e1e/1e1e/1e1e\x1b\\"             # the terminal's background
    b"\x1b[?64;1;9c"                                # primary device attributes
)

# Cmd and Ctrl+Shift combos as kitty-protocol escapes (ESC [ codepoint ; mod u,
# mod = 1 + shift 1 + alt 2 + ctrl 4 + cmd 8), taken from contrib/hammerspoon/init.lua.
KEYS = {
    "f1": b"\x1bOP", "f2": b"\x1bOQ", "f3": b"\x1bOR", "f4": b"\x1bOS",
    "f5": b"\x1b[15~",
    "shift-f2": b"\x1b[1;2Q",
    "ctrl-shift-left": b"\x1b[1;6D", "ctrl-shift-right": b"\x1b[1;6C",
    "ctrl-shift-up": b"\x1b[1;6A", "ctrl-shift-down": b"\x1b[1;6B",
    "cmd-k": b"\x1b[107;9u", "cmd-shift-k": b"\x1b[75;10u", "cmd-t": b"\x1b[116;9u",
    "cmd-shift-a": b"\x1b[65;10u", "cmd-slash": b"\x1b[47;9u", "cmd-shift-t": b"\x1b[84;10u",
    "cmd-d": b"\x1b[100;9u", "cmd-alt-l": b"\x1b[108;11u",
    "cmd-shift-rbracket": b"\x1b[125;10u", "cmd-shift-lbracket": b"\x1b[123;10u",
    "cmd-s": b"\x1b[115;9u", "cmd-w": b"\x1b[119;9u", "cmd-f": b"\x1b[102;9u",
    "cmd-minus": b"\x1b[45;9u", "cmd-equal": b"\x1b[61;9u",
    "cmd-shift-minus": b"\x1b[95;10u", "cmd-shift-equal": b"\x1b[43;10u",
    "alt-shift-up": b"\x1b[1;4A", "alt-shift-down": b"\x1b[1;4B",
    "cmd-shift-d": b"\x1b[68;10u",
    "cmd-lbracket": b"\x1b[91;9u", "cmd-rbracket": b"\x1b[93;9u",
    "esc": b"\x1b", "enter": b"\r", "up": b"\x1b[A", "down": b"\x1b[B",
    "left": b"\x1b[D", "right": b"\x1b[C", "tab": b"\t",
}


class Session:
    def __init__(self, ph: str, cwd: Path, env: dict, cols: int, rows: int):
        self.cols, self.rows = cols, rows
        master, slave = os.openpty()
        self._resize(master, cols, rows)
        self.proc = subprocess.Popen(
            [ph], cwd=str(cwd), env=env,
            stdin=slave, stdout=slave, stderr=slave,
            preexec_fn=os.setsid, close_fds=True,
        )
        os.close(slave)
        self.master = master
        self.screen = pyte.Screen(cols, rows)
        self.stream = pyte.ByteStream(self.screen)
        self._answered = False
        self._tail = b""
        self.settle(idle=1.0, cap=6.0)

    @staticmethod
    def _resize(fd, cols, rows):
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))

    def _read(self, timeout):
        try:
            r, _, _ = select.select([self.master], [], [], timeout)
        except (OSError, ValueError):
            return b""
        if not r:
            return b""
        try:
            return os.read(self.master, 65536)
        except OSError:
            return b""

    def _feed(self, chunk: bytes):
        probe = self._tail + chunk
        if not self._answered and _QUERY_MARK.search(probe):
            try:
                os.write(self.master, _ANSWER)
            except OSError:
                pass
            self._answered = True
        self._tail = probe[-16:]
        for rx in _STRIP:
            chunk = rx.sub(b"", chunk)
        if chunk:
            self.stream.feed(chunk)

    def pump(self, timeout=0.05) -> bool:
        chunk = self._read(timeout)
        if chunk:
            self._feed(chunk)
            return True
        return False

    def settle(self, idle=0.35, cap=4.0):
        """Read until the output has been quiet for `idle` seconds, or `cap` total."""
        start = time.time()
        quiet_since = time.time()
        while True:
            got = self.pump(0.05)
            now = time.time()
            if got:
                quiet_since = now
            if now - quiet_since >= idle or now - start >= cap:
                return

    def send(self, data: bytes):
        try:
            os.write(self.master, data)
        except OSError:
            pass

    def key(self, name: str):
        self.send(KEYS[name])

    def type_text(self, text: str, cps=14):
        for ch in text:
            self.send(ch.encode())
            self.pump(1.0 / cps)

    def alive(self) -> bool:
        return self.proc.poll() is None

    def snapshot(self) -> Image.Image:
        return render(self.screen, k=SCALE)

    def close(self):
        if self.alive():
            self.send(b"\x1b")  # out of any menu
            self.pump(0.1)
            self.send(b":q!\r")
            self.settle(idle=0.2, cap=1.0)
        if self.alive():
            try:
                os.killpg(os.getpgid(self.proc.pid), signal.SIGTERM)
            except (ProcessLookupError, PermissionError):
                pass
            try:
                self.proc.wait(timeout=2)
            except subprocess.TimeoutExpired:
                try:
                    os.killpg(os.getpgid(self.proc.pid), signal.SIGKILL)
                except (ProcessLookupError, PermissionError):
                    pass
        try:
            os.close(self.master)
        except OSError:
            pass


# ---------------------------------------------------------------------------
# Rendering: a pyte screen to a picture. Box-drawing and block characters are
# drawn as filled shapes, not glyphs, so lines meet with no gaps.
# ---------------------------------------------------------------------------

NAMED_COLORS = {
    "black": "000000", "red": "cd3131", "green": "0dbc79", "brown": "e5e510",
    "yellow": "e5e510", "blue": "2472c8", "magenta": "bc3fbc", "cyan": "11a8cd",
    "white": "e5e5e5",
    "brightblack": "666666", "brightred": "f14c4c", "brightgreen": "23d18b",
    "brightyellow": "f5f543", "brightblue": "3b8eea", "brightmagenta": "d670d6",
    "brightcyan": "29b8db", "brightwhite": "f5f5f5",
}
DEFAULT_FG = "d4d4d4"
DEFAULT_BG = "1e1e1e"


def _rgb(spec, fallback_hex):
    if not spec or spec == "default":
        spec = fallback_hex
    spec = NAMED_COLORS.get(spec, spec)
    try:
        return tuple(int(spec[i:i + 2], 16) for i in (0, 2, 4))
    except Exception:
        return tuple(int(fallback_hex[i:i + 2], 16) for i in (0, 2, 4))


class Fonts:
    def __init__(self, k: int):
        self.k = k
        size = 16 * k
        reg = FONTS.get("regular") or "/System/Library/Fonts/Menlo.ttc"
        self.regular = ImageFont.truetype(FONTS.get("regular", reg), size)
        self.bold = ImageFont.truetype(FONTS.get("bold", reg), size)
        self.italic = ImageFont.truetype(FONTS.get("italic", reg), size)
        self.bolditalic = ImageFont.truetype(FONTS.get("bolditalic", reg), size)
        self.icons = ImageFont.truetype(str(ICONS_FONT), size) if ICONS_FONT.exists() else self.regular
        self.fallback = ImageFont.truetype("/System/Library/Fonts/Menlo.ttc", size)

    def pick(self, bold, italic, cp):
        if 0xE000 <= cp < 0xF900 or 0xF0000 <= cp < 0x10_0000:
            return self.icons
        if cp in _MISSING_FROM_MONO:
            return self.fallback
        if bold and italic:
            return self.bolditalic
        if bold:
            return self.bold
        if italic:
            return self.italic
        return self.regular


# Characters JetBrains Mono draws as a tofu box: fall back to Menlo for these.
_MISSING_FROM_MONO = {0x22EF}  # ⋯ the fold placeholder


# Box-drawing: which of up/down/left/right each character connects, and at
# what weight (1 = light, 2 = heavy/double). Covers every line glyph ph uses
# plus the common neighbours, so a stray one still joins cleanly.
_DIRS = {
    "─": (0, 0, 1, 1, 1), "━": (0, 0, 1, 1, 2), "═": (0, 0, 1, 1, 3),
    "│": (1, 1, 0, 0, 1), "┃": (1, 1, 0, 0, 2), "║": (1, 1, 0, 0, 3),
    "┌": (0, 1, 0, 1, 1), "┏": (0, 1, 0, 1, 2), "╔": (0, 1, 0, 1, 3),
    "┐": (0, 1, 1, 0, 1), "┓": (0, 1, 1, 0, 2), "╗": (0, 1, 1, 0, 3),
    "└": (1, 0, 0, 1, 1), "┗": (1, 0, 0, 1, 2), "╚": (1, 0, 0, 1, 3),
    "┘": (1, 0, 1, 0, 1), "┛": (1, 0, 1, 0, 2), "╝": (1, 0, 1, 0, 3),
    "├": (1, 1, 0, 1, 1), "┣": (1, 1, 0, 1, 2), "╠": (1, 1, 0, 1, 3),
    "┤": (1, 1, 1, 0, 1), "┫": (1, 1, 1, 0, 2), "╣": (1, 1, 1, 0, 3),
    "┬": (0, 1, 1, 1, 1), "┳": (0, 1, 1, 1, 2), "╦": (0, 1, 1, 1, 3),
    "┴": (1, 0, 1, 1, 1), "┻": (1, 0, 1, 1, 2), "╩": (1, 0, 1, 1, 3),
    "┼": (1, 1, 1, 1, 1), "╋": (1, 1, 1, 1, 2), "╬": (1, 1, 1, 1, 3),
}
# Block elements, as a fraction of the cell filled from a given side.
_BLOCKS = {
    "█": ("full",), "▉": ("left", 0.875), "▊": ("left", 0.75), "▋": ("left", 0.625),
    "▌": ("left", 0.5), "▍": ("left", 0.375), "▎": ("left", 0.25), "▏": ("left", 0.125),
    "▐": ("right", 0.5),
    "▀": ("top", 0.5), "▔": ("top", 0.125),
    "▁": ("bottom", 0.125), "▂": ("bottom", 0.25), "▃": ("bottom", 0.375),
    "▄": ("bottom", 0.5), "▅": ("bottom", 0.625), "▆": ("bottom", 0.75), "▇": ("bottom", 0.875),
}
_QUADRANTS = {
    "▘": (1, 0, 0, 0), "▝": (0, 1, 0, 0), "▖": (0, 0, 1, 0), "▗": (0, 0, 0, 1),
    "▚": (1, 0, 0, 1), "▞": (0, 1, 1, 0),
    "▛": (1, 1, 1, 0), "▜": (1, 1, 0, 1), "▙": (1, 0, 1, 1), "▟": (0, 1, 1, 1),
}
_SHADES = {"░": 0.25, "▒": 0.5, "▓": 0.75}


def _draw_special(d: ImageDraw.ImageDraw, x0, y0, W, H, ch, fg, bg):
    if ch in _DIRS:
        up, down, left, right, weight = _DIRS[ch]
        t = max(1, round((H if weight >= 2 else H) * (0.09 if weight == 1 else 0.16)))
        cx, cy = x0 + W / 2, y0 + H / 2
        if weight == 3:
            # Double lines: two thin parallel strokes.
            gap = max(2, t)
            for dx in (-gap, gap) if (left or right) else (0,):
                pass
            if left or right:
                for oy in (-gap, gap):
                    d.line([x0, cy + oy, x0 + W, cy + oy], fill=fg, width=max(1, t // 2))
            if up or down:
                for ox in (-gap, gap):
                    d.line([cx + ox, y0, cx + ox, y0 + H], fill=fg, width=max(1, t // 2))
            return
        if up:
            d.rectangle([cx - t / 2, y0, cx + t / 2, cy + t / 2], fill=fg)
        if down:
            d.rectangle([cx - t / 2, cy - t / 2, cx + t / 2, y0 + H], fill=fg)
        if left:
            d.rectangle([x0, cy - t / 2, cx + t / 2, cy + t / 2], fill=fg)
        if right:
            d.rectangle([cx - t / 2, cy - t / 2, x0 + W, cy + t / 2], fill=fg)
        if not (up or down or left or right):
            d.rectangle([x0, cy - t / 2, x0 + W, cy + t / 2], fill=fg)
        return
    if ch in _BLOCKS:
        spec = _BLOCKS[ch]
        if spec[0] == "full":
            d.rectangle([x0, y0, x0 + W, y0 + H], fill=fg)
            return
        side, frac = spec
        if side == "left":
            d.rectangle([x0, y0, x0 + W * frac, y0 + H], fill=fg)
        elif side == "right":
            d.rectangle([x0 + W * (1 - frac), y0, x0 + W, y0 + H], fill=fg)
        elif side == "top":
            d.rectangle([x0, y0, x0 + W, y0 + H * frac], fill=fg)
        elif side == "bottom":
            d.rectangle([x0, y0 + H * (1 - frac), x0 + W, y0 + H], fill=fg)
        return
    if ch in _QUADRANTS:
        tl, tr, bl, br = _QUADRANTS[ch]
        hw, hh = W / 2, H / 2
        if tl:
            d.rectangle([x0, y0, x0 + hw, y0 + hh], fill=fg)
        if tr:
            d.rectangle([x0 + hw, y0, x0 + W, y0 + hh], fill=fg)
        if bl:
            d.rectangle([x0, y0 + hh, x0 + hw, y0 + H], fill=fg)
        if br:
            d.rectangle([x0 + hw, y0 + hh, x0 + W, y0 + H], fill=fg)
        return
    if ch in _SHADES:
        frac = _SHADES[ch]
        mixed = tuple(round(bg[i] + (fg[i] - bg[i]) * frac) for i in range(3))
        d.rectangle([x0, y0, x0 + W, y0 + H], fill=mixed)
        return
    if ch == "▾":
        d.polygon([(x0 + W * 0.2, y0 + H * 0.35), (x0 + W * 0.8, y0 + H * 0.35),
                   (x0 + W * 0.5, y0 + H * 0.68)], fill=fg)
        return True
    if ch == "▸":
        d.polygon([(x0 + W * 0.35, y0 + H * 0.22), (x0 + W * 0.35, y0 + H * 0.78),
                   (x0 + W * 0.72, y0 + H * 0.5)], fill=fg)
        return True
    if ch == "●":
        r = min(W, H) * 0.3
        d.ellipse([x0 + W / 2 - r, y0 + H / 2 - r, x0 + W / 2 + r, y0 + H / 2 + r], fill=fg)
        return True
    return False


def render(screen: pyte.Screen, k=1) -> Image.Image:
    fonts = render.fonts if getattr(render, "_k", None) == k else Fonts(k)
    render.fonts, render._k = fonts, k
    W, H = 10 * k, 20 * k
    cols, rows = screen.columns, screen.lines
    im = Image.new("RGB", (cols * W, rows * H))
    d = ImageDraw.Draw(im)
    cursor = screen.cursor
    for y in range(rows):
        row = screen.buffer[y]
        for x in range(cols):
            c = row[x]
            fg = _rgb(c.fg, DEFAULT_FG)
            bg = _rgb(c.bg, DEFAULT_BG)
            if c.reverse:
                fg, bg = bg, fg
            is_cursor = (not cursor.hidden) and x == cursor.x and y == cursor.y
            if is_cursor:
                fg, bg = bg, fg
            x0, y0 = x * W, y * H
            d.rectangle([x0, y0, x0 + W, y0 + H], fill=bg)
            ch = c.data
            if not ch or ch == " ":
                continue
            cp = ord(ch[0])
            if cp in _DIRS_CP_SET and _draw_special(d, x0, y0, W, H, ch, fg, bg) is not False:
                continue
            font = fonts.pick(c.bold, c.italics, cp)
            d.text((x0, y0), ch, font=font, fill=fg)
            if c.underscore:
                uy = y0 + H - max(1, k)
                d.line([x0, uy, x0 + W, uy], fill=fg, width=max(1, k))
            if c.strikethrough:
                sy = y0 + H // 2
                d.line([x0, sy, x0 + W, sy], fill=fg, width=max(1, k))
    return im


_DIRS_CP_SET = {ord(c) for c in set(_DIRS) | set(_BLOCKS) | set(_QUADRANTS) | set(_SHADES) | {"▾", "▸", "●"}}


# ---------------------------------------------------------------------------
# Scenes
# ---------------------------------------------------------------------------

SCALE = 2  # drawn at twice the size, so text is sharp on a Retina screen
STILL_COLS, STILL_ROWS = 116, 34
ANIM_COLS, ANIM_ROWS = 116, 34


def type_slow(s: Session, text: str, cps=12):
    for ch in text:
        s.send(ch.encode())
        s.pump(random.uniform(1 / (cps * 1.6), 1 / (cps * 0.7)))


def open_file(s: Session, name="tasks/cli.py"):
    """Leave the Files panel and open a file; the tree follows it."""
    s.key("esc")
    s.settle(0.3)
    s.send(f":open {name}\r".encode())
    s.settle(1.5, cap=6.0)  # the language server and its problems


def capture(s: Session, frames, seconds: float, fps=12):
    """Add frames for this long. A frame is taken only once ph has finished
    drawing it, so none is half old and half new."""
    for _ in range(max(1, round(seconds * fps))):
        end = time.time() + 1 / fps
        while time.time() < end:
            s.pump(max(0.001, end - time.time()))
        for _ in range(20):
            if not s.pump(0.012):
                break
        frames.add(s.snapshot())


def type_captured(s: Session, frames, text: str):
    for ch in text:
        s.send(ch.encode())
        capture(s, frames, 1 / 12)


def still_main(s: Session):
    open_file(s)
    s.key("f3")
    s.settle(0.6)
    type_slow(s, "python3 -m unittest discover -q")
    s.key("enter")
    s.settle(1.0)


def still_git(s: Session):
    open_file(s)
    s.key("f2")
    s.settle(1.5)
    s.send(b"j")  # the first changed file, below its folder
    s.settle(1.0)
    for _ in range(6):  # room for the diff
        s.key("ctrl-shift-up")
        s.settle(0.3)
    s.settle(1.0)


def still_problems(s: Session):
    open_file(s)
    s.key("f4")
    s.settle(0.3)
    s.send(b"p")  # switch_scope: scan the whole project, not just open files
    s.settle(1.5, cap=6.0)


def still_folding(s: Session):
    open_file(s)
    s.send(b"gg")
    s.settle(0.2)
    s.send(b"/def build_parser\r")
    s.settle(0.3)
    s.send(b"\x1b")  # back to normal mode, cursor on the match
    s.settle(0.2)
    s.send(b"zf")  # fold the whole function
    s.settle(0.3)
    s.send(b'/elif args.command == "done"\r')
    s.settle(0.3)
    s.send(b"\x1b")
    s.settle(0.2)
    s.send(b"zf")  # fold one branch too, leave the cursor resting on it
    s.settle(0.5)


STILLS = {
    "main": still_main,
    "git": still_git,
    "problems": still_problems,
    "folding": still_folding,
}


class Frames:
    """Collected snapshots, with repeats folded into one frame's duration
    so a held screen costs one frame, not one per tick."""

    def __init__(self, fps=12):
        self.fps = fps
        self.items: list[list] = []  # [image, duration_ms]

    def add(self, img: Image.Image):
        step = int(1000 / self.fps)
        if self.items and self.items[-1][0].tobytes() == img.tobytes():
            self.items[-1][1] += step
        else:
            self.items.append([img, step])

    def images(self):
        return [im for im, _ in self.items]

    def durations(self, final_hold_ms=1500):
        d = [dur for _, dur in self.items]
        if d:
            d[-1] = max(d[-1], final_hold_ms)
        return d


def anim_tour(s: Session, frames: Frames):
    capture(s, frames, 0.6)
    s.send(b"j")  # tasks
    capture(s, frames, 0.4)
    s.send(b"l")
    capture(s, frames, 0.5)
    for _ in range(3):  # past __init__.py and __main__.py, to cli.py
        s.send(b"j")
        capture(s, frames, 0.25)
    s.key("enter")
    capture(s, frames, 2.0)
    s.key("f3")
    capture(s, frames, 0.8)
    type_captured(s, frames, "python3 -m unittest discover -q")
    s.key("enter")
    capture(s, frames, 1.8)
    s.key("f4")
    capture(s, frames, 1.8)
    s.key("f2")
    capture(s, frames, 1.2)
    s.send(b"j")
    capture(s, frames, 2.0)


def anim_resize(s: Session, frames: Frames):
    open_file(s)
    s.key("f3")
    s.settle(0.8)
    capture(s, frames, 0.8)
    for key in ["ctrl-shift-up"] * 5 + ["ctrl-shift-down"] * 3:
        s.key(key)
        capture(s, frames, 0.2)
    capture(s, frames, 0.5)
    s.key("cmd-d")
    capture(s, frames, 1.0)
    s.key("cmd-shift-d")
    capture(s, frames, 1.0)
    for key in ["ctrl-shift-left"] * 5 + ["ctrl-shift-right"] * 5:
        s.key(key)
        capture(s, frames, 0.2)
    capture(s, frames, 1.0)


def anim_terminal(s: Session, frames: Frames):
    open_file(s)
    s.key("f3")
    capture(s, frames, 0.8)
    type_captured(s, frames, "python3 -m unittest discover -q")
    s.key("enter")
    capture(s, frames, 1.4)
    s.key("cmd-d")
    capture(s, frames, 0.8)
    type_captured(s, frames, "git log --oneline")
    s.key("enter")
    capture(s, frames, 1.5)


def anim_themes(s: Session, frames: Frames):
    open_file(s)
    capture(s, frames, 0.6)
    s.send(b" ")
    capture(s, frames, 0.6)
    s.send(b"t")
    capture(s, frames, 0.8)
    for _ in range(9):
        s.key("down")
        capture(s, frames, 0.45)
    type_captured(s, frames, "dracula")
    capture(s, frames, 1.0)
    s.key("enter")
    capture(s, frames, 1.5)


ANIMATIONS = {
    "tour": anim_tour,
    "resize": anim_resize,
    "terminal": anim_terminal,
    "themes": anim_themes,
}


def save_webp(frames: "Frames", path: Path, budget=1.5 * 1024 * 1024):
    images = frames.images()
    durations = frames.durations()
    for quality in (78, 65, 50, 38):
        images[0].save(
            str(path), save_all=True, append_images=images[1:], duration=durations,
            loop=0, quality=quality, method=6,
        )
        if path.stat().st_size <= budget:
            return quality
    return quality


def run_scene(name: str, out_dir: Path):
    ph = ph_binary()
    with tempfile.TemporaryDirectory(prefix="ph-shot-") as tmp:
        tmp = Path(tmp)
        env = isolated_env(tmp)
        project = tmp / "tasks"
        build_sample_project(project, env)
        is_anim = name in ANIMATIONS
        cols, rows = (ANIM_COLS, ANIM_ROWS) if is_anim else (STILL_COLS, STILL_ROWS)
        s = Session(ph, project, env, cols, rows)
        try:
            if is_anim:
                frames = Frames(fps=12)
                ANIMATIONS[name](s, frames)
                quality = save_webp(frames, out_dir / f"{name}.webp")
                size = (out_dir / f"{name}.webp").stat().st_size
                n = len(frames.images())
                ms = sum(frames.durations())
                print(f"{name}.webp: {n} frames, {ms/1000:.1f}s, q{quality}, {size/1024:.0f} KB")
            else:
                STILLS[name](s)
                img = s.snapshot()
                img.save(out_dir / f"{name}.png", optimize=True)
                size = (out_dir / f"{name}.png").stat().st_size
                print(f"{name}.png: {img.width}x{img.height}, {size/1024:.0f} KB")
        finally:
            s.close()


SCENES = list(STILLS) + list(ANIMATIONS)

if __name__ == "__main__":
    wanted = sys.argv[1:] or SCENES
    unknown = [n for n in wanted if n not in SCENES]
    if unknown:
        raise SystemExit(f"Unknown scene(s): {unknown}. Known: {SCENES}")
    random.seed(7)
    for name in wanted:
        run_scene(name, HERE)
