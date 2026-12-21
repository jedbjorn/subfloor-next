"""One Subfloor server per computer. Runs in a private network namespace, so
the computer-wide claim here never meets a real server on this machine."""
import os
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
HOST = ROOT / "target/debug/subfloord"
RUNNING = b"Subfloor is already running on this computer."
CLAIM = "@dev.subfloor.server"


def claimed():
    return any(line.split()[-1] == CLAIM for line in Path("/proc/net/unix").read_text().splitlines()[1:]
               if len(line.split()) > 7)


def env(tmp, state, port, database, **extra):
    return {"PATH": os.environ["PATH"], "HOME": str(tmp), "SF_STATE": str(tmp / state), "SF_PORT": str(port),
            "SF_OPENCODE": "off", "SF_DATABASE_URL": f"postgresql://subfloor@localhost/subfloor?host={database}",
            **extra}


def run(environment):
    return subprocess.run([str(HOST)], env=environment, capture_output=True, timeout=20)


def inside():
    with tempfile.TemporaryDirectory() as directory:
        tmp = Path(directory)
        stall, missing = tmp / "stall", tmp / "missing"
        stall.mkdir()
        # A database that never answers keeps the first server waiting, holding its claim.
        database = socket.socket(socket.AF_UNIX)
        database.bind(str(stall / ".s.PGSQL.5432"))
        database.listen(8)
        first = subprocess.Popen([str(HOST)], env=env(tmp, "first", 41001, stall),
                                 stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            until = time.monotonic() + 10
            while not claimed():
                assert first.poll() is None and time.monotonic() < until, "first server never claimed"
                time.sleep(.02)
            # Another state directory and port, or the same state: refused with one sentence.
            for refused in (run(env(tmp, "second", 41002, missing)), run(env(tmp, "first", 41003, missing))):
                assert refused.returncode and refused.stderr.strip().endswith(RUNNING), refused
            # The development escape claims only its own separate state directory.
            scratch = run(env(tmp, "scratch", 41004, missing, SF_SCRATCH_SERVER="1"))
            assert scratch.returncode and RUNNING not in scratch.stderr, scratch
            assert b"PostgreSQL connection failed" in scratch.stderr, scratch
            assert first.poll() is None, "the first server stopped waiting too early"
        finally:
            first.kill()
            first.wait()
        # A server that dies leaves no claim behind.
        assert not claimed()
        after = run(env(tmp, "second", 41002, missing))
        assert after.returncode and RUNNING not in after.stderr, after
        assert b"PostgreSQL connection failed" in after.stderr, after
    print("✓ One server per computer: another state or port and the same state refused, "
          "the scratch escape claims only its own state, and a killed server leaves no claim", flush=True)


def exercise():
    subprocess.run(["unshare", "-rn", sys.executable, "-B", __file__, "--inside"], check=True, timeout=120)


if __name__ == "__main__":
    inside() if "--inside" in sys.argv else exercise()
