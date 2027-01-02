"""Owner and project Admin workflows on integration.py's disposable dev host."""
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime
import json
import os
from pathlib import Path
import subprocess
import uuid
import testbox
from waiting import until


def counts(row):
    return row["in_flight"], row["queued"], row["follow_ups"]


def exercise(h, project, fresh):
    pid, other = project["id"], fresh["id"]
    request, cli, sql = h.request, h.cli, h.sql
    url = f"projects/{pid}"
    local = project["machine_id"]
    request(url, {**project, "mode": "small"})
    profile = Path(request("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()

    def rejected(*args, expected="409 Conflict"):
        proc = subprocess.run(["scripts/subfloor", "cli", *args], env=h.env, text=True,
                              capture_output=True, timeout=10)
        assert proc.returncode and not proc.stdout and expected in proc.stderr, proc

    def env(project, machine):
        rows = cli("env", "list", project)
        assert any(p["id"] == "linux" for p in rows["packs"])
        return next(e for e in rows["environments"] if e["id"] == machine)

    def use(project, machine):
        cli("env", "use", project, machine)

    def machine(machine_id):
        snapshot = request("machines")
        assert datetime.fromisoformat(snapshot["as_of"]).tzinfo
        target = next(m for m in snapshot["machines"] if m["id"] == machine_id)
        rows = target["projects"]
        assert target["selected"] == sum(row["active"] for row in rows)
        assert counts(target) == tuple(sum(counts(r)[i] for r in rows) for i in range(3))
        return target

    def state(project):
        return next(p for p in request("state")["projects"] if p["id"] == project)

    def cancel(turn, remote=None):
        request(f"runs/{turn['id']}/cancel", {}, remote=remote)

    assert machine(local)["selected"] == 2 and counts(machine(local)) == (0, 0, 0)
    assert "devbox" in [d["name"] for d in cli("machine", "devices")["devices"]]
    remote = cli("env", "register", pid, "--name", "Dev VM",
                 "--address", "devbox", "--platform", "linux")["id"]
    cli("env", "attach", other, remote)
    # All transport requests go to fixture-dev which starts the disposable runner locally.
    config = h.state / "dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)
    subprocess.run(["scripts/subfloor-dev-runner", "--pair", remote], check=True,
                   env={"PATH": os.environ["PATH"], "HOME": str(h.state / "dev-home")})
    missing = cli("machine", "check", remote)["observation"]
    assert not missing["runner"] and missing["detail"] == "The test box identity could not be verified."
    cli("machine", "edit", remote, "--revision", "1", "--name", "Shared dev", "--runner", "runner-fixture")
    current = machine(remote)
    assert current["checked_at"] is None and current["runner"] == "runner-fixture"
    assert current["revision"] == 2 and current["pause_revision"] == 1
    rejected("machine", "edit", remote, "--revision", "1", "--address", "changed")
    rejected("machine", "pause", remote, "--revision", "1", "--pause-revision", "1")
    assert cli("env", "check", pid, remote)["observation"] == missing
    check = h.CHECK + "\necho private-command"
    cli("env", "configure", pid, remote, "--revision", "1", "--verify", "echo earlier", "--live-drive",
        "echo private-drive", "--pack", "postgres", "--pack", "linux")
    # The last save wins, also from a page that was read before the one above.
    cli("env", "configure", pid, remote, "--revision", "1", "--verify", check)
    cli("env", "configure", pid, remote, "--revision", "2", "--pack", "linux")
    use(pid, remote)
    active = env(pid, remote)
    assert active["active"] and active["packs"] == ["linux"]
    assert active["live_drive"] == "echo private-drive" and active["verify"] == check
    assert active["settings_revision"] == 4
    cli("env", "configure", other, remote, "--revision", "1", "--verify", "echo other-only",
        "--pack", "linux", "--activate")
    cli("env", "configure", other, remote, "--revision", "2", "--clear-packs")
    assert env(other, remote)["verify"] == "echo other-only" and not env(other, remote)["packs"]
    # Reveal the peer identity only after both projects have selected the legacy target.
    assert testbox.designate(h, "devbox") == remote
    assert machine(remote)["pooled"] and machine(remote)["selected"] == 2
    for project_id in (pid, other):
        inventory = request(f"projects/{project_id}/environments")
        target = next(e for e in inventory["environments"] if e["id"] == remote)
        shared = next(e for e in inventory["boxes"] if e["id"] == remote)
        assert target["box"] == shared["box"] and "account" not in shared["box"]
    assert cli("machine", "check", remote)["observation"]["runner"]
    assert cli("env", "check", pid, remote)["observation"]["runner"]
    assert env(pid, remote)["verify"] == check and env(other, remote)["verify"] == "echo other-only"
    print("✓ Typed discovery, registration, attachment, checks, connection edits and preserving omitted settings", flush=True)

    def conversation():
        return request("state?conversation=" + held["conversation_id"], remote=h.USER)["runs"][-1]

    # These counts read work queued behind one running turn, so the server
    # runs one turn at a time here.
    request("server/turns", {"turns": 1})
    held = request(url + "/runs", {"kind": "build", "prompt": "Long running private-title"}, remote=h.USER)
    until(lambda: conversation()["input_open"])
    private = request(url + "/runs", {"kind": "build", "prompt": "private-queued"}, remote=h.USER)
    payload = {"kind": "sprint", "prompt": "Review this private-sprint", "request_id": str(uuid.uuid4()),
               "reviewer": {"workload": "medium"}}
    accepted = request(url + "/runs", payload)
    waiting = request(f"projects/{other}/runs", {"kind": "build", "prompt": "other-only"})
    fleet = cli("machine", "list")
    assert not any(word in json.dumps(fleet) for word in
                   (h.USER, "private-", "other-only", "calculator.py", held["id"], private["conversation_id"],
                    "model", "worktree", "prompt", project["path"]))
    until(lambda: sql(f"SELECT held FROM runs WHERE id='{waiting['id']}'") == "Waiting for a free turn")
    before = machine(remote)
    assert counts(before) == (1, 3, 0)
    assert {row["id"]: counts(row) for row in before["projects"]} == {pid: (1, 2, 0), other: (0, 1, 0)}
    assert counts(machine(local)) == (0, 0, 0)
    pause = f"machines/{remote}/pause"
    note = "Storage upgrade at noon"
    body = {"paused": True, "pause_note": note, "revision": 2, "pause_revision": 1}
    request(pause, body, remote=h.USER, status=403)
    request(pause, {**body, "pause_note": "x"*201}, status=400)
    request(pause, {**body, "pause_note": "line\nbreak"}, status=400)
    prior = state(pid)
    cli("machine", "pause", remote, "--revision", "2", "--pause-revision", "1", "--note", note)
    paused = machine(remote)
    assert paused == {**before, "paused": True, "pause_note": note, "pause_revision": 2,
                      "box": {**before["box"], "state": "paused"}}
    assert state(pid) == {**prior, "dev_paused": True}
    assert state(other)["dev_paused"] and not machine(local)["paused"]
    request(pause, {**body, "paused": False, "pause_note": ""}, status=409)
    denied = {"kind": "build", "prompt": "blocked attempt", "request_id": str(uuid.uuid4())}

    def footprint():
        return sql("""SELECT (SELECT count(*) FROM runs), (SELECT count(*) FROM run_requests),
            (SELECT count(*) FROM model_usage), count(*), max(updated_at) FROM conversations""")

    initial = footprint()
    assert request(url + "/runs", payload) == accepted
    assert "different assignment" in request(url + "/runs", {**payload, "prompt": "changed"}, status=409)["error"]
    for change in ({}, {"kind": "sprint"}, {"conversation_id": held["conversation_id"]}):
        message = request(url + "/runs", {**denied, **change}, remote=h.USER, status=409)["error"]
        assert "paused" in message and note not in message
    rejected("run", pid, "build", "blocked attempt", "--request-id", denied["request_id"], expected="paused")
    assert footprint() == initial
    request(url + "/environments", remote=h.USER, status=403)
    member = request("state", remote=h.USER)
    assert member["projects"][0]["dev_paused"] and note not in json.dumps(member)
    request(url + "/members", {"login": h.USER, "role": "admin"})
    request("machines", remote=h.USER, status=403)
    request(pause, {**body, "pause_revision": 2}, remote=h.USER, status=403)
    admin = request(url + "/environments", remote=h.USER)
    assert admin["environments"][0]["paused"] and admin["environments"][0]["pause_note"] == note
    assert not any(s in json.dumps(admin) for s in ("runner-fixture", "in_flight", "other-only", other, "follow_ups", "queued"))
    request(f"projects/{other}/environments", remote=h.USER, status=404)
    request(f"{url}/environments/{remote}/check", {}, remote=h.USER, status=409)
    request(url + "/members", {"login": h.USER, "role": "user"})
    print("✓ Owner-only controls, private cross-project totals, exact retries, role and pause boundaries", flush=True)

    adm = cli("admin", pid, "Explain this target")
    ask = cli("run", pid, "ask", "Long running read only")
    use(other, local)
    assert not state(other)["dev_paused"]
    # An inactive shared assignment stays in history but no longer grants access.
    rejected("env", "detach", other, remote, "--revision", "3")
    assert sql(f"SELECT verify FROM project_environments WHERE project_id='{other}' AND machine_id='{remote}'") == "echo other-only"
    snapshot = machine(remote)
    detached = next(row for row in snapshot["projects"] if row["id"] == other)
    assert not detached["attached"] and not detached["active"] and counts(detached) == (0, 1, 0)
    assert counts(snapshot) == (1, 3, 0) and snapshot["selected"] == 1
    unaffected = cli("run", other, "build", "accept using Local")
    assert counts(machine(local)) == (0, 1, 0)
    cancel(unaffected)
    cancel(waiting)
    cancel(private, remote=h.USER)
    assert len(machine(remote)["projects"]) == 1 and counts(machine(remote)) == (1, 1, 0)
    with ThreadPoolExecutor(4) as readers:
        for snap in readers.map(machine, [remote] * 12):
            assert counts(snap) == (1, 1, 0) and snap["paused"]
    # The pause stops fresh loans and assignments. It must still let both
    # previously accepted checks finish on their original shared target.
    request(f"runs/{held['id']}/steer", h.update("finish now"), remote=h.USER)
    until(lambda: conversation()["status"] != "running")
    assert conversation()["status"] == "verified"
    request("server/turns", {"turns": None})
    assert h.wait_for(accepted, "verified")["delivery"]["stage"] == "approved"
    assert h.wait_for(adm, "complete")["kind"] == "ask"
    h.await_input(ask)
    assert counts(machine(remote)) == (0, 0, 0)
    assert machine(remote)["paused"] and machine(remote)["box"]["state"] == "paused"
    cli("machine", "resume", remote, "--revision", "2", "--pause-revision", "2")
    cancel(ask)
    h.wait_for(ask, "cancelled")
    assert sql(f"SELECT count(*) FROM model_usage WHERE run_id='{accepted['id']}'") == "2"
    assert request(url + "/runs", payload) == accepted
    assert b"calculator.py" in request(f"runs/{accepted['id']}/patch", raw=True)[1]
    cli("machine", "pause", remote, "--revision", "2", "--pause-revision", "3", "--note", note)
    h.stop()
    h.launch()
    assert machine(remote)["paused"] and state(pid)["dev_paused"]
    rejected("machine", "resume", remote, "--revision", "2", "--pause-revision", "1")
    cli("machine", "resume", remote, "--revision", "2", "--pause-revision", "4")
    assert not state(pid)["dev_paused"] and machine(remote)["pause_note"] == ""
    # The refused request did not consume its key. A repeat now becomes a normal launch.
    args = ["run", pid, "build", "blocked attempt", "--request-id", denied["request_id"]]
    launched = cli(*args)
    assert cli(*args) == launched
    assert h.wait_for(launched, "verified")["machine_id"] == remote
    print("✓ Assigned machine after detach, cancellation, Ask, ADM, verified work, reboot and resume", flush=True)

    # Keep one detached assignment visible until it leaves the queue. This
    # and the scenarios below queue behind one held turn: one turn at a time.
    request("server/turns", {"turns": 1})
    hold = cli("run", pid, "ask", "Long running")
    h.await_input(hold)
    device = cli("env", "register", pid, "--name", "Private device", "--address", "other-private-device",
                 "--platform", "linux", "--runner", "private-runner")["id"]
    cli("env", "configure", pid, device, "--revision", "1", "--verify", "echo private", "--activate")
    assert not machine(device)["pooled"]
    rejected("machine", "forget", remote, "--revision", "2", expected="A shared test box cannot be forgotten")
    waiting = cli("run", pid, "build", "queued before switching")
    use(pid, local)
    rejected("env", "detach", pid, device, "--revision", "1")
    cli("env", "detach", pid, device, "--revision", "2")
    rejected("machine", "forget", device, "--revision", "1", expected="accepted work")
    assert counts(machine(device)) == (0, 1, 0)
    cancel(waiting)
    cli("machine", "forget", device, "--revision", "1")
    cancel(hold)
    h.wait_for(hold, "cancelled")
    simultaneous_pause(h, url, local, machine, hold["conversation_id"])
    follow_ups(h, url, local, machine)
    windows = cli("env", "register", pid, "--name", "Example Windows",
                  "--address", "windows.example.ts.net", "--platform", "windows")["id"]
    cli("env", "configure", pid, windows, "--pack", "windows")
    assert env(pid, windows)["packs"] == ["windows"]
    cli("env", "configure", pid, windows, "--pack", "revit")
    assert env(pid, windows)["packs"] == ["revit", "windows"]
    rejected("env", "configure", pid, windows, "--pack", "revit", expected="Remove revit before removing windows.")
    inventory = cli("env", "list", pid)
    cli("env", "request", pid, "--revision", str(inventory["request_revision"]),
        "--kind", "vm", "--platform", "windows", "--pack", "revit")
    assert cli("env", "list", pid)["request"]["packs"] == ["revit", "windows"]


def simultaneous_pause(h, url, local, machine, chat):
    """Block an accepted launch just before its chat update. Pause must wait."""
    path = f"machines/{local}/pause"
    body = {"kind": "build", "prompt": "Long running under maintenance",
            "conversation_id": chat, "request_id": str(uuid.uuid4())}
    env = {**h.env, "PGHOST": str(h.state / "pg"), "PGDATABASE": "postgres"}

    def blocked_on(fragment):
        until(lambda: h.sql(f"""SELECT count(*) FROM pg_stat_activity WHERE wait_event_type='Lock'
                            AND query LIKE '%{fragment}%'""") == "1", fragment, timeout=5)

    with ThreadPoolExecutor(2) as pool, subprocess.Popen(
            ["psql", "-XqAt", "-v", "ON_ERROR_STOP=1"], env=env, text=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE) as lock:
        print(f"BEGIN; SELECT id FROM conversations WHERE id='{chat}' FOR UPDATE;", file=lock.stdin, flush=True)
        assert lock.stdout.readline().strip() == chat
        launch = pool.submit(h.request, url + "/runs", body)
        blocked_on("UPDATE conversations")
        pause = pool.submit(h.request, path, {"paused": True, "revision": 1, "pause_revision": 1})
        blocked_on("UPDATE machine_maintenance")
        assert not machine(local)["paused"]
        print("COMMIT;", file=lock.stdin, flush=True)
        accepted = launch.result()
        assert pause.result()["ok"]
    assert h.request(url + "/runs", body) == accepted
    h.request(url + "/runs", {"kind": "build", "prompt": "after pause"}, status=409)
    h.await_input(accepted)
    assert counts(machine(local)) == (1, 0, 0)
    h.request(f"runs/{accepted['id']}/cancel", {})
    h.wait_for(accepted, "cancelled")
    h.request(path, {"paused": False, "revision": 1, "pause_revision": 2})
    print("✓ Concurrent launch commits before maintenance with one retrievable receipt", flush=True)


def follow_ups(h, url, local, machine):
    request = h.request
    path = f"machines/{local}/pause"

    def pause(paused):
        target = machine(local)
        request(path, {"paused": paused, "revision": target["revision"],
                       "pause_revision": target["pause_revision"]})

    def turn(kind, prompt, **options):
        return request(url + "/runs", {"kind": kind, "prompt": prompt, **options})

    def progress(turn):
        return request("state?conversation=" + turn["conversation_id"])["runs"]

    # Keep both jobs queued until the Ask starts, even on a busy test host.
    task = request(url + "/jobs", {"request_key": str(uuid.uuid4()), "argv": ["sleep", "20"],
                                  "label": "unrelated job", "timeout": 25})
    assert counts(machine(local)) == (0, 0, 0)
    # Hold the only turn while the jobs finish. The queued Ask runs before
    # the continuation, which is background work.
    parent = turn("build", "queue background two commands")
    first = turn("ask", "Long running until jobs finish")
    second = turn("ask", "Long running until child visible")
    pause(True)
    request(url + "/runs", {"kind": "build", "prompt": "new spend"}, status=409)
    original = h.wait_for(parent, "verified")
    assert original["job_wake"] == "pending" and original["lane"] == 1
    assert h.await_input(first)["lane"] == original["lane"]
    assert counts(machine(local)) == (0, 0, 1)
    request(f"jobs/{task['id']}/kill", {})
    until(lambda: all(j["state"] in ("failed", "succeeded") for j in progress(parent)[0]["jobs"]))
    # The continuation belongs to the original developer. Each Ask holds
    # DEV 1 in turn, even though DEV 2 is available.
    child = until(lambda: (row := progress(parent)[-1]).get("job_parent") == parent["id"] and row)

    def waiting_behind(ask):
        until(lambda: h.sql(f"SELECT held FROM runs WHERE id='{child['id']}'") == "Waiting for DEV 1")
        assert counts(machine(local)) == (0, 1, 0)
        state = request("state?conversation=" + parent["conversation_id"])
        _, queued = state["runs"]
        assert queued["id"] == child["id"] and queued["job_parent"] == parent["id"] and queued["status"] == "queued"
        dev, = [a for a in state["agent_work"] if a["role"] == "DEV" and a.get("lane") == original["lane"]]
        assert dev["work"]["id"] == ask["id"] and dev["queued"] == 1 and dev["next"]["id"] == child["id"]

    waiting_behind(first)
    request(f"runs/{first['id']}/cancel", {})
    assert h.await_input(second)["lane"] == original["lane"]
    waiting_behind(second)
    request(f"runs/{second['id']}/cancel", {})
    resumed = h.wait_for(child, "verified")
    assert resumed["conversation_id"] == parent["conversation_id"] and resumed["lane"] == original["lane"]
    assert counts(machine(local)) == (0, 0, 0)
    assert len(progress(parent)) == 2 and progress(parent)[-1]["job_wake"] == "off"
    pause(False)

    stopped = turn("build", "queue background long command")
    report = h.wait_for(stopped, "verified")
    assert counts(machine(local)) == (0, 0, 1)
    request(f"jobs/{report['jobs'][0]['id']}/kill", {})
    assert counts(machine(local)) == (0, 0, 0)
    until(lambda: progress(stopped)[0]["job_wake"] == "skipped")
    assert len(progress(stopped)) == 1
    request("server/turns", {"turns": None})
    print("✓ Local pause, automatic job follow-up through the queue, cancelled and unrelated jobs excluded", flush=True)
