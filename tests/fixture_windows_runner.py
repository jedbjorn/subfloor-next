"""A fake Windows dev account for integration.py --components.

Runs the real scripts/subfloor-dev-runner with only the Windows programs
replaced: PowerShell's signature check, dos-win-mcp's setup and its service
status. Every command line the runner builds is checked here. Never opens a
network connection and never runs a downloaded file.

    python3 -I fixture_windows_runner.py RUNNER HOME LOG
"""
import contextlib
import fcntl
import io
import json
import os
from pathlib import Path
import runpy
import stat
import sys
import time

RUNNER, HOME, LOG = sys.argv[1:4]
home = Path(HOME)
local = home / "AppData" / "Local"
os.environ.clear()
os.environ.update(HOME=str(home), LOCALAPPDATA=str(local), USERPROFILE=str(home), PATH="/usr/bin:/bin",
                  SystemRoot="C:\\Windows", ProgramFiles=str(home / "Program Files"),
                  SF_FIXTURE_DECOY="must-not-reach-children")
G = runpy.run_path(RUNNER, run_name="windows_fixture")["main"].__globals__
record = local / "dos-win-mcp" / "install.json"
python = local / "Programs" / "dos-win-mcp" / "python" / "python.exe"
QUIET = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/MODE=quiet"]


def fault():
    path = home / "fault"
    return path.read_text().strip() if path.exists() else ""


def note(**entry):
    with open(LOG, "a") as log:
        log.write(json.dumps(entry) + "\n")


@contextlib.contextmanager
def slot():
    with (home / ".config/subfloor-next/runner.lock").open("a+b") as lock:
        try:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError:
            yield False
        else:
            yield True


def private_directory(info):
    return stat.S_ISDIR(info.st_mode) and stat.S_IMODE(info.st_mode) == 0o700


def execute(command, cwd, env, *, stdin=None, limit=32768, timeout=900, end=False):
    if command[:6] == ["pwsh", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]:
        assert end and "echo check" in Path(command[6]).read_text(encoding="utf-8-sig")
        assert (Path(cwd) / "calculator.py").is_file()
        assert Path(cwd).parent.parent == home / ".sf" and len(str(cwd)) <= len(str(home)) + 25
        assert (Path(env["SF_TEST_FILES"]) / "private.rfa").read_bytes() == b"private sample"
        (home / "checking").touch()
        for _ in range(300):
            if not (home / "hold-check").exists():
                return 0, "verified with Windows runner"
            time.sleep(.1)
        raise AssertionError("Windows check did not resume")
    if command[:4] == ["pwsh", "-NoProfile", "-NonInteractive", "-Command"] and "$PSVersionTable" in command[4]:
        # The Windows add-on's own setup test, unchanged from v1.
        return 0, "7.4.0\r\ngit version 2.50.0.windows.1\r\n"
    if Path(command[0]).name == "chrome-headless-shell.exe":
        # The Browser add-on's setup test: one blank page, a profile of its own.
        assert command[-1] == "data:text/html,<p>subfloor</p>" and command[-2] == "--dump-dom", command
        assert f"--user-data-dir={Path(cwd) / 'profile'}" in command
        assert env["HOME"] == env["USERPROFILE"] == str(home) and env["TEMP"] == str(cwd)
        assert env["SF_FIXTURE_DECOY"] == "must-not-reach-children"
        if fault() == "nochrome":
            return 0xC0000135, ""
        return 0, "private warning\r\n<html><head></head><body><p>subfloor</p></body></html>\r\n"
    # Children start from the account's folders only.
    assert "SF_FIXTURE_DECOY" not in env and "HOME" not in env, env
    assert env["LOCALAPPDATA"] == str(local) and env["TEMP"] == str(cwd)
    assert Path(cwd).parent == home / ".sf"
    name = Path(command[0]).name
    if command[:4] == ["pwsh", "-NoProfile", "-NonInteractive", "-Command"]:
        assert len(command) == 5 and command[4] == G["SIGNATURE"], command
        setup = Path(env["SF_COMPONENT"])
        assert setup.parent == Path(cwd) and setup.name == "dos-win-mcp-setup.exe"
        signer = "Someone Else LLC" if fault() == "unsigned" else "AnJ Arch-Tech LLC"
        return 0, f"Valid\r\n{signer}\r\n"
    if name == "dos-win-mcp-setup.exe":
        assert Path(command[0]).parent == Path(cwd) and command[1:5] == QUIET, command
        assert command[5] == "/LOG=" + str(Path(cwd) / "setup.log") and len(command) in (6, 7), command
        assert len(command) == 6 or (not record.exists() and command[6].startswith("/PORT=")), command
        assert limit <= 4096 and timeout <= 900
        version = Path(command[0]).read_bytes().decode().split()[-1]
        note(op="setup", version=version, args=command[1:])
        if fault() == "busy":
            return 7, "private: files in use"
        if fault() == "failed":
            (Path(cwd) / "setup.log").write_text("Setup started\nERROR: private tool text\n")
            return 9, "private: a step failed"
        record.parent.mkdir(parents=True, exist_ok=True)
        record.write_text(json.dumps({"mode": "quiet", "version": version, "app": "private", "port": 8765}))
        python.parent.mkdir(parents=True, exist_ok=True)
        python.write_text("fake")
        return 0, ""
    if Path(command[0]) == python:
        assert command[1:] == ["-I", "-B", "-m", "dos_win_mcp", "service", "status", "--json"], command
        state = "stopped" if fault() == "stopped" else "running"
        version = json.loads(record.read_text())["version"]
        return 0, "private warning on stderr\n" + json.dumps(
            {"ok": True, "state": state, "version": version, "elevated": fault() == "elevated", "pid": 4})
    raise AssertionError(command)


class Tee(io.RawIOBase):
    """The header line again, then the rest of standard input."""
    def __init__(self, head, rest):
        self.head, self.rest = head, rest

    def readable(self):
        return True

    def readinto(self, buffer):
        if self.head:
            n = min(len(buffer), len(self.head))
            buffer[:n], self.head = self.head[:n], self.head[n:]
            return n
        data = self.rest.read1(len(buffer))
        buffer[:len(data)] = data
        return len(data)


head = sys.stdin.buffer.readline(65537)
with contextlib.suppress(ValueError):
    request = json.loads(head)
    note(op=request.get("operation"), id=request.get("id"), version=request.get("version"),
         size=request.get("size"))
sys.stdin = io.TextIOWrapper(io.BufferedReader(Tee(head, sys.stdin.buffer)))
G.update(SYSTEM="windows", SHELL="pwsh", runner_slot=slot, execute=execute, private_directory=private_directory,
         windows_drive_job=lambda: None)
sys.argv = [RUNNER]
try:
    G["main"]()
except Exception:
    sys.exit("Dev runner failed. Check pairing, dependencies, storage and candidate size.")
