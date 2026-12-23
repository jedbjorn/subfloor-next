"""A suite's private folder, and nothing left of it: a detached database or
agent outlives a killed run and keeps its folder, in /tmp in memory.

The folder names its owner process. Leaving it, also on a signal to stop,
stops what still runs from it. After a SIGKILL the next run does that, only
for folders whose owner is certainly gone: other suites run at the same time."""
from contextlib import contextmanager
from pathlib import Path
import os
import shutil
import signal
import stat
import sys
import tempfile
import time

OWNER = ".test-owner"
# SIGINT too: a suite started in the background inherits it ignored.
STOP = (signal.SIGINT, signal.SIGTERM, signal.SIGHUP)


def _started(pid):
    try:
        return Path(f"/proc/{pid}/stat").read_text().rpartition(")")[2].split()[19]
    except (OSError, IndexError):
        return None


def _here():
    return [Path("/proc/sys/kernel/random/boot_id").read_text().strip(), os.readlink("/proc/self/ns/pid")]


def _abandoned(folder):
    try:
        info = folder.lstat()
        if not stat.S_ISDIR(info.st_mode) or info.st_uid != os.getuid():
            return False
        boot, space, pid, started = (folder / OWNER).read_text().split()
    except (OSError, ValueError):
        return False  # Not ours to judge.
    now = _here()
    # A process of another PID namespace cannot be seen from here.
    return boot != now[0] or space == now[1] and _started(pid) != started


def _users(folder):
    """Processes started with this folder in their environment. ssh-agent
    hides its own, so there the command line has to do."""
    needle, found = os.fsencode(str(folder)), []
    for entry in Path("/proc").iterdir():
        if not entry.name.isdigit() or int(entry.name) == os.getpid():
            continue
        try:
            if entry.stat().st_uid != os.getuid() and (entry / "comm").read_text() != "ssh-agent\n":
                continue
            try:
                values = [v.partition(b"=")[2] for v in (entry / "environ").read_bytes().split(b"\0")]
            except PermissionError:
                # Only there: an agent's sandbox names the folders it hides,
                # other suites' too, and from a user namespace nobody else's
                # environment can be read.
                if (entry / "comm").read_text() != "ssh-agent\n":
                    continue
                values = (entry / "cmdline").read_bytes().split(b"\0")
        except OSError:
            continue
        paths = [p for v in values for p in v.split(b":")]
        if any(p == needle or p.startswith(needle + b"/") for p in paths):
            found.append((int(entry.name), _started(entry.name)))
    return found


def _clear(folder):
    left = count = 0
    # SIGINT is PostgreSQL's fast shutdown; its SIGTERM waits for clients.
    for sign, patience in ((signal.SIGINT, 5), (signal.SIGKILL, 5)):
        users = _users(folder)
        count = max(count, len(users))
        for pid, started in users:
            if started and _started(pid) == started:
                try:
                    os.kill(pid, sign)
                except ProcessLookupError:
                    pass
        until = time.monotonic() + patience
        while (left := len(_users(folder))) and time.monotonic() < until:
            time.sleep(.05)
        if not left:
            break

    def again(function, path, _):
        try:
            os.chmod(os.path.dirname(path), 0o700)
            os.chmod(path, 0o700, follow_symlinks=False)
            function(path)
        except (OSError, NotImplementedError):
            pass

    # The owner goes last, so a cut-short removal is picked up again.
    for item in folder.iterdir():
        if item.is_dir() and not item.is_symlink():
            shutil.rmtree(item, onexc=again)
        elif item.name != OWNER:
            item.unlink(missing_ok=True)
    shutil.rmtree(folder, onexc=again)
    return count


def _quit(number, _):
    for one in STOP:
        signal.signal(one, lambda *_: None)  # Once: the cleanup runs to its end.
    raise SystemExit(128 + number)


@contextmanager
def folder(prefix, dir=None):
    parent = Path(dir or tempfile.gettempdir())
    for old in parent.glob(prefix + "*"):
        if _abandoned(old):
            try:
                count = _clear(old)
            except OSError:
                continue  # Another suite was faster.
            print(f"Cleared {old.name}, left by a killed run ({count} processes)", file=sys.stderr, flush=True)
    for one in STOP:
        signal.signal(one, _quit)
    path = Path(tempfile.mkdtemp(prefix=prefix, dir=dir)).resolve()
    (path / OWNER).write_text(" ".join([*_here(), str(os.getpid()), _started(os.getpid())]))
    try:
        yield str(path)
    finally:
        if count := _clear(path):
            print(f"Stopped {count} processes the suite left", file=sys.stderr, flush=True)
