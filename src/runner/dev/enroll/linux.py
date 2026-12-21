"""Fixed SSH command for the opt-in Linux runner. Keep this single-quote free."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import tempfile
import uuid


def require(ok, reason="account"):
    if not ok:
        print(json.dumps({"blocked": reason}))
        sys.exit(1)


def owned(path, directory=False):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None
    require(info.st_uid == os.geteuid() and not info.st_mode & 0o022)
    if directory:
        require(stat.S_ISDIR(info.st_mode))
    else:
        require(stat.S_ISREG(info.st_mode) and info.st_nlink == 1)
    return info


install = sys.argv[1] == "install"
digest = sys.argv[2]
require(sys.platform == "linux" and os.geteuid() != 0)
require(shutil.which("git") and os.access("/bin/sh", os.X_OK), "tools")
os.umask(0o077)
home = Path.home()
require(home.is_absolute() and home.resolve(strict=True) == home and owned(home, True))
config = home / ".config"
root = config / "subfloor-next"
pair = root / "dev-machine"
binary = root / "bin" / "subfloor-dev-runner"
for directory in (config, root, binary.parent):
    info = owned(directory, True)
    require(not info or directory == config or stat.S_IMODE(info.st_mode) == 0o700)
owned(root / "runner.lock")
pair_info = owned(pair)
found = owned(binary)
if found:
    require(stat.S_IMODE(found.st_mode) == 0o700 and found.st_size <= 131072
            and hashlib.sha256(binary.read_bytes()).hexdigest() == digest, "binary")

python = ["/usr/bin/python3", "-IS", str(binary)]
if not install:
    require(found and pair_info and pair_info.st_size <= 64)
    os.execv(python[0], python)

request = json.loads(sys.stdin.buffer.readline(1024))
machine = str(uuid.UUID(request["machine"]))
require(request == {"protocol": 1, "operation": "install", "machine": machine})
data = sys.stdin.buffer.read(131073)
require(len(data) <= 131072 and hashlib.sha256(data).hexdigest() == digest)
require(not pair_info or (pair_info.st_size <= 64 and pair.read_text().strip() == machine), "pair")
if not found:
    require(not shutil.which("subfloor-dev-runner"), "manual")
    binary.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
    # Publish a complete copy exclusively. An interrupted or concurrent
    # installation can never replace an existing file.
    with tempfile.NamedTemporaryFile(dir=binary.parent) as tmp:
        tmp.write(data)
        tmp.flush()
        os.fchmod(tmp.fileno(), 0o700)
        os.link(tmp.name, binary)

if not pair_info:
    subprocess.run(python + ["--pair", machine], stdin=subprocess.DEVNULL,
                   stdout=subprocess.DEVNULL, check=True, timeout=5)
require(owned(pair) and pair.read_text().strip() == machine, "pair")
print(json.dumps({"protocol": 1, "machine": machine, "paired": True}))
