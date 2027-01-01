"""Put returned paths aside. No file contents or names go back over the wire."""
import json
import os
import shutil
import stat
import subprocess
import sys
from pathlib import Path

root, folder, loan, room, final = sys.argv[1:]
base = Path(root or "/")
minimum = int(room)
if not root and os.geteuid() != 0:
    sys.exit(1)
os.umask(0o077)


def directory(parent, name):
    path = parent / name
    path.mkdir(mode=0o700, exist_ok=True)
    info = path.lstat()
    if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.geteuid() or info.st_mode & 0o077:
        raise PermissionError()
    return path


def discard(source, parts):
    # The next boot clears /tmp anyway. Never while someone may still use it,
    # and never through a mount in there.
    if final != "true" or sys.platform != "linux" or parts[1] != "tmp":
        return
    mounts = Path("/proc/self/mountinfo").read_text().splitlines()
    if any(Path(m.split()[4].replace(r"\040", " ")).is_relative_to(source) for m in mounts):
        return
    if source.is_dir() and not source.is_symlink():
        shutil.rmtree(source)
    else:
        source.unlink()


def move(path):
    parts = Path(path).parts
    if len(parts) < 3 or parts[0] != "/" or ".." in parts:
        return False
    source = base.joinpath(*parts[1:])
    # Only the leaf may be a link. On macOS /tmp and /var are system aliases.
    parent = source.parent
    if not root and sys.platform == "darwin" and parts[1] in ("tmp", "var"):
        parent = Path("/private").joinpath(*parts[1:-1])
        source = parent / source.name
    if parent.resolve(strict=True) != parent:
        return False
    dest = archive
    for part in parts[1:-1]:
        dest = directory(dest, part)
    name = source.name
    n = 0
    while os.path.lexists(dest / name):
        n += 1
        name = f"{source.name}.{n}"
    fs = os.statvfs(dest)
    free = fs.f_bavail * fs.f_frsize
    if root:
        free = int((base / "fake-state/free").read_text())
    cross = source.lstat().st_dev != dest.stat().st_dev
    if cross:
        # du and mv both treat a link as a link. Only mv removes the source,
        # after a successful copy on the destination disk.
        free -= 1024 * int(subprocess.check_output(["du", "-sk", source]).split()[0])
    if free < minimum:
        discard(source, parts)
        return False
    if cross:
        subprocess.run(["mv", "-n", source, dest / name], check=True)
        return not os.path.lexists(source)
    source.rename(dest / name)
    return True


var = base / "var"
if not root and sys.platform == "darwin":
    var = Path("/private/var")
if var.resolve(strict=True) != var:
    sys.exit(1)
archive = directory(directory(var, folder), loan)
for index, path in enumerate(json.load(sys.stdin)):
    try:
        if move(path):
            print(index, flush=True)
    except (OSError, ValueError, subprocess.CalledProcessError):
        continue
print("done")
