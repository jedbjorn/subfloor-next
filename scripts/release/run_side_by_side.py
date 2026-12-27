"""Run commands side by side, each with its own log, and say how each ended."""
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import signal
import subprocess
import time

# A test that hangs: it gets Ctrl-C to clean up after itself, then a minute.
LIMIT = 1200


def suite_environment(env):
    # Each suite creates a private directory. In its user namespace /home
    # is unmapped, while /tmp is a trusted sticky root. Keep paths short
    # for PostgreSQL and the update clone's copy of the build on disk.
    return {"SF_UPDATE_SCRATCH": "/var/tmp", **env, "TMPDIR": "/tmp"}


def one(name, command, logs, env):
    log = logs / f"{name}.log"
    start = time.monotonic()
    with log.open("wb") as out:
        process = subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=out, stderr=subprocess.STDOUT,
                                   env=env, start_new_session=True)
        try:
            code = process.wait(LIMIT)
        except subprocess.TimeoutExpired:
            process.send_signal(signal.SIGINT)
            try:
                process.wait(60)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait()
            code = "none, it took too long"
    print(f"{'ok    ' if code == 0 else 'FAILED'} {name} ({time.monotonic() - start:.0f}s)"
          + ("" if code == 0 else f", exit code {code}"), flush=True)
    return name if code else None


def run(commands, logs, jobs, env=None):
    """`commands` is {name: argv}, started in that order. Returns the names that failed."""
    logs.mkdir(parents=True, exist_ok=True)
    with ThreadPoolExecutor(jobs) as pool:
        ends = [pool.submit(one, name, command, logs, env) for name, command in commands.items()]
        return [end.result() for end in ends if end.result()]


def finish(failed, logs, total):
    """The end of each failed log, then the exit code."""
    for name in failed:
        text = (logs / f"{name}.log").read_text(errors="replace").splitlines()
        print(f"\n--- {name}, the end of {logs / name}.log")
        print("\n".join(text[-30:]))
    print(f"\n{total - len(failed)} of {total} passed." + (" Failed: " + ", ".join(failed) if failed else ""))
    return 1 if failed else 0


def width():
    """How many suites this machine carries: each has a server, a database and often a browser."""
    memory = os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / 2**30
    return max(1, min((os.cpu_count() or 1) // 4, int(memory // 6)))


ROOT = Path(__file__).resolve().parents[2]
