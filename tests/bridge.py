"""A request and answer on the disposable project and fleet fixtures."""
from concurrent.futures import ThreadPoolExecutor
import json
import os
import subprocess

import testbox
from fleet import until


def exercise(h, project, fresh):
    call, cli, sql = h.request, h.cli, h.sql
    pid, other = project["id"], fresh["id"]
    url = f"projects/{pid}"
    env = url + "/environments"
    edit = env + "/request"
    alt = f"projects/{other}/environments"
    request = {"action": "request", "revision": 0, "kind": "vm", "platform": "linux",
               "packs": ["linux"], "note": "Include a second test database."}

    def role(name):
        call(url + "/members", {"login": h.USER, "role": name})

    assert call(env)["request"] is None and call(env)["request_revision"] == 0
    assert call("machines")["requests"] == []
    call(env, remote=h.USER, status=403)
    call(edit, request, remote=h.USER, status=403)
    role("admin")
    call(alt, remote=h.USER, status=404)
    call(alt + "/request", request, remote=h.USER, status=404)
    for invalid in ({"kind": "local"}, {"platform": "unknown"}, {"kind": "production"},
                    {"packs": ["macos"]}, {"platform": "windows", "packs": ["revit"]},
                    {"note": "x"*301}, {"note": "multi\nline"}, {"packs": ["invented"]}):
        call(edit, {**request, **invalid}, remote=h.USER, status=400)
    call(edit, {**request, "activate": True}, remote=h.USER, status=422, raw=True)
    assert call(edit, request, remote=h.USER)["ok"]
    first = call(env, remote=h.USER)["request"]
    assert first["revision"] == 1 and first["status"] == "pending" and first["note"] == request["note"]
    assert call("machines", remote=h.OWNER)["requests"] == [{**first, "matches": []}]
    assert h.USER not in json.dumps(first) and "matches" not in first
    assert request["note"] not in json.dumps(call("state", remote=h.USER))
    assert call(alt)["request"] is None and call(alt)["request_revision"] == 0
    call(alt + "/request", {**request, "note": "Second project only"})
    assert {r["project_id"] for r in call("machines")["requests"]} == {pid, other}
    assert "Second project only" not in json.dumps(call(env, remote=h.USER))
    call(alt + "/request", {"action": "cancel", "revision": 1})
    call("machines", remote=h.USER, status=403)
    blocked = {"action": "block", "revision": 1, "note": "Awaiting more memory."}
    call(edit, blocked, remote=h.USER, status=403)
    call(edit, {**blocked, "note": "  "}, status=400)
    call(edit, request, remote=h.USER, status=409)
    role("user")
    assert not call("machines")["requests"] and call(env)["request"] is None
    assert call(env)["request_revision"] == 2
    call(edit, blocked, status=409)
    call(env, remote=h.USER, status=403)
    assert request["note"] not in json.dumps(call("state", remote=h.USER))
    role("admin")
    print("✓ Private request, role boundaries, valid add-ons and automatic cancellation on demotion", flush=True)

    cli("env", "request", pid, "--revision", "2", "--kind", "tailscale", "--platform", "windows",
        "--pack", "windows", "--pack", "revit", "--note", "Review the Revit add-in")
    current = cli("machine", "list")["requests"][0]
    assert current["packs"] == ["revit", "windows"] and current["revision"] == 3
    assert current["matches"] == [] and current["kind"] == "tailscale"
    role("user")
    call(env, remote=h.USER, status=403)
    assert current["note"] not in json.dumps(call("state", remote=h.USER))
    assert call("machines")["requests"] == [current]
    role("admin")
    answer = "Connect a Windows dev device with Revit first."
    cli("machine", "block", pid, "--request-revision", "3", "--note", answer)
    last = call(env, remote=h.USER)["request"]
    assert last["status"] == "blocked" and last["answer"] == answer and last["answered_at"]
    assert last["machine_id"] is None and not call("machines")["requests"]
    h.stop()
    h.launch()
    assert call(env, remote=h.USER)["request"] == last
    call(edit, {**blocked, "revision": 3}, status=409)
    call(edit, {**request, "revision": 4}, remote=h.USER)
    current = cli("env", "list", pid)["request"]
    assert current["status"] == "pending" and not current["answer"] and current["answered_at"] is None
    cli("env", "cancel-request", pid, "--revision", "5")
    assert call(env)["request"] is None and call(env)["request_revision"] == 6
    call(edit, {**request, "revision": 4}, remote=h.USER, status=409)
    call(edit, {**request, "revision": 6}, remote=h.USER)
    changed = {**request, "revision": 7, "packs": ["linux", "postgres", "linux"]}
    call(edit, changed, remote=h.USER)
    call(edit, {"action": "cancel", "revision": 7}, remote=h.USER, status=409)
    assert call(env)["request"]["packs"] == ["linux", "postgres"]
    role("remove")
    call(env, remote=h.USER, status=403)
    role("admin")
    invite = call("state", remote=h.USER)["invitations"][0]
    call("invitations/" + invite["id"], {"action": "join"}, remote=h.USER)
    assert call(env)["request"] is None and call(env)["request_revision"] == 9
    call(edit, {**blocked, "revision": 8}, status=409)
    # DevOps may answer an open request by itself. Nothing else starts a turn or a chat.
    own = "SELECT q.run_id FROM ops_requests q WHERE q.started_by IS NOT NULL"
    assert sql(f"SELECT count(*) FROM runs WHERE id NOT IN ({own})") == "0"
    assert sql(f"SELECT count(*) FROM conversations WHERE id NOT IN (SELECT conversation_id FROM runs WHERE id IN ({own}))") == "0"
    print("✓ Typed CLI, blocked answer, new request, cancellation, stale changes and removal across rejoin", flush=True)

    def register(name, address, platform="linux", runner=""):
        return cli("env", "register", other, "--name", name, "--address", address,
                   "--platform", platform, "--runner", runner)["id"]

    vm = register("Shared dev", "linux-dev")
    win = register("Windows dev", "win-dev", "windows")
    # A request's kind only describes what is asked for; it matches on platform.
    device = register("Network device", "devbox", "macos")
    call(edit, {**changed, "revision": 9}, remote=h.USER)
    offer = {"action": "offer", "revision": 10, "id": vm, "machine_revision": 1, "pause_revision": 1}

    def candidate(missing, recommended=False):
        fleet = call("machines")
        assert fleet["requests"][0]["matches"] == [
            {"id": vm, "missing": missing, "recommended": recommended}
        ], fleet["requests"]
        assert not any(word in json.dumps(fleet) for word in
                       ("private-", "calculator.py", h.USER, h.OWNER, project["path"]))
        return next(m for m in fleet["machines"] if m["id"] == vm)

    assert candidate(None)["checked_at"] is None
    call(env + "/" + vm + "/check", {}, remote=h.USER, status=404)
    call(edit, offer, remote=h.USER, status=403)
    for wrong in (win, device, project["machine_id"]):
        call(edit, {**offer, "id": wrong}, status=409)
    call(edit, {**offer, "packs": []}, status=422, raw=True)
    cli("machine", "edit", vm, "--revision", "1", "--name", "Shared Linux", "--runner", "runner-fixture")
    call(edit, offer, status=409)
    offer["machine_revision"] = 2
    assert candidate(None)["revision"] == 2

    # Pairing alone does not establish a live identity.
    config = h.state / "dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)
    subprocess.run(["scripts/subfloor-dev-runner", "--pair", vm], check=True,
                   env={"PATH": os.environ["PATH"], "HOME": str(h.state / "dev-home")})
    missing = cli("machine", "check", vm)["observation"]
    assert not missing["runner"] and "identity" in missing["detail"], missing

    # Exercise recommendations from a saved pre-pool observation. A live
    # shared guest is never a candidate for a private environment offer.
    historical = json.dumps({"available": True, "runner": True, "tools": ["linux"]})
    sql(f"UPDATE dev_machines SET observation='{historical}',checked_at=now() WHERE id='{vm}'")
    checked = candidate(["postgres"])["checked_at"]
    sql(f"UPDATE dev_machines SET observation=observation-'tools' WHERE id='{vm}'")
    assert candidate(None)["checked_at"] == checked
    sql(f"UPDATE dev_machines SET observation='{historical}',checked_at=now()-interval '6 minutes' WHERE id='{vm}'")
    assert candidate(None)["checked_at"] != checked
    call(edit, {**request, "revision": 10}, remote=h.USER)
    call(edit, offer, status=409)
    offer["revision"] = 11
    sql(f"UPDATE dev_machines SET checked_at=now() WHERE id='{vm}'")
    assert candidate([], True)["selected"] == 0
    cli("machine", "pause", vm, "--revision", "2", "--pause-revision", "1")
    assert candidate([])["paused"]
    call(edit, offer, status=409)
    cli("machine", "resume", vm, "--revision", "2", "--pause-revision", "2")
    call(edit, offer, status=409)
    offer["pause_revision"] = 3
    assert not candidate([], True)["paused"]
    print("✓ Matching OS, explicit checks, missing tools, expired observations and stale connections or pauses", flush=True)

    # Keep a verified local receipt, a fixture build in progress on Local,
    # and accepted work on the other project's already selected machine.
    previous = h.wait_for(cli("run", pid, "build", "Verify private-local"), "verified")
    held = cli("run", pid, "build", "Long running private-work")
    h.await_input(held)
    cli("env", "configure", other, vm, "--revision", "1", "--verify", "echo private-other",
        "--live-drive", "echo private-drive", "--pack", "linux", "--activate")
    assert candidate([], True)["selected"] == 1
    # A pending follow-up alone prevents a recommendation, even before
    # the follow-up enters the queue. The held fixture keeps the queue still.
    sql(f"""WITH chat AS (
                INSERT INTO conversations(project_id,owner_login,role,title)
                VALUES ('{other}','local','DEV','private-follow-up') RETURNING id),
            source AS (
                INSERT INTO runs(conversation_id,kind,prompt,answer,dev,verify,machine_id,
                    environment_revision,status,job_follow_up,job_wake)
                SELECT chat.id,'build','private-prompt','done',p.dev,p.verify,p.machine_id,
                       p.environment_revision,'verified',true,'pending'
                FROM chat,projects p WHERE p.id='{other}' RETURNING id)
            INSERT INTO background_jobs(project_id,owner_login,source_run,request_key,label,tree,
                                        timeout_seconds,state,finished_at)
            SELECT '{other}','local',id,gen_random_uuid(),'private-job','',5,'succeeded',now() FROM source""")
    assert candidate([])["follow_ups"] == 1
    sql("UPDATE runs SET job_wake='skipped' WHERE job_wake='pending'")
    # A turn already holds the other project's only seat, so its next
    # build stays queued behind it while other projects' turns run.
    sql(f"""WITH chat AS (
                INSERT INTO conversations(project_id,owner_login,role,title)
                VALUES ('{other}','local','DEV','private-title') RETURNING id)
            INSERT INTO runs(conversation_id,kind,prompt,dev,verify,machine_id,environment_revision,status,lane)
            SELECT chat.id,'build','private-prompt',p.dev,p.verify,p.machine_id,p.environment_revision,'running',1
            FROM chat,projects p WHERE p.id='{other}'""")
    queued = cli("run", other, "build", "private-queued")
    until(lambda: sql(f"SELECT status||' '||held FROM runs WHERE id='{queued['id']}'"),
          lambda state: state == "queued Waiting for DEV's current turn")
    busy = candidate([])
    assert busy["queued"] == 1 and busy["in_flight"] == 1 and busy["projects"][0]["id"] == other
    before = call(env, remote=h.USER)
    alternate = call(alt)
    assert len(before["environments"]) == 1 and before["environments"][0]["active"]
    assert other not in json.dumps(before) and "matches" not in before["request"]

    def unchanged():
        return sql("""SELECT (SELECT jsonb_agg(p ORDER BY id) FROM projects p),
                         (SELECT jsonb_agg(r ORDER BY id) FROM runs r),
                         (SELECT jsonb_agg(c ORDER BY id) FROM conversations c),
                         (SELECT count(*) FROM background_jobs), (SELECT count(*) FROM model_usage)""")

    # The long turn has said its first words: nothing else moves in it.
    until(lambda: sql("SELECT live_message FROM runs WHERE prompt='Long running private-work'"), bool)
    preserved = unchanged()
    answer = "Configure the project check and test it before switching."
    cli("machine", "offer", pid, vm, "--request-revision", "11", "--revision", "2",
        "--pause-revision", "3", "--note", answer)
    call(edit, {**offer, "note": answer}, status=409)
    call(edit, {**blocked, "revision": 11}, status=409)
    after = call(env, remote=h.USER)
    receipt = after["request"]
    assert receipt["status"] == "offered" and receipt["machine_id"] == vm
    assert receipt["revision"] == 12 and receipt["answer"] == answer and receipt["answered_at"]
    local, offered = after["environments"]
    assert local == before["environments"][0]
    assert offered["id"] == vm and not offered["active"] and not offered["verify"]
    assert offered["live_drive"] == "" and offered["packs"] == receipt["packs"] == ["linux"]
    assert call(alt) == alternate and not call("machines")["requests"]
    assert unchanged() == preserved
    assert not any(word in json.dumps(after) for word in
                   ("private-", "runner-fixture", other, "in_flight", "queued", "follow_ups"))
    assert not any(word in json.dumps(call("state")) for word in (answer, request["note"], "request_revision"))
    print("✓ Busy shared machine offered once, accepted work, active settings, usage and other project preserved", flush=True)

    call(f"runs/{queued['id']}/cancel", {})
    call(f"runs/{held['id']}/steer", h.update("finish now"))
    assert h.wait_for(held, "verified")["machine_id"] == project["machine_id"]
    check = h.CHECK + "\necho offered-runner"
    config = {"action": "configure", "id": vm, "revision": 1, "packs": ["linux"],
              "verify": check, "activate": False}
    call(env, config, remote=h.USER)
    assert call(env + "/" + vm + "/check", {}, remote=h.USER)["observation"] == missing
    assert call(env)["environments"][0]["id"] == project["machine_id"]
    call(env, {**config, "activate": True, "revision": 2}, remote=h.USER)
    assert testbox.designate(h, "linux-dev") == vm
    observed = call(env + "/" + vm + "/check", {}, remote=h.USER)["observation"]
    assert observed["runner"] and "linux" in observed["tools"], observed
    later = h.wait_for(cli("run", pid, "build", "Verify offered target"), "verified")
    assert later["machine_id"] == vm and "offered-runner" in later["verification"]
    assert later["environment_revision"] > previous["environment_revision"]
    assert previous["machine_id"] == project["machine_id"] and previous["verify"] == h.CHECK
    assert h.wait_for(previous, "verified") == previous
    other_target = call(alt)["environments"][0]
    assert other_target["id"] == vm and other_target["active"] and other_target["verify"] == "echo private-other"
    call(edit, {**request, "revision": 12}, remote=h.USER)
    assert call("machines")["requests"][0]["matches"] == []
    call(edit, {**offer, "revision": 13}, status=409)
    assert call(env)["environments"][0]["verify"] == check
    print("✓ Configure, check and switch under project admin authority, future dev target and original verification receipt", flush=True)

    # A committed demotion must invalidate the offer even when the owner
    # already submitted it. Hold the same project lock as the roster handler.
    windows = {**request, "revision": 13, "platform": "windows", "packs": ["windows", "revit"]}
    call(edit, windows, remote=h.USER)
    grant = {"action": "offer", "revision": 14, "id": win, "machine_revision": 1, "pause_revision": 1}
    pg = {**h.env, "PGHOST": str(h.state / "pg"), "PGDATABASE": "postgres"}
    with ThreadPoolExecutor(1) as pool, subprocess.Popen(
            ["psql", "-XqAt", "-v", "ON_ERROR_STOP=1"], env=pg, text=True,
            stdin=subprocess.PIPE, stdout=subprocess.PIPE) as lock:
        print(f"BEGIN; SELECT id FROM projects WHERE id='{pid}' FOR UPDATE;", file=lock.stdin, flush=True)
        assert lock.stdout.readline().strip() == pid
        pending = pool.submit(call, edit, grant, status=409)
        until(lambda: sql("""SELECT count(*) FROM pg_stat_activity WHERE wait_event_type='Lock'
                            AND query LIKE '%FOR UPDATE OF p,m%'"""), lambda count: count == "1", timeout=2)
        print(f"UPDATE members SET role='user' WHERE project_id='{pid}' AND login='{h.USER}'; COMMIT;",
              file=lock.stdin, flush=True)
        pending.result()
    assert call(env)["request"] is None and len(call(env)["environments"]) == 2
    role("admin")
    call(edit, {**windows, "revision": 15}, remote=h.USER)
    assert not call("machines")["requests"][0]["matches"][0]["recommended"]
    call(edit, {**grant, "revision": 16, "note": "Pair the runner and install Revit."}, remote=h.OWNER)
    pending_setup = next(e for e in call(env, remote=h.USER)["environments"] if e["id"] == win)
    assert not pending_setup["active"] and not pending_setup["has_runner"] and not pending_setup["verify"]
    assert pending_setup["packs"] == ["revit", "windows"]
    for project_id in (pid, other):
        cli("env", "detach", project_id, win, "--revision", "1")
    cli("machine", "forget", win, "--revision", "1")
    assert call(env)["request"]["machine_id"] == win and not call("machines")["requests"]
    call(edit, {**grant, "revision": 16}, status=409)
    print("✓ Concurrent revocation, setup still needed, requirements retained and past answer after detachment", flush=True)
