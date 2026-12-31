"""The PR watcher, run via integration.py --pr-watch.

The server opens a real draft PR through the file:// stand-in for GitHub
(git_push.py), then the gh fixture answers its reads from a script per PR
(github_pr.py, watch.json). SF_PR_WATCH_SCALE turns the watcher's minutes
into fractions of a second; GitHub's own rate-limit resets stay real."""
import base64
import fcntl
import hashlib
import hmac
import json
import secrets
import subprocess
import time
import uuid
from pathlib import Path

import git_push

REPO = git_push.REPO
SCALE = 0.005
REPO_ID = 12345
INSTALLATION_ID = 67890
TESTS = {"name": "Tests", "source": "check", "issuer": 15368}
# Every gh call the server may make here; nothing else, and never a list.
ALLOWED = git_push.ALLOWED


def install(h):
    h.env["SF_PR_WATCH_SCALE"] = str(SCALE)
    # A signed-delivery profile, as event_intake.py makes one.
    path = h.state.parent / "fixture-events.json"
    h.env["SF_GITHUB_EVENTS_CONFIG"] = str(path)
    path.touch(mode=0o600, exist_ok=False)
    path.write_text(json.dumps({"secret": secrets.token_hex(24), "installation_id": INSTALLATION_ID}))


def until(check, timeout=20, step=0.03, what="condition"):
    end = time.monotonic() + timeout
    while time.monotonic() < end:
        value = check()
        if value:
            return value
        time.sleep(step)
    raise AssertionError("timed out waiting for " + what)


def read_later(h, pr):
    """Put the next scheduled read seven seconds away and say when it is."""
    for _ in range(5):
        # A read in flight may set its own next time; set ours after it.
        h.sql(f"UPDATE pull_requests SET next_poll_at=now()+interval '7 seconds' WHERE id='{pr}'")
        time.sleep(0.5)
        stored = float(h.sql(f"SELECT extract(epoch FROM next_poll_at) FROM pull_requests WHERE id='{pr}'"))
        if stored > time.time() + 5:
            return stored
    raise AssertionError("the next read would not stay put")


def run_check(name, status="completed", conclusion="success", **extra):
    return {"name": name, "status": status, "conclusion": None if status != "completed" else conclusion, **extra}


