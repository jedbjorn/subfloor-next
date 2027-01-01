"""The vault's password, shared by the suites that close and open a vault."""
import ctypes
import json
import os
import socket
import subprocess
import time
from pathlib import Path

from waiting import until

# Made-up ones. None may appear in an answer, a log, an event or the database.
PASSWORD = "first example password words"
SECOND = "second example password words"
THIRD = "third example password words"
CODE = "SFK1-000G-40R4-0M30-E209-185G-R38E-1W81-24GK-4GYN"
SECRETS = [PASSWORD, SECOND, THIRD, CODE, CODE.replace("-", "")[4:]]
CLOSED = "The vault is closed. Open it with the password on the Vault page."


def keepers(h):
    """The keeper's processes of this state folder."""
    wanted = os.fsencode(h.state / "keeper/key.sock")
    found = []
    for entry in Path("/proc").iterdir():
        try:
            if entry.name.isdigit() and wanted in (entry / "cmdline").read_bytes().split(b"\0"):
                found.append(int(entry.name))
        except OSError:
            pass
    return found


def protect(h, password=PASSWORD):
    assert h.request("vault/password", {"password": password, "code": CODE}, timeout=30) == {"state": "ready"}


def reboot(h, launch=True):
    """As after a start of the computer: server and keeper are both gone."""
    h.stop()
    for pid in keepers(h):
        os.kill(pid, 9)
    until(lambda: not keepers(h), "the keeper to end", 10)
    if launch:
        h.launch()


def unlock(h, password=PASSWORD):
    assert h.request("vault/open", {"password": password}, timeout=30) == {"state": "ready"}


def holds(folder, needle):
    """The files below the folder with these bytes in them."""
    found = []
    for path in Path(folder).rglob("*"):
        try:
            if path.is_file() and not path.is_symlink() and needle in path.read_bytes():
                found.append(str(path))
        except OSError:
            pass
    return found


def refused(pid):
    """What another program of this account gets to see of the keeper: nothing."""
    for name in ("mem", "environ", "maps", "auxv"):
        try:
            with open(f"/proc/{pid}/{name}", "rb") as file:
                file.read(1)
            return name
        except PermissionError:
            pass
    for name in ("fd", "map_files"):
        try:
            os.listdir(f"/proc/{pid}/{name}")
            return name
        except PermissionError:
            pass
    libc = ctypes.CDLL(None, use_errno=True)
    attach, seize = 16, 0x4206
    for request in (attach, seize):
        if libc.ptrace(request, pid, None, None) != -1:
            return "ptrace"
    pidfd = os.pidfd_open(pid)
    try:
        if libc.syscall(438, pidfd, 3, 0) != -1:  # pidfd_getfd
            return "pidfd_getfd"
    finally:
        os.close(pidfd)
    return None


