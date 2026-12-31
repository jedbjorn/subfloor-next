"""Run commands side by side, each with its own log, and say how each ended."""
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import signal
import subprocess
import threading
import time

# A test that hangs: it gets Ctrl-C to clean up after itself, then a minute.
LIMIT = 1200
RETRY_LIMIT = 5


def suite_environment(env):
    # Each suite creates a private directory. In its user namespace /home
    # is unmapped, while /tmp is a trusted sticky root. Keep paths short
    # for PostgreSQL and the update clone's copy of the build on disk.
    return {"SF_UPDATE_SCRATCH": "/var/tmp", **env, "TMPDIR": "/tmp"}


def one(name, command, logs, env):
    # Chromium must not wake services on the loan account's session bus.
    # test-all passes its suite environment; test-upgrade inherits ours.
    env = dict(os.environ if env is None else env)
    env.pop("DBUS_SESSION_BUS_ADDRESS", None)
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
    # A failure says why at once: Subfloor brings a line that starts with
    # FAILED to the agent that started this run while the other suites go on.
    line = f"{'ok    ' if code == 0 else 'FAILED'} {name} ({time.monotonic() - start:.0f}s)"
    if code:
        line += f", exit code {code}{ending(name, log)}"
    # One write, so that suites ending together keep their own lines.
    print(line + "\n", end="", flush=True)
    return name if code else None


def free_memory():
    """In GiB, or None where the system has no /proc/meminfo."""
    try:
        text = Path("/proc/meminfo").read_text()
    except FileNotFoundError:
        return None
    return int(text.split("MemAvailable:")[1].split()[0]) / 2**20


def watch(ended, seen):
    """Note the highest load and the least free memory until `ended`."""
    while True:
        seen.append((os.getloadavg()[0], free_memory()))
        if ended.wait(2):
            return


def run(commands, logs, jobs, env=None):
    """First pass: `commands` is {name: argv}, started in that order. Returns the names that failed."""
    logs.mkdir(parents=True, exist_ok=True)
    for name in commands:
        (logs / f"{name}.first.log").unlink(missing_ok=True)
    ended, seen = threading.Event(), []
    watcher = threading.Thread(target=watch, args=(ended, seen), daemon=True)
    watcher.start()
    with ThreadPoolExecutor(jobs) as pool:
        ends = [pool.submit(one, name, command, logs, env) for name, command in commands.items()]
        failed = [end.result() for end in ends if end.result()]
    ended.set()
    watcher.join()
    if commands:
        line = f"{jobs} side by side: load up to {max(load for load, _ in seen):.1f}"
        if seen[0][1] is not None:
            line += f", least free memory {min(free for _, free in seen):.1f} GiB"
        print(line + ".", flush=True)
    return failed


def ending(name, log):
    lines = log.read_text(errors="replace").splitlines()
    return f"\n--- {name}, the end of {log}\n" + "\n".join(lines[-30:])


def finish(failed, commands, logs, env=None):
    """After all first passes, retry a few failures alone and report the final result."""
    recovered, failed_twice = [], []
    if 0 < len(failed) <= RETRY_LIMIT:
        print("Running again, one at a time: " + ", ".join(failed) + ".", flush=True)
        for name in failed:
            (logs / f"{name}.log").rename(logs / f"{name}.first.log")
            (failed_twice if one(name, commands[name], logs, env) else recovered).append(name)
        failed = failed_twice
    elif failed:
        print(f"No second run: {len(failed)} failed on the first run (limit: {RETRY_LIMIT}).", flush=True)

    for name in failed:
        if failed_twice:
            print(ending(name, logs / f"{name}.first.log"))
        print(ending(name, logs / f"{name}.log"))
    total = len(commands)
    summary = f"{total - len(failed)} of {total} passed."
    if recovered:
        summary += " Passed on a second run: " + ", ".join(recovered) + "."
    if failed:
        summary += (" Failed twice: " if failed_twice else " Failed: ") + ", ".join(failed) + "."
    print("\n" + summary)
    return 1 if failed else 0


def width():
    """How many suites this machine carries: each has a server, a database and often a browser.
    SF_SUITES_AT_ONCE sets another number."""
    if chosen := os.environ.get("SF_SUITES_AT_ONCE"):
        return max(1, int(chosen))
    memory = os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / 2**30
    return max(1, min((os.cpu_count() or 1) // 4, int(memory // 6)))


ROOT = Path(__file__).resolve().parents[2]