def exercise(h, project, fresh):
    request, root = h.request, h.state.parent
    remote = git_push.remote_root(h) / f"{REPO}.git"
    plan_file, calls_file, log = root / "watch.json", root / "watch-calls.log", root / "daemon.log"
    path = "projects/" + project["id"]
    settings = path + "/github"

    def script(number, steps):
        with (root / "watch.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            plan = json.loads(plan_file.read_text()) if plan_file.exists() else {}
            # A read between its PR and its checks still answers its own step.
            old = {k: v for k, v in plan.get(str(number), {}).items() if k in ("current", "head")}
            plan[str(number)] = {"steps": steps, "at": 0, **old}
            plan_file.write_text(json.dumps(plan))

    def reads(pattern=""):
        lines = calls_file.read_text().splitlines() if calls_file.exists() else []
        return [(float(t), r) for t, _, r in (line.split(" ", 2) for line in lines) if pattern in r]

    def pull_reads(number, status=None):
        lines = calls_file.read_text().splitlines() if calls_file.exists() else []
        return [float(t) for t, code, r in (line.split(" ", 2) for line in lines)
                if r.endswith(f"/pulls/{number}") and (status is None or int(code) == status)]

    def ask(run, condition, what):
        """Check now, then the view once it holds: a read already in flight
        may answer the request with the previous script."""
        time.sleep(10 * SCALE + 0.05)
        check_now(run)
        return until(lambda: (v := view(run)) and condition(v) and v, what=what)

    def view(run):
        return request("runs/" + run["id"] + "/github/watch")

    def icon(run, *keys):
        """The same facts in the chat list, for the icon of the run's chat."""
        listed = request("state?project=" + project["id"])["conversations"]
        pull, = next(c for c in listed if c["id"] == run["conversation_id"])["git"]["pulls"]
        assert pull["number"] == number and pull["run"] == run["id"] and pull["title"], pull
        assert pull["url"] == f"https://github.com/{REPO}/pull/{number}", pull
        return [pull[key] for key in keys]

    def check_now(run):
        return request("runs/" + run["id"] + "/github/watch", {})

    def transitions(pr):
        return json.loads(h.sql(
            "SELECT coalesce(json_agg(json_build_object('kind',kind,'value',value,'head',head_sha,"
            f"'failing',failing) ORDER BY id),'[]') FROM pr_transitions WHERE pull_request='{pr}'"))

    def lines(number, words):
        tag = f"GitHub watch: {REPO}#{number} {words}"
        return [line for line in log.read_text(errors="replace").splitlines() if line.startswith(tag)]

    def attention():
        return [i for i in request("attention")["items"] if i["area"] == "github"]

    def policy(ci, required=None):
        current = request(settings)
        return request(settings, {"revision": current["revision"], "repository": REPO, "ci": ci,
                                  "required": required or []})

    def owning(run):
        return h.sql(f"SELECT status,progress,delivery::text,answer,finished_at FROM runs WHERE id='{run['id']}'")

    # A connected project on GitHub with an approved run, as git_push.py does.
    editor = {"provider": "codex", "workload": "medium"}
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}
    turn = {"prompt": "Correct addition", "kind": "build", "selection": editor, "reviewer": reviewer}
    run = h.wait_for(request(path + "/runs", turn), "verified")
    base = run["delivery"]["rounds"][-1]["base"]
    git_push.git("--git-dir", str(remote), "fetch", "-q", str(h.repo), base + ":refs/heads/main")
    git_push.git("-C", str(h.repo), "remote", "add", "origin", "https://github.com/example/calculator.git")
    git_push.expect(h, (root / "gh-login-token").read_text())
    policy("off")
    # This suite opens its PRs by hand and scripts what CI says; draft_pr.py has the rest.
    request(path + "/merge-settings", {"draft_prs": False})
    counter = root / "pull-counter"
    number = int(counter.read_text()) + 1 if counter.exists() else 7

    # Pending, red, the same red again, then green: three transitions.
    script(number, [
        {"checks": [run_check("Tests", "in_progress")]},
        {"checks": [run_check("Tests", conclusion="failure")]},
        {"checks": [run_check("Tests", conclusion="failure")]},
        {"checks": [run_check("Tests")]},
    ])
    opened = request("runs/" + run["id"] + "/github/open", {})
    opened_at = time.time()
    pull = opened["pull_request"]
    assert pull["number"] == number and opened["watch"]["state"] == "open", opened
    assert opened["watch"]["checked_at"] is None and opened["watch"]["problem"] is None
    pr = h.sql(f"SELECT id FROM pull_requests WHERE run_id='{run['id']}'")
    head = pull["head"]
    before = owning(run)
    first = until(lambda: pull_reads(number), what="first read")[0]
    assert first >= opened_at + 0.3, (first - opened_at)
    until(lambda: view(run)["checks"]["state"] == "green", what="green")
    found = [t for t in transitions(pr) if t["kind"] == "checks"]
    assert found == [{"kind": "checks", "value": "pending", "head": head, "failing": []},
                     {"kind": "checks", "value": "red", "head": head, "failing": ["Tests"]},
                     {"kind": "checks", "value": "green", "head": head, "failing": []}], found
    assert len(pull_reads(number)) == 4
    every = transitions(pr)
    count = len(pull_reads(number))
    until(lambda: len(pull_reads(number)) > count + 1, what="two more reads")
    assert transitions(pr) == every
    current = view(run)
    assert current["checks"] == {"state": "green", "total": 1, "done": 1, "failing": []}, current
    assert icon(run, "state", "draft", "reviewed", "head_moved", "problem") == ["open", True, True, False, None]
    assert icon(run, "checks")[0]["state"] == "green"
    assert current["checked_at"] and current["draft"] and not current["head_moved"]
    print("✓ Pending, red and green are recorded once each with the head and failing names; repeats write nothing.",
          flush=True)

    # Server errors back off per PR, log one line, raise attention after the
    # (scaled) half hour and clear when reads succeed again.
    script(number, [{"status": 504}])
    count = len(pull_reads(number))
    check_now(run)
    until(lambda: (view(run)["problem"] or {}).get("kind") == "unreachable", what="unreachable")
    times = until(lambda: (t := pull_reads(number, 504)) and len(t) >= 3 and t, what="three failed reads")
    gap1, gap2 = times[1] - times[0], times[2] - times[1]
    assert 300 * SCALE * 0.8 <= gap1 <= 300 * SCALE + 1.0, gap1
    assert 600 * SCALE * 0.8 <= gap2 <= 600 * SCALE + 1.0 and gap2 > gap1 * 1.5, (gap1, gap2)
    assert not attention()
    item = until(attention, timeout=1800 * SCALE + 6, what="unreachable attention")
    assert [(i["source"], i["level"], i["project"]) for i in item] == [
        ("github-unreachable", "amber", project["id"])], item
    since = item[0]["since"]
    assert abs(since * 1000 - view(run)["problem"]["since"]) < 1000
    assert len(lines(number, "unreachable")) == 1
    assert icon(run, "problem")[0]["kind"] == "unreachable"
    script(number, [{"checks": [run_check("Tests")]}])
    time.sleep(10 * SCALE + 0.05)
    recovered = check_now(run)
    assert recovered["problem"] is None and recovered["checks"]["state"] == "green", recovered
    assert not attention()
    assert len(lines(number, "unreachable")) == 1 and len(lines(number, "reads again")) == 1
    print("✓ A 504 backs off 5, then 10 (scaled) minutes, logs once, shows attention after 30 and clears on recovery.",
          flush=True)

    # A rate limit waits for GitHub's stated reset, even when asked to check now.
    for headers in ({"Retry-After": "2"},
                    {"X-RateLimit-Remaining": "0", "X-RateLimit-Reset": str(int(time.time()) + 3)}):
        script(number, [{"status": 429 if "Retry-After" in headers else 403, "headers": headers},
                        {"checks": [run_check("Tests")]}])
        code = 429 if "Retry-After" in headers else 403
        count = len(pull_reads(number))
        ask(run, lambda v: (v["problem"] or {}).get("kind") == "rate_limited", "rate limit")
        asked = pull_reads(number, code)[-1]
        reset = asked + 2 if code == 429 else int(headers["X-RateLimit-Reset"])
        time.sleep(0.3)
        check_now(run)
        after = until(lambda: [t for t in pull_reads(number, 200) if t > asked], timeout=8, what="read after reset")[0]
        # Nothing read in between, Check now included.
        assert [t for t in pull_reads(number) if t > asked][0] == after
        assert after >= min(reset, asked + 2) - 1.05 and after >= asked + 1.0, (asked, after, reset)
        until(lambda: view(run)["problem"] is None, what="recovery after rate limit")
        assert len(pull_reads(number)) > count
    assert len(lines(number, "rate limited")) == 2
    print("✓ A rate limit (Retry-After or reset time) waits for GitHub's reset; Check now does not jump it.", flush=True)

    # Access lost parks the PR: no reads, not even for a signed hint, until
    # Check now or a changed connection.
    def hint(event="check_run", sha=None, number_=None, delivery=None, status=200):
        payload = {"action": "completed", "repository": {"id": REPO_ID, "full_name": REPO},
                   "installation": {"id": INSTALLATION_ID},
                   "check_run": {"head_sha": sha or head, "name": "PRIVATE", "pull_requests": [
                       {"number": number_ or number}]}}
        body = json.dumps(payload).encode()
        secret = json.loads(Path(h.env["SF_GITHUB_EVENTS_CONFIG"]).read_text())["secret"].encode()
        packet = {"body_base64": base64.b64encode(body).decode(), "event": event,
                  "delivery": delivery or str(uuid.uuid4()),
                  "signature": "sha256=" + hmac.new(secret, body, hashlib.sha256).hexdigest()}
        return packet, request("maintenance/import", packet, headers={"x-sf-import": "1"}, status=status)

    for status in (404, 401, 403):
        script(number, [{"status": status}, {"checks": [run_check("Tests")]}])
        parked = ask(run, lambda v: (v["problem"] or {}).get("kind") == "access_lost", "parked")
        assert parked["next_check_at"] is None, parked
        assert [(i["source"], i["level"]) for i in attention()] == [("github-access-lost", "red")]
        count = len(pull_reads(number))
        hint(status=400)
        time.sleep(1800 * SCALE * 0.2)
        assert len(pull_reads(number)) == count, "read while parked"
        if status == 403:
            # A changed GitHub connection lets the watcher try again by itself.
            policy("advisory")
            until(lambda: view(run)["problem"] is None, what="resume after the connection changed")
            policy("off")
        else:
            assert check_now(run)["problem"] is None
        assert not attention()
    assert len(lines(number, "access lost")) == 3
    print("✓ 401, 403 and 404 park the PR: no reads while parked; Check now or a changed connection resumes it.",
          flush=True)

    # A signed delivery is a hint: the next read happens at once.
    script(number, [{"checks": [run_check("Tests")]}])
    count = len(pull_reads(number))
    until(lambda: len(pull_reads(number)) > count, what="a scheduled read")
    scheduled = read_later(h, pr)
    count = len(pull_reads(number))
    packet, result = hint()
    assert result == {"status": "checking", "reason": "Checking the pull request now."}, result
    hinted = until(lambda: pull_reads(number)[count:], timeout=10, what="hinted read")[0]
    assert hinted < scheduled - 1, scheduled - hinted
    assert hint(delivery=packet["delivery"])[1]["status"] == "duplicate"
    assert transitions(pr) == every, ("a hint sets no state", transitions(pr)[len(every) - 1:])
    hint(number_=999, sha="e" * 40, status=400)
    print("✓ An imported signed check delivery reads the PR at once and sets nothing itself.", flush=True)

    # Restart: the next read happens at the time stored on the row.
    stored = read_later(h, pr)
    h.stop()
    count = len(pull_reads(number))
    h.launch()
    resumed = until(lambda: pull_reads(number)[count:], timeout=15, what="read after restart")[0]
    assert stored - 0.1 <= resumed <= stored + 2, (resumed - stored)
    print("✓ Watching resumes after a restart at the time stored on the row.", flush=True)

    # Someone pushes to the branch: the head moves, and with CI Off and no
    # checks at all it settles as "none", not pending forever.
    moved = "d" * 40
    script(number, [{"head": moved}])
    first = ask(run, lambda v: v["head"] == moved, "moved head")
    assert first["head_moved"] and first["checks"]["state"] == "pending", first
    until(lambda: view(run)["checks"]["state"] == "none", timeout=180 * SCALE + 5, what="no CI")
    tail = transitions(pr)[-3:]
    assert tail == [{"kind": "head", "value": moved, "head": moved, "failing": []},
                    {"kind": "checks", "value": "pending", "head": moved, "failing": []},
                    {"kind": "checks", "value": "none", "head": moved, "failing": []}], tail
    print("✓ A moved head is noticed; no checks after the (scaled) 3 minutes under CI Off settles as none.", flush=True)

    # CI Required: only the selected checks decide; statuses aren't read.
    policy("required", [TESTS])
    script(number, [{"head": moved, "checks": [run_check("Tests"), run_check("Lint", conclusion="failure")],
                     "statuses": [{"context": "Lint", "state": "failure"}]}])
    time.sleep(0.5)
    count = len(reads())
    ask(run, lambda v: v["checks"] == {"state": "green", "total": 1, "done": 1, "failing": []}, "required green")
    script(number, [{"head": moved, "checks": [run_check("Tests", conclusion="timed_out"), run_check("Lint")]}])
    ask(run, lambda v: v["checks"] == {"state": "red", "total": 1, "done": 1, "failing": ["Tests"]}, "required red")
    assert not [r for _, r in reads()[count:] if "/statuses" in r]
    assert icon(run, "checks", "head_moved") == [{"state": "red", "total": 1, "done": 1, "failing": ["Tests"]}, True]
    # What was seen is what an admin chooses from; a source not read keeps what it had.
    offered = lambda **kw: h.request(f"projects/{project['id']}/github/checks", **kw)
    listed = offered()["checks"]
    assert all({"issuer": 15368, "name": n, "source": "check"} in listed for n in ("Lint", "Tests")), listed
    offered(remote=h.USER, status=403)
    policy("advisory")
    script(number, [{"head": moved, "checks": [run_check("Tests", conclusion="cancelled", id=5), run_check("Tests", id=9)],
                     "statuses": [{"context": "Lint", "state": "error"}]}])
    ask(run, lambda v: v["checks"] == {"state": "red", "total": 2, "done": 2, "failing": ["Lint"]}, "advisory red")
    policy("off")
    print("✓ Under CI Required only the selected checks decide; a replaced cancelled run is ignored.", flush=True)

    # Closed by hand, reopened, then merged by hand: recorded, and no longer read.
    script(number, [{"head": moved, "state": "closed"}])
    closed = ask(run, lambda v: v["state"] == "closed", "closed")
    assert closed["next_check_at"] is None and icon(run, "state") == ["closed"], closed
    count = len(pull_reads(number))
    time.sleep(2)
    assert len(pull_reads(number)) == count
    script(number, [{"head": moved, "draft": False, "mergeable": "clean", "checks": [run_check("Tests")]},
                    {"head": moved, "state": "merged", "draft": False}])
    reopened = check_now(run)
    assert reopened["state"] == "open" and not reopened["draft"] and reopened["mergeable"] == "clean", reopened
    until(lambda: view(run)["state"] == "merged", what="merged")
    assert icon(run, "state") == ["merged"]
    count = len(pull_reads(number))
    time.sleep(2)
    assert len(pull_reads(number)) == count and view(run)["next_check_at"] is None
    states = [(t["kind"], t["value"]) for t in transitions(pr) if t["kind"] in ("state", "draft", "mergeable")]
    assert states == [("state", "closed"), ("state", "open"), ("draft", "ready"), ("mergeable", "clean"),
                      ("state", "merged")], states
    shown = request("runs/" + run["id"] + "/github/open")["watch"]
    assert shown["state"] == "merged" and h.cli("pr", run["id"], "--watch")["state"] == "merged"
    print("✓ Closed, reopened and merged by hand are recorded; a merged or closed PR is no longer read.", flush=True)

    # CLI parity: --watch shows the state with recent changes; --check-now reads.
    cli = h.cli("pr", run["id"], "--watch")
    assert cli["transitions"][-1]["kind"] == "state" and cli["transitions"][-1]["value"] == "merged"
    script(number, [{"head": moved, "state": "merged", "draft": False}])
    time.sleep(10 * SCALE + 0.05)
    count = len(pull_reads(number))
    assert h.cli("pr", run["id"], "--check-now")["state"] == "merged"
    assert len(pull_reads(number)) == count + 1
    request("runs/" + run["id"] + "/github/watch", remote=h.USER, status=404)
    request("runs/" + run["id"] + "/github/watch", {}, remote=h.USER, status=404)
    print("✓ CLI and API show the same state; Check now is the run owner's alone.", flush=True)

    # One log line per change of failure class; the owning run never moved;
    # every gh call on the closed list and never a list of pull requests.
    assert len(lines(number, "reads again")) == 1 + 2 + 3
    assert owning(run) == before
    calls = (root / "github-calls.log").read_text().splitlines()
    assert not [c for c in calls if "pulls?state=" in c]
    for line in calls:
        assert any(rule.fullmatch(line) for rule in ALLOWED), line
    assert "PRIVATE_" not in h.sql("SELECT json_agg(t)::text FROM pr_transitions t")
    assert not [line for line in log.read_text(errors="replace").splitlines()
                if "GitHub watch" in line and ("PRIVATE" in line or "could not record" in line)]
    print("✓ One log line per failure class; the owning run is unchanged; only closed-list reads, never a list call.",
          flush=True)

    screenshots(h, project, run, pr, head)