def check(h, entry, value, clean):
    """Set, restart, crash, a start of the computer, tries, change, recover. `entry` is
    a stash entry that reveals `value`."""
    api, key = h.request, h.state / "vault.key"

    def reveals():
        assert api(f"vault/entries/{entry}/reveal", {})["value"] == value

    def error(path, body, status, **kw):
        data = api(path, body, status=status, timeout=30, **kw)
        for secret in SECRETS:
            assert secret not in json.dumps(data), path
        return data["error"]

    def bell(**kw):
        return [(i["source"], i["level"]) for i in api("attention", **kw)["items"]
                if i["source"] in ("vault-unprotected", "vault-closed", "vault-locked")]

    assert bell() == [("vault-unprotected", "amber")] and not bell(remote=h.USER)
    assert api("vault")["protected"] is False and api("vault", remote=h.USER)["protected"] is None
    master = key.read_bytes()
    old = h.state / "vault.key.20260101T000000Z.old"
    old.write_bytes(master)
    old.chmod(0o600)
    # Only the owner, and only good ones.
    for path, body in (("password", {"password": PASSWORD, "code": CODE}), ("open", {"password": PASSWORD}), ("without", {})):
        api("vault/" + path, body, remote=h.USER, status=403)
    assert error("vault/password", {"password": "short", "code": CODE}, 400) == "Use at least 16 characters."
    assert error("vault/password", {"password": PASSWORD, "code": CODE[:-1] + "0"}, 400) == "Check the recovery code."
    assert error("vault/password", {"password": 12, "code": CODE}, 400) == "Check the request fields."
    assert key.read_bytes() == master
    protect(h)
    assert not bell() and api("vault")["protected"] is True
    assert not old.exists() and not holds(h.state, master)
    assert key.stat().st_mode & 0o777 == 0o600
    assert api("vault")["entries"] and all(e["was_readable"] for e in api("vault")["entries"] if not e["locked"])
    reveals()
    assert error("vault/password", {"password": SECOND, "code": CODE}, 409)
    print("✓ A password locks the key file; no readable copy of the key is left", flush=True)

    # The keeper: nobody else gets in, and the next server needs no password.
    [keeper] = keepers(h)
    assert refused(keeper) is None, refused(keeper)
    with socket.socket(socket.AF_UNIX) as other:
        other.connect(str(h.state / "keeper/key.sock"))
        other.settimeout(10)
        assert other.recv(64) == b""
    h.stop()
    h.launch()
    reveals()
    h.crash()
    h.launch()
    reveals()
    assert keepers(h) == [keeper] and not bell()
    print("✓ Restart and crash ask for nothing; the keeper refuses a second program and every look inside", flush=True)

    reboot(h)
    state = api("vault")
    assert (state["state"], state["lock"], state["message"]) == ("locked", "password", CLOSED)
    assert bell() == [("vault-closed", "red")] and not bell(remote=h.USER)
    told = api("vault", remote=h.USER)
    assert told["message"] == "The vault is closed until the server owner opens it. Your work then goes on by itself."
    assert error(f"vault/entries/{entry}/reveal", {}, 409) == CLOSED
    error("vault/open", {"password": PASSWORD}, 403, remote=h.USER)
    for _ in range(6):
        assert error("vault/open", {"password": "not the example password"}, 400) == "That is not the password."
    assert error("vault/open", {"password": PASSWORD}, 429) == "Too many wrong tries. Wait a minute, then try again."
    waited = time.monotonic()

    def opens():
        try:
            return unlock(h) or True
        except AssertionError as tried:
            assert tried.args[0][2] == 429, tried
    until(opens, "the minute to pass", 90, 2)
    assert time.monotonic() - waited > 50
    reveals()
    assert not bell()
    print("✓ After a start of the computer the vault is closed; the sixth wrong try costs a minute, then it opens", flush=True)

    # From any of the owner's devices. The old file and password open nothing.
    before = key.read_bytes()
    assert error("vault/password", {"password": SECOND, "code": CODE, "current": THIRD}, 400) == "That is not the password."
    assert key.read_bytes() == before
    api("vault/password", {"password": SECOND, "code": CODE, "current": PASSWORD}, remote=h.OWNER, timeout=30)
    reveals()
    reboot(h, launch=False)
    after = key.read_bytes()
    key.write_bytes(before)
    h.launch()
    assert api("vault")["lock"] == "different_key"
    error("vault/open", {"password": PASSWORD}, 409)
    h.stop()
    key.write_bytes(after)
    h.launch()
    error("vault/open", {"password": PASSWORD}, 400)
    typed(h, ["open"], [SECOND])
    reveals()
    reboot(h)
    assert error("vault/password", {"password": THIRD, "code": CODE, "recovery": CODE[:-4] + "0000"}, 400) \
        == "That is not the recovery code."
    api("vault/password", {"password": THIRD, "code": CODE, "recovery": CODE.lower()}, timeout=30)
    reveals()
    assert h.sql("SELECT string_agg(action || ':' || remote, ',' ORDER BY id) FROM vault_events "
                 "WHERE entry_id IS NULL AND action IN ('set','open','changed','recovered')") == \
        "set:false,open:false,changed:true,open:false,recovered:false"
    dump = subprocess.run(["pg_dump", "--no-owner", "postgres"], capture_output=True, check=True,
                          env={**h.env, "PGHOST": str(h.state / "pg")}).stdout.decode()
    log = (h.state.parent / "daemon.log").read_text(errors="replace")
    for text in (dump, log):
        clean(text, "dump or log")
        assert not [s for s in SECRETS if s in text]
    print("✓ Change and recover; the old file and password open nothing; nothing of them in answers, log or database", flush=True)


def typed(h, args, lines):
    """sf vault in a terminal. What it shows never has what was typed."""
    ours, theirs = os.openpty()
    proc = subprocess.Popen(["scripts/subfloor", "cli", "vault", *args], env=h.env, stdin=theirs, stdout=theirs, stderr=theirs)
    os.close(theirs)
    shown = ""
    try:
        for line in [*lines, None]:
            while line is not None and not shown.endswith(": "):
                shown += os.read(ours, 4096).decode()
            if line is None:
                break
            if callable(line):
                line = line(shown)
            os.write(ours, line.encode() + b"\n")
            shown += "\n"
        while True:
            try:
                part = os.read(ours, 4096)
            except OSError:
                break
            if not part:
                break
            shown += part.decode()
        assert proc.wait(timeout=60) == 0, shown
    finally:
        proc.kill()
        proc.wait()
        os.close(ours)
    assert not [s for s in (PASSWORD, SECOND, THIRD) if s in shown]
    return shown
