"""Install or run the paired runner as the approved Windows SSH account."""
import hashlib
import json
import msvcrt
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


def inspect(path, directory=False):
    try:
        info = path.lstat()
    except FileNotFoundError:
        return None
    require(not info.st_file_attributes & stat.FILE_ATTRIBUTE_REPARSE_POINT)
    require(stat.S_ISDIR(info.st_mode) if directory else
            stat.S_ISREG(info.st_mode) and info.st_nlink == 1)
    return info


def fingerprint(path):
    info = inspect(path)
    require(info and info.st_size <= 131072, "binary")
    return hashlib.sha256(path.read_bytes()).hexdigest()


action, = sys.argv[1:]
require(os.name == "nt")
# Read only the pin. The child runner inherits the same stdin and reads the
# protocol request, including any input objects still waiting on the pipe.
pin = b""
while len(pin) < 65:
    block = sys.stdin.buffer.read1(65 - len(pin))
    require(block, "binary")
    pin += block
require(pin.endswith(b"\n") and all(c in b"0123456789abcdef" for c in pin[:-1]), "binary")
digest = pin[:-1].decode("ascii")
require(shutil.which("git") and (shutil.which("pwsh") or shutil.which("powershell")), "tools")
home = Path.home()
require(home.is_absolute() and home.resolve(strict=True) == home and inspect(home, True))
root = home / ".config" / "subfloor-next"
binary = root / "bin" / "subfloor-dev-runner"
pair = root / "dev-machine"
slot = root / "runner.lock"
for directory in (root.parent, root, binary.parent):
    inspect(directory, True)
inspect(slot)
paired = inspect(pair)
found = inspect(binary)

# Earlier paired Windows copies shipped with a .cmd alongside the Python file.
launcher = shutil.which("subfloor-dev-runner.cmd")

if action == "run":
    if found:
        require(paired, "pair")
        require(fingerprint(binary) == digest, "binary")
        sys.exit(subprocess.call([sys.executable, "-IS", str(binary)]))
    if paired:
        require(False, "binary")
    if launcher:
        sys.exit(subprocess.call(["cmd.exe", "/d", "/c", "subfloor-dev-runner.cmd"]))
    require(False, "missing")

require(action in ("install", "upgrade"))
request = json.loads(sys.stdin.buffer.readline(1024))
machine = str(uuid.UUID(request["machine"]))
require(request == {"protocol": 1, "operation": action, "machine": machine})
pins = sys.stdin.buffer.readline(8192)
require(pins.endswith(b"\n"))
known = set(pins.decode("ascii").strip().split(",")) | {digest}
data = sys.stdin.buffer.read(131073)
require(len(data) <= 131072 and hashlib.sha256(data).hexdigest() == digest)
if action == "upgrade":
    require(paired, "pair")
old = fingerprint(binary) if found else None
if old and old not in known:
    try:
        receipt = json.loads(subprocess.check_output(
            [sys.executable, "-IS", str(binary)],
            input=(json.dumps(dict(protocol=1, operation="status", machine=machine, inventory=False)) + "\n").encode(),
            stderr=subprocess.DEVNULL, timeout=25))
        version = tuple(map(int, receipt.get("runner_version", "").split(".")))
        require(receipt.get("machine") == machine and receipt.get("protocol") == 1
                and len(version) == 3 and (1, 0, 0) <= version <= tuple(map(int, "@RUNNER_VERSION@".split("."))), "binary")
    except (OSError, ValueError, subprocess.SubprocessError):
        require(False, "binary")
root.mkdir(parents=True, exist_ok=True)
binary.parent.mkdir(exist_ok=True)
with slot.open("a+b") as lock:
    try:
        lock.seek(0)
        msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
    except OSError:
        require(False, "busy")
    paired = inspect(pair)
    require(not paired or (paired.st_size <= 64 and pair.read_text().strip() == machine), "pair")
    found = inspect(binary)
    if found:
        current = fingerprint(binary)
        require(current == old and (action == "upgrade" or current == digest), "binary")
        changed = current != digest
    else:
        changed = True
    if changed:
        with tempfile.NamedTemporaryFile(dir=binary.parent, delete=False) as tmp:
            tmp.write(data)
            tmp.flush()
            os.fsync(tmp.fileno())
        try:
            if found:
                require(fingerprint(binary) == current, "binary")
                if current not in known:
                    try:
                        with binary.with_name("previous-" + current).open("xb") as backup:
                            backup.write(binary.read_bytes())
                    except FileExistsError:
                        pass
                os.replace(tmp.name, binary)
            else:
                os.rename(tmp.name, binary)  # On Windows rename never overwrites.
        finally:
            Path(tmp.name).unlink(missing_ok=True)
    if not paired:
        with pair.open("x", encoding="ascii") as output:
            output.write(machine + "\n")

receipt = {"protocol": 1, "machine": machine}
receipt.update({"replaced": changed} if action == "upgrade" else {"paired": True})
print(json.dumps(receipt))