def screenshots(h, project, run, pr, head):
    """The Git handoff panel in each state, in light and dark."""
    def checks(state, total, done, failing=()):
        return {"ci_state": f"'{state}'",
                "ci_checks": "'" + json.dumps({"total": total, "done": done, "failing": list(failing)}) + "'"}
    states = {
        "pending": checks("pending", 12, 9),
        "red": checks("red", 3, 3, ["Lint", "Tests"]),
        "green": checks("green", 3, 3),
        "none": checks("none", 0, 0),
        "unreachable": {**checks("pending", 3, 1), "failure_class": "'unreachable'",
                        "failure_since": "now()-interval '47 minutes'"},
        "access-lost": {**checks("pending", 3, 1), "failure_class": "'access_lost'",
                        "failure_since": "now()-interval '5 minutes'"},
        "merged": {**checks("green", 3, 3), "state": "'merged'", "draft": "false"},
    }
    for name, values in states.items():
        columns = {"state": "'open'", "draft": "true", "observed_head": "head_sha", "ci_head": "head_sha",
                   "mergeable_state": "NULL", "failure_class": "NULL", "failure_since": "NULL",
                   "parked_revision": "NULL", "last_ok_at": "now()-interval '2 minutes'", "next_poll_at": "NULL",
                   **values}
        h.sql("UPDATE pull_requests SET " + ",".join(f"{k}={v}" for k, v in columns.items()) + f" WHERE id='{pr}'")
        for theme in ("Light", "Dark"):
            fixture = {"project": project["id"], "run": run["id"], "name": name, "theme": theme}
            subprocess.run(["node", "tests/pr_watch.mjs", str(h.port), json.dumps(fixture)], check=True)
    print("✓ The panel shows pending n of m, red with names, green, none, unreachable, access lost and merged, "
          "in light and dark.", flush=True)
