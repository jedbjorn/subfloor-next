"""Private maintenance, with a disposable CLI, account, dev runner and reviews."""
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
import json
import uuid

import dependabot as bot
from waiting import until


def exercise(h, project, fresh):
    pid, other = project["id"], fresh["id"]
    repo, second = "example/calculator", "example/fresh"
    log = h.state.parent / "dependabot.log"
    ask = h.request
    url = f"projects/{pid}"
    endpoint = url + "/maintenance"

    def board():
        return ask("maintenance")

    def get(project_id=pid, snapshot=None):
        return next(p for p in (snapshot or board())["projects"] if p["id"] == project_id)

    def form(operation, project_id=pid, **kw):
        saved = board()
        p = get(project_id, saved)
        return {key: p[key] for key in ("revision", "environment_revision", "github_revision")} | {
            "request_id": str(uuid.uuid4()), "model_revision": saved["revision"], "operation": operation, **kw}

    def call(operation, project_id=pid, status=200, **kw):
        return ask(f"projects/{project_id}/maintenance", form(operation, project_id, **kw), status=status)

    def mode(value, project_id=pid, status=200):
        return call("set", project_id, status, mode=value)

    def bind(repository, project_id=pid):
        path = f"projects/{project_id}/github"
        return ask(path, {"revision": ask(path)["revision"], "repository": repository, "ci": "off", "required": []})

    def item(number=1, source="alert", snapshot=None, project_id=pid):
        return next(i for i in get(project_id, snapshot)["items"] if i["number"] == number and i["source"] == source)

    def runs():
        return int(h.sql("SELECT count(*) FROM maintenance_attempts"))

    def wait(i, status="verified"):
        return h.wait_for({"id": i["run_id"], "conversation_id": i["conversation_id"]}, status, pid)

    assert board()["lead"] is None and get()["mode"] == "off"
    assert ask("state")["can_maintain"]
    for remote in (h.OWNER, h.USER):
        assert not ask("state", remote=remote)["can_maintain"]
    # From any device, for the projects one administers.
    assert ask("maintenance", remote=h.OWNER) == board()
    assert ask("maintenance", remote=h.USER)["projects"] == []
    ask(endpoint, form("sync"), remote=h.USER, status=403)
    mode("track", status=400)
    bind(repo)
    bind(second, other)

    # The last choice wins, for the projects the admin was shown. Source-only
    # changes keep the current event and alert permissions untouched.
    defaults = "maintenance/defaults"

    def change_default(value, selected=None, *, status=200, remote=None, saved=None):
        data = {"mode": value, "revision": (saved or ask(defaults, remote=remote))["revision"], "scope": "global"}
        if selected:
            data.update(scope="project", project=selected)
        return ask(defaults, data, status=status, remote=remote)

    def policy():
        return h.sql(f"SELECT policy,notify_revision,event_revision FROM maintenance_projects WHERE project_id='{pid}'")

    original = ask(defaults)
    assert original["mode"] is None and all(p["fresh"] for p in original["projects"])
    assert not ask(defaults, remote=h.USER)["projects"]
    change_default("track", pid, status=403, remote=h.USER)
    change_default("prepare", status=400)
    assert ask(defaults) == original
    # A project that joined after the preview keeps its mode until somebody looked at it.
    partly = ask(defaults, {"scope": "global", "mode": "track", "projects": [pid]})
    assert {p["id"]: (p["mode"], p["fresh"]) for p in partly["projects"]} == {pid: ("track", False), other: ("off", True)}
    change_default("off")
    tracking = change_default("track", saved=original)
    assert all(p["mode"] == "track" and not p["pinned"] for p in tracking["projects"])
    receipt = policy()
    override = change_default("track", pid)
    assert [p["id"] for p in override["projects"] if p["pinned"]] == [pid]
    change_default("off")
    assert policy() == receipt and get()["mode"] == "track" and get(other)["mode"] == "off"
    change_default("inherit", pid)
    reset = change_default("inherit")
    assert reset["mode"] is None and not any(p["pinned"] for p in reset["projects"])
    assert get()["mode"] == "off" and not runs() and not log.exists()
    mode("prepare", status=400)
    call("sync", status=400)
    assert h.cli("maintenance", "sync") == board()
    assert not log.exists()
    lead = {"provider": "codex", "model": "maintenance", "effort": "high"}
    for change in ({"provider": "opencode"}, {"model": "--arg"}, {"effort": None}):
        ask("maintenance", {"revision": 0, "lead": lead | change}, status=400)
    assert ask("maintenance", {"revision": 0, "lead": lead}, remote=h.USER)["lead"] == lead and board()["lead"] is None
    assert ask("maintenance", {"revision": 0, "lead": lead})["lead"] == lead
    ask("maintenance", {"lead": lead})
    mode("drive", status=400)
    mode("prepare", other, status=400)
    mode("track")
    mode("track", other)
    alert = bot.alert(repo)
    twin = bot.alert(repo, 2, advisory="GHSA-1234-5678-abcd")
    pull = bot.pull(repo)
    bot.scenario(h, repo, [alert, twin, bot.alert(repo, 3, version=None)], [pull, bot.pull(repo, 43, bot=False)])
    bot.scenario(h, second, [bot.alert(second)], [])
    call("pickup", status=400)
    assert not log.exists()
    saved = h.cli("maintenance", "sync")
    assert len(log.read_text().splitlines()) == 4 and len(get()["items"]) == 4
    assert get()["alerts"] == get()["prs"] == "complete"
    assert not any(i["can_prepare"] for i in get()["items"])
    assert item(source="pr", number=42)["base"] == "b"*40
    assert item()["id"] != item(project_id=other)["id"]
    assert "PRIVATE" not in json.dumps(saved)
    call("prepare", status=400, item=item()["id"])
    bot.scenario(h, repo, "unavailable", "partial")
    call("sync")
    assert get()["alerts"] == get()["prs"] == "incomplete"
    assert get()["items"] == get(snapshot=saved)["items"]
    bot.scenario(h, repo, [alert, twin], "malformed")
    call("sync")
    assert get()["alerts"] == "complete" and get()["prs"] == "incomplete"
    assert item(3)["state"] == "closed" and item(42, "pr")["state"] == "open"
    assert h.sql("SELECT count(*) FROM runs") == "0"
    print("✓ Private cross-project tracking, explicit opt-in and separate source coverage", flush=True)

    stale = form("sync")
    mode("prepare")
    ask(endpoint, stale, status=409)
    call("prepare", status=409, item=item()["id"])
    bot.scenario(h, repo, [alert, twin], [pull])
    call("pickup")
    assert not runs() and item()["can_prepare"]
    assert not item(42, "pr")["can_prepare"]
    call("prepare", status=409, item=item(42, "pr")["id"])
    call("prepare", status=409, item=item(project_id=other)["id"])
    assert item()["covered_by"] == [42] and item(42, "pr")["covered_by"] is None
    bot.scenario(h, repo, [alert, twin], [bot.pull(repo, head="c"*40)])
    call("prepare", status=409, item=item()["id"])
    assert not runs() and item(42, "pr")["state"] == "open"
    # Only a pull request on the same package holds it back.
    other_package = bot.pull(repo, 44, ref="npm_and_yarn/left-pad-1.3.0")
    bot.scenario(h, repo, [alert, twin], [other_package])
    call("sync")
    assert item()["covered_by"] == [] and item(42, "pr")["state"] == "closed"
    assert "left-pad" not in json.dumps(board())
    packet = form("prepare", item=item()["id"])
    with ThreadPoolExecutor(2) as pool:
        list(pool.map(lambda _: ask(endpoint, packet), range(2)))
    assert runs() == 1
    run = wait(item())
    assert run["model"] == "maintenance" and run["effort"] == "high"
    assert run["kind"] == "build" and run["delivery"]["repairs"] == 1
    assert run["delivery"]["rounds"][0]["verdict"] == "approved"
    assert "minimist" in run["prompt"] and "PRIVATE" not in run["prompt"]
    assert item()["work_ref"] == item(2)["work_ref"] == run["work_ref"] == {
        "id": run["id"], "number": 1, "label": "Quick fix", "title": "Dependabot alert #1 · minimist (npm)"
    }
    assert item(42, "pr")["work_ref"] is None
    assert item()["state"] == "integration" and item(2)["state"] == "tracked"
    assert item(2)["run_id"] == item()["run_id"]
    ask("state?review="+run["id"], remote=h.USER, status=404)
    ask(endpoint, {**packet, "item":item(2)["id"]}, status=409)
    before = log.read_text()
    h.stop()
    h.launch()
    ask(endpoint, packet)
    assert before == log.read_text()
    call("pickup")
    assert runs() == 1
    print("✓ Reviewed candidate, immutable private evidence and restart-safe deduplication", flush=True)

    def configure(check, drive=""):
        path = url + "/environments"
        local = next(e for e in ask(path)["environments"] if e["id"] == project["machine_id"])
        ask(path, {"action":"configure", "id":local["id"], "revision":local["settings_revision"],
                   "verify":check, "activate":True, "packs":[], "live_drive":drive})

    # A failed check cannot be promoted. Repeated CLI calls neither retry that
    # run nor resolve the same key to another future item.
    stale = form("pickup")
    configure("exit 1")
    ask(endpoint, stale, status=409)
    changed = bot.alert(repo, 4, manifest="tools/package-lock.json", severity="critical")
    bot.scenario(h, repo, [alert, twin, changed], [])
    key = str(uuid.uuid4())
    args = ("maintenance", "sync", pid, "--pickup", "--request-id", key)
    picked = h.cli(*args)
    assert item(4, snapshot=picked)["run_id"] != run["id"]
    failed = wait(item(4), "blocked")
    assert item(4)["state"] == "blocked" and item(4)["can_prepare"]
    assert failed["delivery"]["rounds"][0]["check"] == "failed"
    before = log.read_text()
    h.cli(*args)
    assert before == log.read_text()
    call("pickup")
    assert runs() == 2
    configure(h.CHECK, "python3 -B -c 'from calculator import add; print(add(2, 3))'")
    mode("drive")
    bot.scenario(h, repo, [changed], "unavailable")
    call("prepare", status=409, item=item(4)["id"])
    assert runs() == 2 and not item(4)["can_prepare"]
    bot.scenario(h, repo, [changed], [])
    call("sync")
    call("prepare", item=item(4)["id"])
    result = wait(item(4))
    assert result["delivery"]["rounds"][0]["drive"]["passed"]
    assert item(4)["state"] == "integration" and runs() == 3
    assert item(1)["state"] == item(2)["state"] == "closed"
    print("✓ CLI pickup, failed proof, explicit retry, selected dev check and Live drive", flush=True)

    def queue(n):
        block = ask(url+"/runs", {"kind":"ask","prompt":"Long running maintenance blocker"})
        h.await_input(block)
        bot.scenario(h, repo, [bot.alert(repo,n,package=f"dep-{n}")], [other_package])
        call("pickup")
        i = item(n)
        assert i["state"] == "queued"
        return block, i

    def unblock(block, i):
        ask(f"runs/{block['id']}/cancel", {})
        result = wait(i, "blocked")
        assert not result["delivery"]["rounds"]
        assert h.sql(f"SELECT count(*) FROM model_usage WHERE run_id='{i['run_id']}'") == "0"

    mode("prepare")
    block, i = queue(5)
    bot.scenario(h, repo, [bot.alert(repo,5,package="dep-5",version="2.0.0")], [])
    unblock(block, i)
    assert item(5)["state"] == "blocked"
    block, i = queue(6)
    mode("off")
    assert get()["items"] == []
    before = log.read_text()
    unblock(block, i)
    assert log.read_text() == before
    mode("prepare")
    call("pickup")
    assert runs() == 5
    block, i = queue(7)
    bind("example/elsewhere")
    assert get()["mode"] == "off" and not get()["items"]
    unblock(block, i)
    bind(repo)
    mode("prepare")
    call("pickup")
    assert runs() == 6 and item(7)["state"] == "blocked"
    block, i = queue(8)
    snapshot = board()
    ask("maintenance", {"revision": snapshot["revision"], "roster_revision": snapshot["roster_revision"],
                        "lead": lead | {"effort": "medium"}})
    unblock(block, i)
    assert runs() == 7
    print("✓ Queue rejects changed upstream data, disabled policy, moved bindings and superseded leads", flush=True)

    def await_read():
        until(lambda: (h.state.parent/"waiting").exists(), timeout=3)

    # Revoke while an otherwise successful dispatch recheck is waiting on
    # GitHub. None of the freshly prepared provider work can start.
    block, i = queue(9)
    bot.scenario(h, repo, [bot.alert(repo, 9, package="dep-9")], "sleep")
    ask(f"runs/{block['id']}/cancel", {})
    await_read()
    mode("track")
    (h.state.parent/"release").touch()
    wait(i, "blocked")
    assert h.sql(f"SELECT count(*) FROM model_usage WHERE run_id='{i['run_id']}'") == "0"
    (h.state.parent/"waiting").unlink()
    (h.state.parent/"release").unlink()
    mode("prepare")

    # A role or binding change during a slow scan cannot resurrect the old policy.
    bot.scenario(h, repo, "sleep", [])
    with ThreadPoolExecutor(1) as pool:
        future = pool.submit(ask, endpoint, form("pickup"), status=409)
        await_read()
        assert get()["alerts"] == get()["prs"] == "incomplete"
        bind("")
        (h.state.parent/"release").touch()
        future.result()
    assert get()["mode"] == "off" and not get()["items"]
    bind(repo)
    change_default("track")
    assert get()["mode"] == "off"
    change_default("inherit", pid)
    assert get()["mode"] == "track"
    packet = form("sync")
    h.sql(f"UPDATE members SET role='user' WHERE project_id='{pid}' AND login='local'")
    assert [p["id"] for p in board()["projects"]] == [other]
    ask(endpoint, packet, status=403)
    h.sql(f"UPDATE members SET role='admin' WHERE project_id='{pid}' AND login='local'")
    change_default("track")
    assert get()["mode"] == "off"
    mode("track")
    ask(endpoint, packet, status=409)
    assert runs() == 8 and "PRIVATE" not in h.sql("SELECT * FROM maintenance_items")
    print("✓ Fenced in-flight read, disabled disconnect, removed access and role restoration", flush=True)

    # With a cap of one turn, an Ask holds the server so admitted work stays
    # queued. Four opted-in repositories get one place each.
    ask("server/turns", {"turns": 1})
    block = ask(url+"/runs", {"kind":"ask","prompt":"Long running maintenance blocker"})
    h.await_input(block)
    mode("prepare")
    bot.scenario(h, repo, [bot.alert(repo, 10, package="dep-10")], [])
    candidates = [pid]
    for n in range(3):
        path = str(h.state.parent/f"inventory-{n}")
        new = ask("projects", {"path":path,"verify":"true","create":True})["id"]
        name = f"example/project-{n}"
        bind(name, new)
        mode("prepare", new)
        bot.scenario(h, name, [bot.alert(name)], [])
        candidates.append(new)
    for project_id in candidates[:2]:
        call("pickup", project_id)
    bot.scenario(h, repo, [bot.alert(repo, 10, package="dep-10"), bot.alert(repo, 11, package="dep-11")], [])
    call("pickup", status=409)
    with ThreadPoolExecutor(2) as pool:
        list(pool.map(lambda project_id: call("pickup", project_id), candidates[2:]))
    active = [i for p in board()["projects"] for i in p["items"] if i["state"] == "queued"]
    assert len(active) == 4 and runs() == 12
    for i in active:
        ask(f"runs/{i['run_id']}/cancel", {})
    ask(f"runs/{block['id']}/cancel", {})
    ask("server/turns", {"turns": None})
    print("✓ Every project queues its own fix, one at a time each", flush=True)

    # A pull request that opens on the same package while the fix is queued
    # stops it. One on another package never does.
    block, i = queue(24)
    waiting = [bot.alert(repo, 24, package="dep-24")]
    bot.scenario(h, repo, waiting, [other_package, bot.pull(repo, 45, ref="npm_and_yarn/dep-24-2.0.0")])
    unblock(block, i)
    call("sync")
    assert item(24)["covered_by"] == [45] and item(24)["state"] == "blocked"
    block, i = queue(25)
    bot.scenario(h, repo, [bot.alert(repo, 25, package="dep-25")],
                 [other_package, bot.pull(repo, 46, ref="pip/unrelated-2.0.0")])
    ask(f"runs/{block['id']}/cancel", {})
    assert wait(i)["delivery"]["rounds"][0]["verdict"] == "approved"
    print("✓ A queued fix stops for a new PR on its own package only", flush=True)

    before = runs()
    meter = Path(h.env["CODEX_HOME"]) / "simulated-percent"
    assert meter.parent == h.state.parent / "fixture-codex-home"
    meter.write_text("90")
    bot.scenario(h, repo, [bot.alert(repo, 12, package="dep-12")], [])
    call("pickup")
    result = wait(item(12), "blocked")
    assert "usage reserve" in result["progress"] and not result["delivery"]["rounds"]
    assert item(12)["state"] == "blocked" and item(12)["can_prepare"]
    assert h.sql(f"SELECT count(*) FROM model_usage WHERE run_id='{result['id']}'") == "0"
    meter.write_text("89")
    call("pickup")
    assert runs() == before + 1
    # The disposable reviewer requests one repair and reports a second
    # window at 96%. The repair must stop without switching the lead.
    bot.scenario(h, repo, [bot.alert(repo, 13, package="REV_REPAIR_REV_RESERVE")], [])
    call("pickup")
    result = wait(item(13), "blocked")
    assert "usage reserve" in result["progress"] and result["model"] == "maintenance"
    assert len(result["delivery"]["rounds"]) == 1
    assert result["delivery"]["rounds"][0]["verdict"] == "changes_requested"
    assert h.sql(f"SELECT step FROM model_usage WHERE run_id='{result['id']}' ORDER BY step") == "lead\nreview"
    print("✓ The 90% reserve blocks new maintenance DEV work and repairs without switching models", flush=True)

    # Another admin runs a project's maintenance from their own device, with
    # their own lead and accounts. The owner sees who does.
    def theirs(path, body=None, status=200):
        return ask(path, body, remote=h.USER, status=status)

    def their_form(operation, **kw):
        saved = theirs("maintenance")
        p = get(snapshot=saved)
        assert "events" not in p and "notify" not in p
        return {key: p[key] for key in ("revision", "environment_revision", "github_revision")} | {
            "request_id": str(uuid.uuid4()), "model_revision": saved["revision"], "operation": operation, **kw}

    ask(url+"/members", {"login": h.USER, "role": "admin"})
    owner_login = get(snapshot=theirs("maintenance"))["run_by"]
    assert owner_login == h.OWNER, owner_login
    theirs_default = change_default("track", remote=h.USER)
    assert [p["id"] for p in theirs_default["projects"]] == [pid]
    controlled = theirs_default["projects"][0]
    assert controlled["managed"] and not controlled["events"] and not controlled["alerts"]
    change_default("inherit", pid, status=409, remote=h.USER)
    assert get(snapshot=theirs("maintenance"))["run_by"] == h.OWNER
    theirs(endpoint, their_form("sync"), status=409)
    taken = theirs(endpoint, their_form("set", mode="prepare"))
    assert get(snapshot=taken)["run_by"] is None and get()["run_by"] == h.USER
    call("sync", status=409)
    # Their work waits behind this turn, so it is still there to be cancelled.
    block = ask(url+"/runs", {"kind":"ask","prompt":"Long running maintenance blocker"})
    h.await_input(block)
    bot.scenario(h, repo, [bot.alert(repo, 14, package="dep-14")], [])
    theirs(endpoint, their_form("pickup"))
    owner = h.sql("SELECT c.owner_login FROM maintenance_attempts a JOIN runs r ON r.id=a.run_id "
                  "JOIN conversations c ON c.id=r.conversation_id ORDER BY r.created_at DESC LIMIT 1")
    assert owner == h.USER
    # Their private chat stays theirs: the owner sees the state alone.
    assert item(14)["run_id"] is None and item(14)["state"] != "open"
    mine = item(14, snapshot=theirs("maintenance"))
    ask(f"runs/{mine['run_id']}/cancel", {}, remote=h.USER)
    ask(f"runs/{block['id']}/cancel", {})
    ask(url+"/members", {"login": h.USER, "role": "user"})
    assert get()["mode"] == "off"
    mode("prepare")
    assert get()["run_by"] is None
    print("✓ A project admin runs maintenance from their own device with their own lead", flush=True)
