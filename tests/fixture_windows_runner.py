"""A fake Windows dev account for integration.py --components.

Runs the real scripts/subfloor-dev-runner with stand-ins for Windows programs
and the desktop task. Never opens a network connection or runs a downloaded file.

    python3 -I fixture_windows_runner.py RUNNER HOME LOG
"""
import contextlib
import ctypes
import fcntl
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import stat
import sys
import tempfile
import time
from types import SimpleNamespace
from unittest.mock import patch

RUNNER, HOME, LOG = sys.argv[1:4]
home = Path(HOME)
local = home / "AppData" / "Local"
git = shutil.which("git") or "/usr/bin/git"
commands = home / "example-bin"
commands.mkdir(exist_ok=True)
if not (commands / "git").exists():
    (commands / "git").symlink_to(git)
os.environ.clear()
os.environ.update(HOME=str(home), LOCALAPPDATA=str(local), USERPROFILE=str(home), PATH=str(commands),
                  SystemRoot="C:\\Windows", ProgramFiles=str(home / "Program Files"),
                  ProgramW6432=str(home / "Program Files"),
                  SF_FIXTURE_DECOY="must-not-reach-children")
G = runpy.run_path(RUNNER, run_name="windows_fixture")["main"].__globals__
record = local / "dos-win-mcp" / "install.json"
python = local / "Programs" / "dos-win-mcp" / "python" / "python.exe"
QUIET = ["/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART", "/MODE=quiet"]
awake = False


def execution_state(flags):
    global awake
    assert flags in (0x80000001, 0x80000000)
    awake = flags == 0x80000001
    return 1


ctypes.windll = SimpleNamespace(kernel32=SimpleNamespace(SetThreadExecutionState=execution_state))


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


@contextlib.contextmanager
def open_check_input(path, create=False):
    # Stand in for a Windows handle with delete-on-close sharing.
    with path.open("x+b" if create else "rb") as source:
        try:
            yield source
        finally:
            if create:
                path.unlink()


def launch_desktop_check(path):
    # Give the real runner the staged header and candidate as the task would.
    with tempfile.TemporaryDirectory(prefix="w-", dir=path.parent) as scratch, \
            open_check_input(path) as source, io.TextIOWrapper(source, encoding="utf-8") as stdin, \
            patch.object(sys, "stdin", stdin), patch.dict(os.environ, TMP=scratch, TEMP=scratch, TMPDIR=scratch):
        G["main"](desktop=True)


def execute(command, cwd, env, *, stdin=None, limit=32768, timeout=900, end=False):
    if "-File" in command:
        assert awake
        assert command[:7] == ["pwsh", "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File", command[-1]]
        assert end and "echo check" in Path(command[-1]).read_text(encoding="utf-8-sig")
        assert env["ProgramW6432"] == str(home / "Program Files")
        assert env["LOCALAPPDATA"] == str(local) and env["USERPROFILE"] == str(home)
        assert env["HOME"] == str(home) and env["GIT_TERMINAL_PROMPT"] == "0"
        assert env["TMP"] == env["TEMP"] == env["TMPDIR"] == str(Path(command[-1]).parent)
        candidate = Path(cwd)
        assert candidate.name == "workspace" and candidate.parent.name.startswith("w-")
        assert candidate.parent.parent == home / ".sf"
        assert len(str(candidate / "calculator.py")) <= 260
        assert (candidate / "calculator.py").is_file()
        sample = candidate.joinpath(*(["example-" + "x" * 60] * 5), "example.txt")
        assert len(str(sample)) > 260 and sample.read_text() == "example long path\n"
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
if len(head) == 65 and all(c in b"0123456789abcdef" for c in head[:-1]):
    assert head.endswith(b"\n")
    head = sys.stdin.buffer.readline(65537)
with contextlib.suppress(ValueError):
    request = json.loads(head)
    note(op=request.get("operation"), id=request.get("id"), version=request.get("version"),
         size=request.get("size"))
    if request.get("operation") == "component" and fault() == "malformed":
        print("example Windows runner returned a broken receipt")
        print("ghp_" + "Q" * 36, file=sys.stderr)
        sys.exit(0)
sys.stdin = io.TextIOWrapper(io.BufferedReader(Tee(head, sys.stdin.buffer)))
G.update(SYSTEM="windows", SHELL="pwsh", runner_slot=slot, execute=execute, private_directory=private_directory,
         open_check_input=open_check_input, launch_desktop_check=launch_desktop_check, windows_drive_job=lambda: None)
sys.argv = [RUNNER]
run = G["sp"].run

def windows_git(argv, *args, **kwargs):
    assert Path(argv[0]).name not in {"sh", "bash"}, argv
    if Path(argv[0]).name == "git":
        assert "core.longpaths=true" in argv, "Windows Git cannot open paths past 260 characters without core.longpaths"
        assert kwargs["env"]["GIT_CONFIG_GLOBAL"] == os.devnull
        assert "timeout" not in kwargs
    return run(argv, *args, **kwargs)

G["sp"].run = windows_git
try:
    G["main"]()
    assert not awake
except Exception as error:
    sys.exit(f"Dev runner failed: {error}")
