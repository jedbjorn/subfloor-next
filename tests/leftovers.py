"""Only run via integration.py --leftovers, on its disposable host and database.
On each provider: a turn that ends, is cancelled, whose harness dies or whose
server is killed leaves no process behind, children in their own sessions
included. And what the owner reads under Settings → Server: turns that stalled,
what became of them, and turns that died. SF_TIMEOUT is two seconds here."""
import time
from pathlib import Path

LEADS = {
    "codex": {"provider": "codex", "workload": "question", "model": "first"},
    "claude": {"provider": "claude", "workload": "question", "model": "sonnet"},
    "opencode": {"provider": "opencode", "workload": "question", "model": "demo/office-8107"},
}


def sleepers(arg):
    """Seen from the host, whatever a sandbox calls them."""
    count = 0
    for entry in Path("/proc").iterdir():
        if entry.name.isdigit():
            try:
                count += (entry / "cmdline").read_bytes() == f"sleep\0{arg}\0".encode()
            except OSError:
                pass
    return count


def until(check, what, timeout=40):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        if check():
            return
        time.sleep(.05)
    raise AssertionError(what() if callable(what) else what)


def exercise(h, project):
    api = h.request
    runs = f"projects/{project['id']}/runs"
    unique = time.time_ns()
    numbers = iter(range(1, 100))

    def start(provider, mode):
        arg = f"300.{unique}{next(numbers):02}"
        run = api(runs, {"kind": "ask", "prompt": f"LEAVE:{arg} {mode}", "selection": LEADS[provider]})
        return run, arg

    def record(run):
        return h.sql(f"SELECT coalesce(quiet,'-'),went_on,died,crashes,status FROM runs WHERE id='{run['id']}'").split("|")

    def ended(run, status):
        until(lambda: record(run)[4] == status, lambda: f"not {status}: {h.sql('SELECT status,progress,answer FROM runs ORDER BY created_at DESC LIMIT 1')}")

    def gone(arg, case):
        until(lambda: sleepers(arg) == 0, lambda: f"{case}: {sleepers(arg)} left", 10)

    def all_four(arg, case):
        until(lambda: sleepers(arg) == 4, lambda: f"{case}: {sleepers(arg)} of 4 started")

    before = api("server/turns")["recent"]
    for provider in LEADS:
        run, arg = start(provider, "ends")
        all_four(arg, provider)
        ended(run, "complete")
        gone(arg, f"{provider} ended")

        run, arg = start(provider, "stays")
        all_four(arg, provider)
        until(lambda: record(run)[0] == "stalled", lambda: f"{provider}: {record(run)}")
        api(f"runs/{run['id']}/cancel", {})
        ended(run, "cancelled")
        gone(arg, f"{provider} cancelled")
        assert record(run)[:3] == ["stalled", "f", "f"], (provider, record(run))

        run, arg = start(provider, "dies")
        ended(run, "failed")
        gone(arg, f"{provider} died")
        assert record(run)[2] == "t", (provider, record(run))

        for mode, quiet in (("pauses", "stalled"), ("works", "working")):
            run, arg = start(provider, mode)
            ended(run, "complete")
            gone(arg, f"{provider} {mode}")
            assert record(run)[:3] == [quiet, "t", "f"], (provider, mode, record(run))

        # The server is killed under it. After the start the turn begins again,
        # or its session goes on and has nothing more to do.
        run, arg = start(provider, "stays")
        all_four(arg, provider)
        h.crash()
        gone(arg, f"{provider} server killed")
        h.launch()
        until(lambda: sleepers(arg) == 4 or record(run)[4] == "complete", lambda: f"{provider} did not go on: {record(run)}")
        if record(run)[4] != "complete":
            api(f"runs/{run['id']}/cancel", {})
            ended(run, "cancelled")
        gone(arg, f"{provider} went on")
        assert record(run)[3] == "1", (provider, record(run))
        print(f"✓ {provider}: a turn that ended, was cancelled, whose harness died or whose server was killed left no process", flush=True)

    now = api("server/turns")["recent"]
    grown = {key: now[key] - before[key] for key in now}
    assert grown["turns"] == 18 and grown["died"] == 6, grown
    # A slow computer can make another turn quiet, never fewer.
    assert grown["stalled"] >= 6 and grown["went_on"] >= 3 and grown["cancelled"] >= 3, grown
    print("✓ Stalled turns are counted apart from long work, with what became of them, and so are turns that died", flush=True)
