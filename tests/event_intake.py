"""Private event imports with a disposable profile, local gh and fake models."""
from concurrent.futures import ThreadPoolExecutor, wait as wait_for_futures
from pathlib import Path
import base64
import hashlib
import hmac
import json
import secrets
import subprocess
import time
import uuid

import dependabot as bot
from waiting import until

REPO = "example/calculator"
REPO_ID = "12345"
INSTALLATION_ID = "67890"
IDENTITY = {"full_name": REPO, "id": int(REPO_ID), "url": f"https://api.github.com/repos/{REPO}"}
IMPORT = "maintenance/import"
HEADERS = {"x-sf-import": "1"}
LEAD = {"provider": "codex", "model": "maintenance", "effort": "high"}


def profile(h):
    path = Path(h.env["SF_GITHUB_EVENTS_CONFIG"])
    assert path == h.state.parent / "fixture-events.json" and not path.is_symlink()
    return path


def install(h):
    h.env["SF_GITHUB_EVENTS_CONFIG"] = str(h.state.parent / "fixture-events.json")
    path = profile(h)
    path.touch(mode=0o600, exist_ok=False)
    path.write_text(json.dumps({"secret": secrets.token_hex(24), "installation_id": int(INSTALLATION_ID)}))


def state(h, pid, snapshot=None):
    return next(p for p in (snapshot or h.request("maintenance"))["projects"] if p["id"] == pid)


def mode(h, pid, value):
    board = h.request("maintenance")
    p = state(h, pid, board)
    args = {k: p[k] for k in ("revision", "environment_revision", "github_revision")}
    h.request(f"projects/{pid}/maintenance", args | {
        "model_revision": board["revision"], "request_id": str(uuid.uuid4()), "operation": "set", "mode": value})


def setup(h, project):
    pid = project["id"]
    path = f"projects/{pid}/github"
    h.request(path, {"revision": h.request(path)["revision"], "repository": REPO, "ci": "off", "required": []})
    h.request("maintenance", {"revision": 0, "lead": LEAD})
    mode(h, pid, "prepare")
    bot.scenario(h, REPO, [], [], identity=IDENTITY)


def envelope(h, payload, event="dependabot_alert", delivery=None):
    body = json.dumps(payload, indent=1).encode() + b"\n"
    secret = json.loads(profile(h).read_text())["secret"].encode()
    return {"body_base64": base64.b64encode(body).decode(), "event": event,
            "delivery": delivery or str(uuid.uuid4()), "signature": "sha256="+hmac.new(secret, body, hashlib.sha256).hexdigest()}


def stamp(offset=0):
    return time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(time.time()+offset))


def fresh_time():
    # The signed timestamp must be strictly newer than the activation instant.
    time.sleep(1.02 - time.time() % 1)
    return stamp()


def alert(h, number, *, when=None, **kw):
    row = bot.alert(REPO, number, package=f"dep-{number}", **kw) | {"updated_at": when or stamp()}
    payload = {"action": "created", "installation": {"id": int(INSTALLATION_ID)},
               "repository": IDENTITY, "alert": row, "sender": {"login": "PRIVATE_SENDER"}}
    return row, envelope(h, payload)


def send(h, n=1):
    row, packet = alert(h, n, when=fresh_time())
    bot.scenario(h, REPO, [row], [], identity=IDENTITY)
    return h.request(IMPORT, packet, headers=HEADERS)


