"""Read as much of the sent checkout as fits before the host returns the box."""
import base64
import json
import os
from pathlib import Path
import stat
import subprocess
import sys

project, commit, limit = sys.argv[1:]
limit = int(limit)
home = Path.home()
root = home / "work" / project
if not root.exists() or root.resolve() != home.resolve() / "work" / project:
    print(json.dumps({"skipped": ["The checkout is missing or is a link."]}))
    sys.exit(0)

env = {key: value for key, value in os.environ.items() if not key.upper().startswith("GIT_")}
env.update(GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1", GIT_TERMINAL_PROMPT="0")
skipped = []
more = 0


def skip(reason):
    global more
    if len(skipped) < 32:
        skipped.append(reason[:350])
    else:
        more += 1


def git(*args):
    if (root / ".git").is_symlink() or not (root / ".git").is_dir():
        raise OSError("the checkout's .git directory is missing or is a link")
    for attempt in range(2):
        with subprocess.Popen(
            ["git", "-c", "core.longpaths=true", "-c", "core.fsmonitor=false", *args],
            cwd=root, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
        ) as child:
            data = child.stdout.read(limit + 1)
            if len(data) > limit:
                child.kill()
                raise OSError("the result exceeds the output budget")
            if child.wait() == 0:
                return data
    raise OSError(f"Git {args[0]} could not read the checkout")


def remaining_files():
    for folder, dirs, names in os.walk(root, onerror=lambda _: skip("A checkout directory could not be read.")):
        dirs[:] = sorted(d for d in dirs if d != ".git")
        for name in sorted(names):
            if name != ".git":
                yield os.fspath((Path(folder) / name).relative_to(root))


encode = lambda data: base64.b64encode(data).decode("ascii")
try:
    patch = git("diff", "--no-ext-diff", "--no-textconv", "--binary", commit, "--")
except OSError as error:
    skip(f"Tracked changes: {error}.")
    patch = b""

try:
    paths = (os.fsdecode(path) for path in git("ls-files", "--others", "--exclude-standard", "-z").split(b"\0") if path)
except OSError as error:
    skip(f"Git could not list new files ({error}). Saving readable checkout files instead.")
    paths = remaining_files()

left = limit - len(patch)
files = {}
for name in paths:
    relative = Path(name)
    if (relative.is_absolute() or ".." in relative.parts or ".git" in relative.parts or
            any(c in ":\\" or not c.isprintable() for c in name) or len(name.encode("utf-8")) > 2048):
        skip(f"Skipped a filename that cannot be archived: {ascii(name)}.")
        continue
    file = root / relative
    for attempt in range(2):
        try:
            if file.resolve() != root / relative or not stat.S_ISREG(file.lstat().st_mode):
                raise OSError("not an ordinary file within the checkout")
            if len(files) >= 4096:
                raise OSError("too many result files")
            if file.stat().st_size > left:
                raise OSError("exceeds the remaining output budget")
            with file.open("rb") as source:
                data = source.read(left + 1)
            if len(data) > left:
                raise OSError("exceeds the remaining output budget")
            files[relative.as_posix()] = encode(data)
            left -= len(data)
            break
        except OSError as error:
            if attempt:
                skip(f"{name}: {error.strerror or error.args[0]}.")

if more:
    skipped.append(f"{more} more results were skipped.")
print(json.dumps({"patch": encode(patch), "files": files, "skipped": skipped}))
