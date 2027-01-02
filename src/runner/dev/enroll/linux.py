"""Fixed SSH command for Linux and macOS. Keep this single-quote free."""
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
require((sys.platform in ("linux", "darwin")) and os.geteuid() != 0)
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

python = [sys.executable, "-IS", str(binary)]
legacy = shutil.which("subfloor-dev-runner")
if not install and not upgrade:
    if not found and pair_info:
        require(False, "binary")
    if not found and legacy and not tagged_run:
        os.execv(legacy, [legacy])
    require(found, "missing")
    require(found and pair_info and pair_info.st_size <= 64)
    os.execv(python[0], python)

request = json.loads(sys.stdin.buffer.readline(1024))
machine = str(uuid.UUID(request["machine"]))
require(request == {"protocol": 1, "operation": action, "machine": machine})
data = sys.stdin.buffer.read(131073)
require(len(data) <= 131072 and hashlib.sha256(data).hexdigest() == digest)
require(not pair_info or (pair_info.st_size <= 64 and pair.read_text().strip() == machine), "pair")
# A locally rebuilt release is recognized through its paired runner status.
def released():
    try:
        status = json.loads(subprocess.check_output(
            python, input=(json.dumps(dict(protocol=1, operation="status", machine=machine, inventory=False)) + "\n").encode(),
            stderr=subprocess.DEVNULL, timeout=25))
        version = status.get("runner_version", "").split(".")
        return (status.get("machine") == machine and status.get("protocol") == 1
                and len(version) == 3 and all(part.isdigit() for part in version)
                and (1, 0, 0) <= tuple(map(int, version)) <= tuple(map(int, "@RUNNER_VERSION@".split("."))))
    except (OSError, ValueError, subprocess.SubprocessError):
        return False


if found and (upgrade or (tagged_install and current != digest)):
    # Replace a pinned copy or an older runner that answers for this pairing.
    pins = sys.argv[3].split(",")
    require(found and pair_info, "pair")
    if current != digest:
        known = current in pins
        require(known or released(), "binary")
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
            if not known:
                try:
                    with binary.with_name("previous-" + current).open("xb") as backup:
                        backup.write(binary.read_bytes())
                except FileExistsError:
                    pass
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
    require(not upgrade or pair_info, "pair")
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
print(json.dumps({"protocol": 1, "machine": machine, "replaced": True} if upgrade
                 else {"protocol": 1, "machine": machine, "paired": True}))