def exercise(h, project, fresh):
    pid = project["id"]
    ask = h.request
    path = f"projects/{pid}/maintenance/events"
    root = h.state.parent
    log = root / "dependabot.log"

    def policy():
        return state(h, pid)["events"]

    def form(action="prepare", **kw):
        args = {"action": action, "revision": policy()["revision"]}
        if action != "off":
            args.update(repository_id=REPO_ID, installation_id=INSTALLATION_ID)
        return args | kw

    def change(action, status=200, **kw):
        return ask(path, form(action, **kw), status=status)

    def post(packet, expected="held", status=200):
        result = ask(IMPORT, packet, headers=HEADERS, status=status)
        assert not any(key in json.dumps(result) for key in ("PRIVATE", packet["signature"], packet["delivery"]))
        if status == 200:
            assert result["status"] == expected, result
        return result

    def cli(packet, expected, raw=False):
        args = ["scripts/subfloor", "cli", "maintenance", "import"]
        data = json.dumps(packet).encode()
        if raw:
            args.append("--raw")
            fields = packet.copy()
            body = base64.b64decode(fields.pop("body_base64"))
            data = json.dumps(fields).encode()+b"\n"+body
        result = subprocess.run(args, env=h.env, input=data, capture_output=True, timeout=8)
        assert result.returncode == 0 and not result.stderr and json.loads(result.stdout) == {"status": expected}

    def count():
        return int(h.sql("SELECT count(*) FROM maintenance_attempts"))

    def wait(n, expected="verified"):
        row = next(i for i in state(h, pid)["items"] if i["number"] == n and i["source"] == "alert")
        return h.wait_for({"id": row["run_id"], "conversation_id": row["conversation_id"]}, expected, pid)

    def scenario(rows, pulls=None, identity=IDENTITY):
        bot.scenario(h, REPO, rows, [] if pulls is None else pulls, identity=identity)

    empty = policy()
    assert empty["action"] == "off" and empty["last"] is None and empty["today"] == 0
    assert empty["availability"] == "ready" and empty["installation_id"] == INSTALLATION_ID, empty
    setup(h, project)
    assert policy()["action"] == state(h, fresh["id"])["events"]["action"] == "off"
    row, packet = alert(h, 1)
    post(packet, status=403)
    for remote in (h.USER, h.OWNER):
        ask(IMPORT, packet, status=403, remote=remote, headers=HEADERS)
    ask(path, form(), status=403, remote=h.USER)
    for headers in ({}, HEADERS | {"Origin": f"http://127.0.0.1:{h.port}"}, HEADERS | {"sec-fetch-site": "same-origin"},
                    HEADERS | {"x-forwarded-for": "localhost"}, HEADERS | {"x-real-ip": "127.0.0.1"}):
        ask(IMPORT, packet, headers=headers, status=403)
    ask(IMPORT+"?event=dependabot_alert", packet, headers=HEADERS, status=403)
    ask(path+"?action=sync", form(), status=403)
    for fields in ({"signature": "sha256="+"0"*64}, {"body_base64": packet["body_base64"][:-3]+"==="},
                   {"event": "pull_request"}, {"delivery": "PRIVATE_bad"}, {"secret": "PRIVATE"},
                   {"body_base64": "a"*351000}):
        ask(IMPORT, packet | fields, headers=HEADERS, status=400)
    assert h.sql("SELECT count(*) FROM maintenance_event_keys") == "0" and not log.exists()
    change("prepare", 400, installation_id="1")
    change("prepare", 400, secret="PRIVATE")
    change("prepare", 409, repository_id="1")
    old = form()
    mode(h, pid, "track")
    ask(path, old, status=409)
    change("prepare", 400)
    preview = ask("maintenance")
    roster = ask("maintenance/defaults")
    assert preview["roster_revision"] == roster["revision"]
    change("sync")
    assert policy()["repository_id"] == REPO_ID
    # The last lead wins, also from a dialog opened before events were on.
    # Another lead always needs a new consent for events.
    edit = {"revision": preview["revision"], "roster_revision": roster["revision"], "lead": LEAD | {"effort": "medium"}}
    assert ask("maintenance", edit)["lead"]["effort"] == "medium" and policy()["action"] == "off"
    assert ask("maintenance", {"lead": LEAD})["lead"] == LEAD
    change("sync")
    change("prepare", 409)
    before = log.read_text()
    post(packet)
    assert log.read_text() == before and not count()
    row, packet = alert(h, 2, when=fresh_time())
    scenario([row])
    cli(packet, "synced", raw=True)
    assert policy()["last"]["status"] == "synced"
    assert (policy()["last"]["package"], policy()["last"]["ecosystem"]) == ("dep-2", "npm")
    before = log.read_text()
    cli(packet, "duplicate")
    post(packet | {"delivery": str(uuid.uuid4())}, "duplicate")
    second = alert(h, 3)[1] | {"delivery": packet["delivery"]}
    post(second, "duplicate")
    post(second | {"delivery": str(uuid.uuid4())}, "duplicate")
    assert log.read_text() == before and not count()
    print("✓ Private owner admission, pinned activation, time fence, CLI intake and independent replay guards", flush=True)

    # The same immutable repository cannot point at a second project.
    other = fresh["id"]
    binding = f"projects/{other}/github"
    ask(binding, {"revision": ask(binding)["revision"], "repository": REPO, "ci": "off", "required": []})
    mode(h, other, "track")
    ask(f"projects/{other}/maintenance/events",
        form("sync", revision=state(h, other)["events"]["revision"]), status=409)
    assert state(h, other)["events"]["action"] == "off"

    mode(h, pid, "prepare")
    assert policy()["action"] == "off"
    change("prepare")
    fresh_time()
    before = log.read_text()
    row, packet = alert(h, 4)
    payload = json.loads(base64.b64decode(packet["body_base64"]))
    for fields, code in (({"installation": {"id": 11}}, 400), ({"repository": IDENTITY | {"id": 11}}, 403),
                         ({"action": "fixed"}, 400), ({"alert": row | {"number": 11}}, 400)):
        post(envelope(h, payload | fields), status=code)
    different = "example/replaced"
    post(envelope(h, payload | {"repository": IDENTITY | {"full_name": different},
                                "alert": row | {"url": row["url"].replace(REPO, different)}}), status=403)
    post(alert(h, 5, when=stamp(-601))[1])
    post(alert(h, 6, when=stamp(120))[1])
    assert log.read_text() == before and not count()

    pr = bot.pull(REPO) | {"id": 555, "updated_at": stamp()}
    for key in ("base", "head"):
        pr[key]["repo"]["id"] = int(REPO_ID)
    pr_payload = {"action": "opened", "number": pr["number"], "pull_request": pr, "repository": IDENTITY,
                  "installation": {"id": int(INSTALLATION_ID)}}
    scenario([row], [pr])
    post(envelope(h, pr_payload, "pull_request"), "synced")
    assert policy()["last"]["source"] == "pr" and policy()["last"]["number"] == pr["number"]
    assert policy()["last"]["package"] is None and policy()["last"]["work_ref"] is None
    post(envelope(h, pr_payload | {"pull_request": pr | {"user": {"id": 123}}}, "pull_request"), status=400)
    assert "may already update this package" in post(packet)["reason"]
    for n, changed in enumerate(({"id": 123}, {"head": pr["head"] | {"sha": "c"*40}},
                                 {"user": bot.pull(REPO, bot=False)["user"]}), 45):
        pull = pr | {"number": n, "url": pr["url"].replace("/42", f"/{n}")}
        scenario([], [pull | changed])
        post(envelope(h, pr_payload | {"number": n, "pull_request": pull}, "pull_request"))
    for n, identity in enumerate(("unavailable", IDENTITY | {"id": 111}, IDENTITY | {"full_name": different}), 7):
        row, packet = alert(h, n)
        scenario([row], identity=identity)
        post(packet)
        scenario([row])
        post(packet | {"delivery": str(uuid.uuid4())}, "duplicate")
    for n, kind in enumerate(("missing", "stale", "partial", "unavailable", "unpatched", "invalid"), 10):
        row, packet = alert(h, n, version=None if kind == "unpatched" else "1.2.8")
        rows = [row] if kind != "missing" else []
        if kind == "stale":
            row["updated_at"] = stamp(-1)
        if kind == "invalid":
            row["url"] = "https://private.invalid/OTHER"
        scenario(rows, kind if kind in ("partial", "unavailable") else [])
        post(packet)
        if kind != "unpatched":
            assert policy()["last"]["package"] is None, kind
    assert not count() and h.sql("SELECT count(*) FROM model_usage") == "0"
    print("✓ Only the confirmed alert or same-bot PR can match, with fail-closed read coverage and no PR spending", flush=True)

    # Event settings wait for a read slot without locking the project.
    example_repo = "example/other"
    ask(binding, {"revision": ask(binding)["revision"], "repository": example_repo, "ci": "off", "required": []})
    mode(h, other, "track")
    bot.scenario(h, example_repo, [], [], identity={
        "id": 12346, "full_name": example_repo, "url": f"https://api.github.com/repos/{example_repo}"})
    other_path = f"projects/{other}/maintenance/events"
    enable = form("sync", revision=state(h, other)["events"]["revision"], repository_id="12346")
    row, packet = alert(h, 16)
    scenario([row], "sleep")
    pulls = f"/repos/{REPO}/pulls?state=open&per_page=100"
    previous_reads = log.read_text().splitlines().count(pulls)
    with ThreadPoolExecutor(3) as pool:
        result = pool.submit(post, packet, status=403)
        second = pool.submit(post, alert(h, 160)[1], status=403)
        try:
            until(lambda: log.read_text().splitlines().count(pulls) >= previous_reads + 2, timeout=5)
            saving = pool.submit(ask, other_path, enable)
            if wait_for_futures([saving], timeout=0.25).done:
                saving.result()
                raise AssertionError("event settings saved before a read slot opened")
            assert h.sql(f"SELECT id FROM projects WHERE id='{other}' FOR UPDATE NOWAIT") == other
            change("off")
        finally:
            (root/"release").touch()
        result.result()
        second.result()
        saving.result()
    assert state(h, other)["events"]["action"] == "sync"
    ask(other_path, form("off", revision=state(h, other)["events"]["revision"]))
    (root/"waiting").unlink()
    (root/"release").unlink()
    change("prepare")
    post(packet, "duplicate")
    assert not count()

    row, packet = alert(h, 17, severity="low", when=fresh_time())
    more_urgent = alert(h, 18, severity="critical")[0]
    scenario([more_urgent, row])
    with ThreadPoolExecutor(2) as pool:
        def race(_):
            return ask(IMPORT, packet, headers=HEADERS)["status"]
        assert sorted(pool.map(race, range(2))) == ["duplicate", "queued"]
    run = wait(17)
    assert policy()["last"]["run_id"] == run["id"] and policy()["today"] == 1
    assert policy()["last"]["work_ref"] == run["work_ref"]
    assert (policy()["last"]["package"], policy()["last"]["ecosystem"]) == ("dep-17", "npm")
    assert "dep-17" in run["prompt"] and "dep-18" not in run["prompt"] and "PRIVATE" not in run["prompt"]
    assert run["model"] == LEAD["model"] and run["delivery"]["repairs"] == 1
    assert run["delivery"]["rounds"][0]["verdict"] == "approved"
    assert count() == 1
    h.stop()
    h.launch()
    post(packet, "duplicate")
    change("off")
    change("prepare")
    assert count() == 1 and policy()["today"] == 1
    # A second alert on the same day is prepared as well.
    row, packet = alert(h, 19, when=fresh_time())
    scenario([row])
    post(packet, "queued")
    wait(19)
    assert count() == 2 and policy()["today"] == 2
    print("✓ Mid-read opt-out, double delivery, exact reviewed assignments, two on one day", flush=True)

    # Advance only the disposable UTC accounting rows. The event identity
    # and signed timestamps remain unchanged and continue to guard replay.
    def next_day():
        h.sql(f"UPDATE maintenance_events SET started_on=started_on-1 WHERE project_id='{pid}' AND started_on IS NOT NULL")
        assert policy()["today"] == 0

    def queue(n):
        block = ask(f"projects/{pid}/runs", {"kind": "ask", "prompt": "Long running maintenance blocker"})
        h.await_input(block)
        row, packet = alert(h, n, when=fresh_time())
        scenario([row])
        post(packet, "queued")
        last = policy()["last"]
        assert last["number"] == n and last["status"] == "queued"
        return block, row, last["run_id"]

    def unblock(block, run_id):
        ask(f"runs/{block['id']}/cancel", {})
        cid = h.sql(f"SELECT conversation_id FROM runs WHERE id='{run_id}'")
        result = h.wait_for({"id": run_id, "conversation_id": cid}, "blocked", pid)
        assert not result["delivery"]["rounds"]
        assert h.sql(f"SELECT count(*) FROM model_usage WHERE run_id='{run_id}'") == "0"

    next_day()
    block, row, run_id = queue(20)
    next_day()
    other_row, other_packet = alert(h, 21)
    scenario([row, other_row])
    assert "active" in post(other_packet)["reason"]
    assert policy()["today"] == 0 and count() == 3
    # The alert still has exactly the same package and patch, only the
    # authoritative update time changed while queued.
    scenario([row | {"updated_at": stamp(-1)}])
    unblock(block, run_id)
    assert "attempted" in send(h, 20)["reason"] and count() == 3
    block, row, run_id = queue(22)
    change("off")
    change("prepare")
    before = log.read_text()
    unblock(block, run_id)
    assert before == log.read_text()
    next_day()
    block, row, run_id = queue(23)
    profile(h).write_bytes(profile(h).read_bytes())
    assert policy()["availability"] == "changed"
    unblock(block, run_id)
    change("off")
    old = form()
    profile(h).chmod(0o644)
    assert policy()["availability"] == "invalid"
    change("sync", 400)
    profile(h).chmod(0o600)
    ask(path, old, status=409)
    change("prepare")
    next_day()
    block, row, run_id = queue(24)
    scenario([row], identity=IDENTITY | {"id": 789})
    unblock(block, run_id)
    next_day()
    block, row, run_id = queue(25)
    snapshot = ask("maintenance")
    ask("maintenance", {"revision": snapshot["revision"], "roster_revision": snapshot["roster_revision"],
                        "lead": LEAD | {"effort": "medium"}})
    assert policy()["action"] == "off"
    unblock(block, run_id)
    print("✓ One assignment at a time per project and dispatch checks for timestamp, revoked consent, profile, repository and lead", flush=True)

    def enable_then(edit):
        snapshot = form()
        ask(path, snapshot)
        edit()
        assert policy()["action"] == "off" and policy()["last"] is None
        ask(path, snapshot, status=409)

    enable_then(lambda: ask(f"projects/{pid}/presets", {"role": "REV", "workload": "medium",
                                                         "provider": "codex", "model": "another", "effort": "low"}))
    enable_then(lambda: h.sql(f"UPDATE projects SET environment_revision=environment_revision+1 WHERE id='{pid}'"))
    enable_then(lambda: h.sql(f"UPDATE github_projects SET revision=revision+1 WHERE project_id='{pid}'"))
    change("prepare")
    h.sql(f"UPDATE members SET role='user' WHERE project_id='{pid}' AND login='local'")
    assert all(p["id"] != pid for p in ask("maintenance")["projects"])
    post(packet, status=403)
    h.sql(f"UPDATE members SET role='admin' WHERE project_id='{pid}' AND login='local'")
    assert policy()["action"] == "off"
    mode(h, pid, "prepare")
    change("prepare")
    h.stop()
    h.env.pop("SF_TAILNET_HOST")
    h.launch()
    assert policy()["action"] == "off"
    for enabled in (False, True):
        snapshot = form()
        if enabled:
            ask(path, snapshot)
        ask("connections/serve", {"enable": True, "host": h.HOST, "login": h.OWNER})
        ask("connections/serve", {"enable": False, "host": h.HOST})
        assert policy()["action"] == "off"
        ask(path, snapshot, status=409)
    private = json.loads(profile(h).read_text())["secret"]
    output = json.dumps(ask("maintenance")) + h.sql("SELECT * FROM maintenance_events") + h.sql("SELECT * FROM maintenance_items")
    forbidden = ("PRIVATE", "sha256=", packet["delivery"], private, str(profile(h)), "signature", "event_pin")
    assert not any(key in output for key in forbidden)
    assert not any(key in log.read_text() for key in forbidden)
    print("✓ Revocation on reviewer, dev, repository, membership or pairing edits and private typed receipts", flush=True)
