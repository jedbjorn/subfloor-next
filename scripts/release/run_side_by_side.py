"""Run commands side by side, each with its own log, and say how each ended."""
from collections import Counter
from concurrent.futures import ThreadPoolExecutor
import os
from pathlib import Path
import signal
import subprocess
import sys
import threading
import time
from typing import NamedTuple

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "tests"))
from suites import SKIPPED

# A test that hangs: it gets Ctrl-C to clean up after itself, then a minute.
LIMIT = 1200
RETRY_LIMIT = 5
MOST = 10  # More at once only wait for each other.


def suite_environment(env):
    # Each suite creates a private directory. In its user namespace /home
    # is unmapped, while /tmp is a trusted sticky root. Keep paths short
    # for PostgreSQL and the update clone's copy of the build on disk.
    return {"SF_UPDATE_SCRATCH": "/var/tmp", **env, "TMPDIR": "/tmp"}


class Result(NamedTuple):
    name: str
    passed: bool
    seconds: float
    skipped: str = ""  # why it tested nothing; then it did not pass either


def one(name, command, logs, env):
    # Chromium must not wake services on the loan account's session bus.
    # test-all passes its suite environment; test-upgrade inherits ours.
    env = dict(os.environ if env is None else env)
    env.pop("DBUS_SESSION_BUS_ADDRESS", None)
    log = logs / f"{name}.log"
    # What the suite uses of this checkout (suites.note_files), for a next try.
    env["SF_SUITE_FILES"] = str((logs / f"{name}.files").resolve())
    Path(env["SF_SUITE_FILES"]).unlink(missing_ok=True)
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
    seconds = time.monotonic() - start
    if code == SKIPPED and (reason := why_skipped(log)):
        print(f"skipped {name} ({seconds:.0f}s): {reason}\n", end="", flush=True)
        return Result(name, False, seconds, reason)
    # A failure says why at once: Subfloor brings a line that starts with
    # FAILED to the agent that started this run while the other suites go on.
    line = f"{'ok    ' if code == 0 else 'FAILED'} {name} ({seconds:.0f}s)"
    if code:
        line += f", exit code {code}{ending(name, log)}"
    # One write, so that suites ending together keep their own lines.
    print(line + "\n", end="", flush=True)
    return Result(name, code == 0, seconds)


def why_skipped(log):
    """The reason suites.skip() left. Without one the exit code is a failure like any other."""
    reasons = [line for line in log.read_text(errors="replace").splitlines() if line.startswith("Skipped: ")]
    return reasons[-1].removeprefix("Skipped: ") if reasons else ""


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


def run(commands, logs, jobs, env=None, ended=lambda result: None):
    """First pass: `commands` is {name: argv}, started in that order. `ended` hears of each result at once."""
    def noted(name, command):
        result = one(name, command, logs, env)
        ended(result)
        return result

    logs.mkdir(parents=True, exist_ok=True)
    for name in commands:
        (logs / f"{name}.first.log").unlink(missing_ok=True)
    over, seen = threading.Event(), []
    watcher = threading.Thread(target=watch, args=(over, seen), daemon=True)
    watcher.start()
    with ThreadPoolExecutor(jobs) as pool:
        ends = [pool.submit(noted, name, command) for name, command in commands.items()]
        results = [end.result() for end in ends]
    over.set()
    watcher.join()
    if commands:
        line = f"{jobs} side by side: load up to {max(load for load, _ in seen):.1f}"
        if seen[0][1] is not None:
            line += f", least free memory {min(free for _, free in seen):.1f} GiB"
        print(line + ".", flush=True)
    return results


def ending(name, log):
    lines = log.read_text(errors="replace").splitlines()
    return f"\n--- {name}, the end of {log}\n" + "\n".join(lines[-120:])


def finish(results, commands, logs, env=None, ended=lambda result: None, kept={}, summarized=lambda text: None):
    """After all first passes, retry a few failures alone and report the final result.
    `kept` is {name: commit} for what passed in an earlier try and did not run now."""
    skipped = {r.name: r.skipped for r in results if r.skipped}
    failed = [r.name for r in results if not r.passed and not r.skipped]
    times = {r.name: [r.seconds] for r in results if not r.skipped}
    recovered, failed_twice = [], []
    if 0 < len(failed) <= RETRY_LIMIT:
        print("Running again, one at a time: " + ", ".join(failed) + ".", flush=True)
        for name in failed:
            (logs / f"{name}.log").rename(logs / f"{name}.first.log")
            retry = one(name, commands[name], logs, env)
            ended(retry)
            times[name].append(retry.seconds)
            (recovered if retry.passed else failed_twice).append(name)
        failed = failed_twice
    elif failed:
        print(f"No second run: {len(failed)} failed on the first run (limit: {RETRY_LIMIT}).", flush=True)

    for name in failed:
        if failed_twice:
            print(ending(name, logs / f"{name}.first.log"))
        print(ending(name, logs / f"{name}.log"))
    print("\nSuite times, slowest first:")
    for name in sorted(times, key=lambda n: sum(times[n]), reverse=True):
        attempts = times[name]
        detail = f" (first {attempts[0]:.2f}s, retry {attempts[1]:.2f}s)" if len(attempts) > 1 else ""
        print(f"{sum(attempts):8.2f}s  {name}{detail}")
    if skipped:
        print("\nSkipped, so not tested on this computer:")
        for name, reason in skipped.items():
            print(f"  {name}: {reason}")
    total = len(commands) + len(kept)
    summary = f"{total - len(failed) - len(skipped)} of {total} passed" + (f", {len(skipped)} skipped." if skipped else ".")
    if recovered:
        summary += " Passed on a second run: " + ", ".join(recovered) + "."
    if failed:
        summary += (" Failed twice: " if failed_twice else " Failed: ") + ", ".join(failed) + "."
    if kept:
        summary += f" {len(commands)} run now, " + ", ".join(
            f"{count} passed on {commit[:8]}" for commit, count in Counter(kept.values()).most_common()) + " with the same app."
    summarized(summary)
    print("\n" + summary)
    return 1 if failed else 0


def width():
    """How many suites this computer carries now: each has a server, a database and often a browser.
    What the app and other work hold in memory is not counted on. SF_SUITES_AT_ONCE sets another number."""
    if chosen := os.environ.get("SF_SUITES_AT_ONCE"):
        return max(1, int(chosen))
    memory = free_memory() or os.sysconf("SC_PAGE_SIZE") * os.sysconf("SC_PHYS_PAGES") / 2**30
    return max(1, min(MOST, (os.cpu_count() or 1) // 3, int(memory // 4)))
