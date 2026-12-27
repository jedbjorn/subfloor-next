"""Fixed SSH command for Linux and tagged Macs. Keep this single-quote free."""
import fcntl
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


def unchanged(path, before):
    now = owned(path)
    return (now and os.path.samestat(now, before)
            and now.st_mode == before.st_mode and now.st_size == before.st_size)


action = sys.argv[1]
install = action == "install"
upgrade = action == "upgrade"
digest = sys.argv[2]
tagged_install = install and sys.argv[4:] == ["tagged"]
tagged_run = action == "run" and sys.argv[3:] == ["tagged"]
tagged_mac = sys.platform == "darwin" and (tagged_run or tagged_install)
require((sys.platform == "linux" or tagged_mac) and os.geteuid() != 0)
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
    require(stat.S_IMODE(found.st_mode) == 0o700 and found.st_size <= 131072, "binary")
    current = hashlib.sha256(binary.read_bytes()).hexdigest()
    require(upgrade or tagged_install or current == digest, "binary")

python = ["/usr/bin/python3", "-IS", str(binary)]
if not install and not upgrade:
    if tagged_run:
        require(found and pair_info, "missing")
    require(found and pair_info and pair_info.st_size <= 64)
    os.execv(python[0], python)

request = json.loads(sys.stdin.buffer.readline(1024))
machine = str(uuid.UUID(request["machine"]))
require(request == {"protocol": 1, "operation": action, "machine": machine})
data = sys.stdin.buffer.read(131073)
require(len(data) <= 131072 and hashlib.sha256(data).hexdigest() == digest)
require(not pair_info or (pair_info.st_size <= 64 and pair.read_text().strip() == machine), "pair")
if upgrade or (tagged_install and found and current != digest):
    # Replace only a copy a Subfloor server installed and nobody changed
    # since: its digest must be one the server pinned.
    pins = sys.argv[3].split(",")
    require(found and pair_info, "pair")
    if current != digest:
        require(current in pins, "binary")
        # A check may outlive its SSH client. Hold the same kernel lock as
        # the paired runner until this one-shot installer exits.
        slot = os.open(root / "runner.lock", os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
        try:
            fcntl.flock(slot, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            require(False, "busy")
        tmp = tempfile.NamedTemporaryFile(dir=binary.parent, delete=False)
        try:
            tmp.write(data)
            tmp.flush()
            os.fchmod(tmp.fileno(), 0o700)
            tmp.close()
            require(unchanged(pair, pair_info) and pair.read_text().strip() == machine, "pair")
            require(unchanged(binary, found)
                    and hashlib.sha256(binary.read_bytes()).hexdigest() == current, "binary")
            os.replace(tmp.name, binary)
        except BaseException:
            os.unlink(tmp.name)
            raise
    receipt = {"protocol": 1, "machine": machine, "replaced": current != digest}
    if tagged_install:
        receipt["paired"] = True
    print(json.dumps(receipt))
    sys.exit(0)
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
