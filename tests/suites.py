"""One catalogue for the release runner and the disposable host launcher."""
import os
from pathlib import Path
import re
import sys

ROOT = Path(__file__).resolve().parents[1]
# How a suite says that it tested nothing here (the number automake uses).
SKIPPED = 77


def skip(reason):
    """End this suite: what it needs is not on this computer."""
    print("Skipped: " + reason, flush=True)
    raise SystemExit(SKIPPED)


def needs_history():
    """For a suite that uses this checkout's own commits: a release's copy on the server has none."""
    git = ROOT / ".git"
    if git.is_file() and not git.stat().st_size:
        skip("this copy of the commit has no Git history")


def note_files():
    """Write down which files of this checkout this process opens, lists or names to a program it
    starts. scripts/release/earlier_results.py reads it to tell what a later change can matter to."""
    out = os.environ.get("SF_SUITE_FILES")
    if not out:
        return
    seen, root = set(), str(ROOT)

    def note(path, cwd="."):
        path = os.path.abspath(os.path.join(cwd, os.fsdecode(path)))
        if path != root and not path.startswith(root + "/"):
            return
        inside = path[len(root) + 1:]
        # Compiled Python stands for its source.
        inside = re.sub(r"__pycache__/([^/.]+)\.[^/]*$", r"\1.py", inside)
        if inside.partition("/")[0] not in ("", "tests", "docs", "scripts") and not inside.endswith(".md"):
            return
        inside = (inside or ".") + ("/" if os.path.isdir(path) else "")
        if inside not in seen:
            seen.add(inside)
            file = os.open(out, os.O_WRONLY | os.O_CREAT | os.O_APPEND, 0o600)
            try:
                os.write(file, (inside + "\n").encode())
            finally:
                os.close(file)

    def watch(event, args):
        if event == "open" and not isinstance(args[0], int) and args[0] is not None:
            # Clearing a folder opens what is in it by its bare name.
            if not sys._getframe(1).f_code.co_name.startswith("_rmtree"):
                note(args[0])
        elif event in ("os.listdir", "os.scandir") and not isinstance(args[0], int):
            # An import looks through the folder of every module, stand_ins() for names only.
            caller = sys._getframe(1).f_code
            if not caller.co_filename.startswith("<frozen importlib") and caller is not stand_ins.__code__:
                note(args[0] or ".")
        elif event in ("subprocess.Popen", "os.exec", "os.posix_spawn"):
            words = [args[1]] if isinstance(args[1], (str, bytes)) else args[1]
            cwd = event == "subprocess.Popen" and args[2] or "."
            words = [os.fsdecode(word) for word in [args[0], *words]]
            for word in words:
                # "." is nearly always for git -C.
                if word not in ("", ".") and len(word) < 4096 and os.path.exists(os.path.join(cwd, word)):
                    note(word, cwd)
            # Also inside a script, and what only the environment names, such as a stand-in.
            for word in words + [os.fsdecode(value) for value in (args[-1] or os.environ).values()]:
                for path in re.findall(r"(?<![\w.-])(?:tests|docs|scripts)/[\w./-]+", word):
                    note(path, root)

    note(sys.argv[0])
    sys.addaudithook(watch)


def stand_ins():
    """The modules of the fixture CLIs. A change in one, or a new one, runs every suite anyway."""
    return [ROOT / "tests" / name for name in sorted(os.listdir(ROOT / "tests"))
            if name.startswith("fixture_") and name.endswith(".py")]


def listed():
    together, alone, focused = [], [], []
    group = together
    for line in Path(__file__).with_name("suites.txt").read_text().splitlines():
        name = line.partition("#")[0].strip()
        if name == "[alone]":
            group = alone
        elif name == "[focused]":
            group = focused
        elif name:
            group.append(name)
    return together, alone, focused


def flags(name):
    if name == "default":
        return []
    first, *extra = name.split()
    return ["--" + first, *extra]


def resolve(args):
    """Only integration.py has live, upgrade and partial fixture modes."""
    direct = ["live", "reviewed-upgrade", "browser-only", "native-steering",
              "native-steering --native-helpers", "native-steering --native-units",
              "browser --context", "browser --retries"]
    together, alone, focused = listed()
    for name in together + alone + focused + direct:
        if name != "pilot" and flags(name) == args:
            return name
    raise SystemExit("Unknown or incomplete integration selection: " + " ".join(args)
                     + ". See tests/suites.txt for complete selections.")
