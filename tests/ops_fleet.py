"""DevOps runs the server: test boxes on the fake tailnet and hypervisor, an
audit, work across two projects and a bounded repository read. Fake harness
and fake hypervisor only."""
import json
import re
from pathlib import Path
import subprocess
import time
import uuid

import ops_admin
import ops_onboard
import testbox

# A scripted lead in the disposable Codex copy. Each plan is a list of steps:
# an operation (handles written as "@label" for a dev target, "#name" for a
# tailnet device, "$name" for a project) or the final prose. It reads only
# what the host gives it: the receipts so far and the current picture.
PLANNER = r'''
plans = Path(__file__).with_name("fleet-plans.json")
if plans.exists() and request in json.loads(plans.read_text()):
    plan = json.loads(plans.read_text())[request]
    calls = Path(__file__).with_name("fleet-calls.jsonl")
    done = sum(1 for line in calls.read_text().splitlines() if json.loads(line)["request"] == request) if calls.exists() else 0
    handle = re.findall(r'(?:"version":1,"turn":"|Setup turn handle: )([a-f0-9-]+)', prompt)[-1]
    inventory = json.loads(prompt.rsplit("Current inventory\n", 1)[1].splitlines()[0])
    server = inventory.get("server", {})
    projects = {p["name"]: p["project"] for p in server.get("projects", [])}
    names = {v: k for k, v in projects.items()}
    def resolve(value):
        if not isinstance(value, str):
            return value
        if value.startswith("@"):
            return next((t["target"] for t in inventory["targets"] if value[1:] in (t["label"], t.get("name"))), "m99")
        if value.startswith("#"):
            return next((d["device"] for d in server.get("devices", []) if d["name"] == value[1:]), "d99")
        if value.startswith("$"):
            return projects.get(value[1:], "p99")
        return value
    if plan.get("hold") and done == 0:
        release = Path(__file__).with_name("fleet-release")
        release.with_name("fleet-held").touch()
        while not release.exists():
            time.sleep(.025)
    if plan.get("kind") == "blocked":
        lines = []
        for w in server.get("work", []):
            why = w.get("question") or w.get("reason") or w["status"]
            lines.append(f"- {names.get(w['project'], 'a project')} {w['role']}: {w['status']}, {why}"
                         + (f" (waiting on {w['waiting_on']})" if w.get("waiting_on") else ""))
        for p in server.get("projects", []):
            if p.get("open_flags"):
                lines.append(f"- {p['name']}: {p['open_flags']} open flag(s): " + "; ".join(p["flag_titles"]))
        answer = "Blocked or waiting:\n" + "\n".join(lines)
    elif plan.get("kind") == "cancel":
        if done == 0:
            answer = json.dumps(dict(version=1, turn=handle, operation={"action": "audit", "parts": ["work"]}))
        elif done == 1:
            queued = next(w["work"] for w in server["work"]
                          if w["project"] == projects[plan["project"]] and w["status"] == "queued")
            answer = json.dumps(dict(version=1, turn=handle, operation={"action": "cancel_work", "work": queued}))
        else:
            answer = "Cancelled the queued work in " + plan["project"] + "."
    else:
        step = plan["steps"][min(done, len(plan["steps"]) - 1)]
        if isinstance(step, dict):
            answer = json.dumps(dict(version=1, turn=handle, operation={k: resolve(v) for k, v in step.items()}))
        else:
            answer = fixture_questions.put(step, prompt, can_ask, machine_call)
    with calls.open("a") as out:
        print(json.dumps(dict(request=request, prompt=prompt, answer=answer)), file=out)
    emit("item/completed", item={"type":"agentMessage","phase":"final_answer","text":answer})
    emit("turn/completed", turn={"id":turn,"status":"completed"})
    sys.exit(0)
'''


def install(h):
    testbox.install(h)
    ops_admin.provider(h)
    fake = Path(h.env["SF_CODEX"])
    ops_admin.private_copy(fake, fake, 'answers = Path(os.environ["CODEX_HOME"]) / "ops-answers.json"', PLANNER)


def exercise(h, root):
    api, sql = h.request, h.sql
    home = h.fixture_home.parent
    repos = home / "Repos"
    calls_file = h.fixture_home / "fleet-calls.jsonl"
    plans = {}

    def calls(request=None):
        if not calls_file.exists():
            return []
        rows = [json.loads(s) for s in calls_file.read_text().splitlines()]
        return [r for r in rows if request is None or r["request"] == request]

    def picture(call):
        return json.loads(call["prompt"].rsplit("Current inventory\n", 1)[1].splitlines()[0])

    def plan(request, steps=None, **kind):
        plans[request] = {"steps": steps or [], **kind}
        (h.fixture_home / "fleet-plans.json").write_text(json.dumps(plans))

    def wait(run, expected):
        for _ in range(3000):
            turns = api("ops?conversation_id=" + run["conversation_id"])["turns"]
            row = next(t for t in turns if t["id"] == run["id"])
            if row["status"] not in ("queued", "running"):
                assert expected is None or row["status"] == expected, row
                return row
            time.sleep(.04)
        raise AssertionError(row)

    def ask(request, expected="complete"):
        return wait(api("ops/runs", {"prompt": request, "request_id": str(uuid.uuid4())}), expected)

    def operations(request):
        return [json.loads(c["answer"])["operation"]["action"] for c in calls(request)
                if c["answer"].startswith("{")]

    # --- Test boxes: one request takes a tailnet device to a checked, reset
    # snapshot test box. Every name comes from the host's lists.
    machine = testbox.discovered(h, testbox.VMBOX)
    rolling = testbox.discovered(h, testbox.BOX)
    goal = "Make box2 a test box from testbox1's clean snapshot, check it and reset it"
    plan(goal, [
        {"action": "list_vms"},
        {"action": "adopt_box", "target": "@box2", "vm": testbox.DOMAIN, "snapshot": "clean"},
        {"action": "test_box", "target": "@box2", "do": "start"},
        {"action": "test_box", "target": "@box2", "do": "check"},
        {"action": "test_box", "target": "@box2", "do": "reset"},
        "box2 is a snapshot test box on testbox1: it started and answered, the check found no saved "
        "credentials, and it is back on its Fresh image with the VM off.",
    ])
    first = ask(goal)
    answer = first["answer"]
    print("--- Test box transcript ---\nOwner: " + goal + "\nDevOps:\n" + answer + "\n---", flush=True)
    assert operations(goal) == ["list_vms", "adopt_box", "test_box", "test_box", "test_box"]
    assert "This server has 2 VMs." in answer and "- other-vm (running): no snapshot a box can adopt" in answer
    assert f"- {testbox.DOMAIN} (off): snapshots a box can adopt: clean, with-creds" in answer, answer
    assert '"box2" is now a snapshot test box on VM testbox1.' in answer
    assert "\"box2\"'s VM started and answers." in answer
    assert '"box2": Tagged tag:sf-test, online, answers as its account.' in answer and "no saved credentials" in answer
    assert 'Reset "box2" to its Fresh image. The VM is off and the box is idle.' in answer
    assert answer.endswith("back on its Fresh image with the VM off.")
    assert sql(f"SELECT reset||':'||state||':'||coalesce(power,'') FROM test_boxes WHERE machine_id='{machine}'") \
        == "snapshots:idle:off"
    log = (h.state.parent / "testbox" / "libvirt" / "calls.log").read_text()
    assert "snapshot-revert" in log and "sf-fresh-1" in log
    last = picture(calls(goal)[-1])["server"]
    assert len(last["test_boxes"]) == 2
    shown, = [b for b in last["test_boxes"] if b["mode"] == "snapshots"]
    assert shown["mode"] == "snapshots" and shown["state"] == "idle" and shown["power"] == "off", shown
    devices = {d["name"]: d for d in last["devices"]}
    assert devices["box2"]["registered"] and devices["prodbox"]["role"] == "production", devices
    assert "address" not in json.dumps(last["devices"]) and testbox.VMBOX not in calls(goal)[-1]["prompt"]
    print("✓ No registration needed: DevOps lists VMs, adopts testbox1's clean snapshot, starts, checks and resets it",
          flush=True)

    # Move the box after the host has the second operation, just before
    # reset takes its claim. Count host attempts separately from model calls.
    for changes in (1, 2):
        retry = f"List VMs and reset box2 while the inventory moves {changes} time(s)"
        plan(retry, [{"action": "list_vms"}, {"action": "test_box", "target": "@box2", "do": "reset"},
                     "Reset done."])
        sql(f"""CREATE SEQUENCE reset_attempts;
                CREATE FUNCTION move_box() RETURNS trigger LANGUAGE plpgsql AS $$
                BEGIN
                    IF nextval('reset_attempts') <= {changes} THEN
                        UPDATE test_boxes SET revision=revision+1 WHERE machine_id='{machine}';
                    END IF;
                    RETURN NEW;
                END $$;
                CREATE TRIGGER move_box AFTER UPDATE OF progress ON runs
                    FOR EACH ROW WHEN (NEW.progress='Working on "box2"') EXECUTE FUNCTION move_box()""")
        before = sql("SELECT count(*) FROM box_events WHERE kind='owner_reset'")
        result = ask(retry, "complete" if changes == 1 else "blocked")
        assert operations(retry) == ["list_vms", "test_box"]
        assert sql("SELECT last_value FROM reset_attempts") == "2"
        sql("DROP TRIGGER move_box ON runs; DROP FUNCTION move_box(); DROP SEQUENCE reset_attempts")
        after = sql("SELECT count(*) FROM box_events WHERE kind='owner_reset'")
        assert int(after) - int(before) == (changes == 1)
        assert "This server has 2 VMs." in result["answer"]
        assert result["answer"].endswith("Reset done." if changes == 1 else
                                         "The test box changed. Refresh the server inventory."), result["answer"]
    print("✓ One stale reset runs once in the same turn; two refusals stop without resetting", flush=True)

    # --- Refusals: production, names the host did not list, a box that isn't one.
    refusals = {
        "Add the production box": ([{"action": "add_device", "device": "#prodbox"}],
                                   "Production devices stay outside Subfloor."),
        "Check a machine that isn't listed": ([{"action": "test_box", "target": "m99", "do": "check"}],
                                              "Choose a target from the current server picture."),
        "Add a device that isn't listed": ([{"action": "add_device", "device": "d99"}],
                                           "Choose a device from the current server picture."),
    }
    for request, (steps, error) in refusals.items():
        plan(request, steps + ["unreachable"])
        refused = ask(request, "blocked")
        assert refused["answer"].endswith(error), (request, refused["answer"])
    for request, step, error in [
        ("Reset box1", {"action": "test_box", "target": "@box1", "do": "reset"},
         'A rolling box has no VM the server runs. Check it, accept it or release it instead.'),
        ("Adopt a VM that isn't listed", {"action": "adopt_box", "target": "@box1", "vm": "made-up",
                                          "snapshot": "clean"}, None),
    ]:
        plan(request, [step, "unreachable"])
        refused = ask(request, "blocked")
        assert error is None or refused["answer"].endswith(error), refused["answer"]
        if error is None:
            assert refused["answer"].endswith(("Pick a VM from the list.", "Pick a snapshot from the list.")), \
                refused["answer"]
    assert sql("SELECT count(*) FROM test_boxes") == "2"
    # ADM needs the harness marker from the start. Keep the two-commit history checked below.
    alpha = ops_onboard.repository(repos / "alpha")
    (alpha / ".test-repository").write_text("Subfloor integration test")
    ops_onboard.git(alpha, "add", ".test-repository")
    ops_onboard.git(alpha, "commit", "-q", "--amend", "--no-edit")
    pid = api("projects", {"name": "alpha", "path": str(alpha), "verify": h.CHECK})["id"]
    # Save another field after ADM saw the settings but before its proposal.
    check = "Change the Local verification check"
    plan(check, [{"action": "setup", "target": "local", "verify": "test -f README.md"}, "Checked."], hold=True)
    run = api(f"projects/{pid}/runs", dict(role="ADM", kind="ask", prompt=check, setup=True,
              selection={"provider": "codex", "workload": "question"}, request_id=str(uuid.uuid4())))
    held, release = (h.fixture_home / name for name in ("fleet-held", "fleet-release"))
    for _ in range(500):
        if held.exists():
            break
        time.sleep(.025)
    assert held.exists()
    held.unlink()
    sql(f"""UPDATE project_environments SET revision=revision+1, live_drive='test -s README.md'
            WHERE project_id='{pid}';
            UPDATE projects SET environment_revision=environment_revision+1, live_drive='test -s README.md'
            WHERE id='{pid}'""")
    release.touch()
    checked = h.wait_for(run, "complete", pid)
    release.unlink()
    assert "Saved the tested configuration" in checked["answer"], checked["answer"]
    assert sql(f"SELECT live_drive FROM projects WHERE id='{pid}'") == "test -s README.md"
    assert operations(check) == ["setup"]
    print("✓ ADM tests and saves its setup on top of the intervening edit", flush=True)

    # A production device registered by hand is never made a test box.
    api(f"projects/{pid}/environments", {"action": "register", "machine": {
        "name": "Release box", "kind": "tailscale", "address": testbox.PROD, "platform": "linux"}})
    plan("Make the release box a test box", [{"action": "register_box", "target": "@Release box"}, "unreachable"])
    refused = ask("Make the release box a test box", "blocked")
    assert refused["answer"].endswith("Production devices cannot be test boxes."), refused["answer"]
    plan("Restart the release box", [{"action": "test_box", "target": "@Release box", "do": "restart"}, "x"])
    refused = ask("Restart the release box", "blocked")
    assert refused["answer"].endswith('"Release box" is not a shared test box.')
    assert sql("SELECT count(*) FROM test_boxes") == "2"
    for request, step, error in [
        ("Forget box2", {"action": "forget_machine", "target": "@box2"}, "A shared test box cannot be forgotten."),
        ("Forget the release box", {"action": "forget_machine", "target": "@Release box"},
         "Detach every project before forgetting this machine."),
    ]:
        plan(request, [step, "unreachable"])
        assert ask(request, "blocked")["answer"].endswith(error)
    env = f"projects/{pid}/environments"
    assert {m["id"] for m in api(env)["boxes"]} == {rolling, machine}
    for id in (rolling, machine):
        assert "Test boxes are shared" in api(env, {"action": "attach", "id": id}, status=409)["error"]
    api(env, {"action": "register", "machine": {
        "name": "Alias", "kind": "tailscale", "address": "box1", "platform": "linux"}}, status=409)
    assert not sql("SELECT 1 FROM project_environments e JOIN pooled_machines b ON b.id=e.machine_id")

    # An unrelated private device can still be detached and forgotten.
    spare = api(env, {"action": "register", "machine": {
        "name": "Private", "kind": "tailscale", "address": "private", "platform": "linux"}})["id"]
    api(env, {"action": "detach", "id": spare, "revision": 1})
    tidy = "Rename Private to Spare box, then forget it"
    plan(tidy, [{"action": "rename_machine", "target": "@Private", "name": "Spare box"},
                {"action": "forget_machine", "target": "@Spare box"}, "Renamed and forgot Private."])
    answer = ask(tidy)["answer"]
    assert 'Renamed "Private" to "Spare box".' in answer, answer
    assert 'Forgot the machine "Spare box". The device itself is unchanged.' in answer, answer
    assert sql("SELECT count(*) FROM dev_machines WHERE name IN ('Private','Spare box')") == "0"
    assert "made-up" not in (h.state.parent / "testbox" / "libvirt" / "calls.log").read_text()
    print("✓ Production devices, unlisted targets, devices and VMs, and non-boxes are refused before any effect; "
          "rename and forget follow the owner's checks",
          flush=True)

    # --- Two projects with work stopped or waiting, and a flag.
    ops_onboard.git(alpha, "commit", "-q", "--allow-empty", "-m", "Add the parser")
    (alpha / "README.md").write_text("# alpha\n\nchanged\n")
    (alpha / "scratch.txt").write_text("untracked\n")
    beta = api("projects", {"name": "beta", "path": str(ops_onboard.repository(repos / "beta")),
                            "verify": h.CHECK})["id"]

    def turn(project, prompt):
        # The fake lead answers nothing outside DevOps; the host's words are set below.
        run = api(f"projects/{project}/runs", {"kind": "ask", "prompt": prompt})
        for _ in range(500):
            if sql(f"SELECT status FROM runs WHERE id='{run['id']}'") not in ("queued", "running"):
                return run["id"]
            time.sleep(.04)
        raise AssertionError(run)
    stopped = turn(pid, "Summarize the parser")
    asking = turn(beta, "Plan the import")
    sql(f"UPDATE runs SET status='blocked',progress='The verify check failed: make test exited 2' WHERE id='{stopped}'")
    sql(f"UPDATE runs SET status='blocked',question='Which database should the import use?' WHERE id='{asking}'")
    sql(f"INSERT INTO flags(project_id,title,body) VALUES ('{pid}','Parser drops trailing commas','Seen in CI.')")
    plan("What is blocked and why?", kind="blocked")
    blocked = ask("What is blocked and why?")
    print("--- Blocked transcript ---\n" + blocked["answer"] + "\n---", flush=True)
    assert "- alpha DEV: blocked, The verify check failed: make test exited 2 (waiting on you)" in blocked["answer"], blocked["answer"]
    assert "- beta DEV: blocked, Which database should the import use? (waiting on you)" in blocked["answer"]
    assert "- alpha: 1 open flag(s): Parser drops trailing commas" in blocked["answer"]
    print("✓ One answer over two projects: blocked work with the host's reason, a question waiting on you, flags",
          flush=True)

    # --- Cancel another project's queued work from DevOps.
    plan("Cancel the queued beta work", kind="cancel", project="beta", hold=True)
    run = api("ops/runs", {"prompt": "Cancel the queued beta work", "request_id": str(uuid.uuid4())})
    for _ in range(500):
        if any(t["status"] == "running" for t in api("ops?conversation_id=" + run["conversation_id"])["turns"]
               if t["id"] == run["id"]):
            break
        time.sleep(.04)
    # Several turns run at once: a cap of one keeps beta's turn queued behind DevOps.
    api("server/turns", {"turns": 1})
    queued = api(f"projects/{beta}/runs", {"kind": "ask", "prompt": "Queued behind DevOps"})
    for _ in range(100):
        if sql(f"SELECT held FROM runs WHERE id='{queued['id']}'") == "Waiting for a free turn":
            break
        time.sleep(.05)
    (h.fixture_home / "fleet-release").touch()
    done = wait(run, "complete")
    api("server/turns", {"turns": None})
    assert "Work that is stuck or waiting on a person" in done["answer"]
    assert 'Cancelled w' in done["answer"] and 'in "beta". Running work stops at its next safe point.' in done["answer"]
    assert sql(f"SELECT status FROM runs WHERE id='{queued['id']}'") == "cancelled"
    assert sql(f"SELECT status FROM runs WHERE id='{stopped}'") == "blocked"
    print("✓ DevOps cancels the owner's queued work in another project by the handle the host listed", flush=True)

    # --- Audit: key names and ages, never a value, anywhere.
    secret = "-".join(["sfx", "planted", uuid.uuid4().hex])
    api("vault/entries", {"name": "DEPLOY_TOKEN", "kind": "custom", "value": secret})
    sql("UPDATE vault_entries SET created_at=now()-interval '120 days',rotated_at=NULL WHERE name='DEPLOY_TOKEN'")
    sql("INSERT INTO machine_commands(machine,project_id,login,role,command,state,exit_code,started_at,finished_at) "
        "SELECT 'box2',id,'local','DEV',E'make\n  all','exited',2,now()-interval '3 hours',now() FROM projects WHERE name='alpha'")
    plan("Audit the server", [{"action": "audit"}, "Audit done: DEPLOY_TOKEN is 120 days old; rotate it in Settings."])
    audit = ask("Audit the server")
    print("--- Audit transcript ---\nOwner: Audit the server\nDevOps:\n" + audit["answer"] + "\n---", flush=True)
    receipt = audit["answer"]
    titles = [line for line in receipt.splitlines()[1:] if line and not line.startswith("- ")]
    assert titles[:6] == ["Access", "Vault keys (names and ages only)",
                          "Machines (the server does not record when a runner was paired)", "Updates", "Disk",
                          "Work that is stuck or waiting on a person"], titles
    assert '"DEPLOY_TOKEN" (custom, global): 120 days since set or rotated, over 90 days, never used' in receipt, receipt
    assert 'p1 "alpha": you (' in receipt and "Worktree sizes" not in receipt
    assert re.search(r'- m\d "box2" \(tailscale, linux\): snapshots test box, idle, census today, shared test pool, 0 selected for dev',
                     receipt), receipt
    assert '- 3 h ago "local" (DEV, "alpha") ran "make all" on "box2": exit 2' in receipt, receipt
    assert '"The verify check failed: make test exited 2"' in receipt
    seen = [json.dumps(api("ops?conversation_id=" + audit["conversation_id"])), calls_file.read_text(),
            sql("SELECT coalesce(string_agg(coalesce(answer,'')||coalesce(progress,''),''),'') FROM runs")]
    assert all(secret not in text for text in seen)
    leaks = subprocess.run(["grep", "-rlaF", "--", secret, str(h.state)], capture_output=True, text=True)
    assert leaks.returncode == 1 and not leaks.stdout, leaks.stdout
    print("✓ The audit lists key names, scope and age with no value; the value is in no prompt, receipt or state file",
          flush=True)

    # --- One bounded repository read, and its path rules.
    plan("Show alpha's repository", [{"action": "read_repo", "project": "$alpha"}, "That is alpha's repository."])
    repo = ask("Show alpha's repository")["answer"]
    print("--- Repository read ---\n" + repo + "\n---", flush=True)
    assert repo.startswith('Repository of "alpha" at ~/Repos/alpha: on main, no upstream, '
                           "1 changed file, 1 untracked file and 0 conflicts.\nRecent commits:\n- "), repo
    assert ": Add the parser\n- " in repo and repo.count("\n- ") == 2 and "changed\n" not in repo
    gamma = api("projects", {"name": "gamma", "path": str(ops_onboard.repository(repos / "gamma")),
                             "verify": h.CHECK})["id"]
    subprocess.run(["rm", "-rf", str(repos / "gamma")], check=True)
    (repos / "gamma").symlink_to("/usr/share")
    plan("Show gamma's repository", [{"action": "read_repo", "project": "$gamma"}, "unreachable"])
    refused = ask("Show gamma's repository", "blocked")["answer"]
    assert refused.endswith("Choose a folder in the server account's home, outside hidden folders, "
                            "Subfloor's state and credential stores."), refused
    sql(f"UPDATE projects SET path='{h.state}' WHERE id='{gamma}'")
    plan("Show gamma's repository again", [{"action": "read_repo", "project": "$gamma"}, "unreachable"])
    refused = ask("Show gamma's repository again", "blocked")["answer"]
    assert refused.endswith("credential stores."), refused
    print("✓ The repository read names branch, changes and recent subjects; links out and state are refused",
          flush=True)

    # --- Updates: a check from a server that can't reach releases says so.
    plan("Check for a server update", [{"action": "server_update", "do": "check"}, "Checked."])
    checked = ask("Check for a server update")["answer"]
    assert checked.startswith("Checked for a server update"), checked
    shown = picture(calls("Check for a server update")[0])["server"]
    assert isinstance(shown["cli_updates"], dict) and {c["cli"] for c in shown["cli_updates"]["clis"]} == \
        {"codex", "claude"}, shown["cli_updates"]
    # The owner's other devices see and start them just the same.
    plan("Update the codex CLI", [{"action": "cli_update", "cli": "codex", "do": "update"}, "Done."])
    remote = api("ops/runs", {"prompt": "Update the codex CLI", "request_id": str(uuid.uuid4())}, remote=h.OWNER)
    remote = wait(remote, None)["answer"]
    assert "opened on the server" not in remote, remote
    assert isinstance(picture(calls("Update the codex CLI")[0])["server"]["cli_updates"], dict)
    print("Server update check: " + checked, flush=True)
    for call in calls():
        assert str(h.state) not in call["prompt"] and str(repos) not in call["prompt"]
        assert h.USER not in call["prompt"] and h.OWNER not in call["prompt"]
    print("✓ A server update check reports from the host; CLI updates from any of the owner's devices",
          flush=True)

    assert sql(f"SELECT reference IS NULL FROM test_boxes WHERE machine_id='{rolling}'") == "t"
    sql(f"""WITH fault AS (UPDATE test_boxes SET state='needs_look',
               look='{{"reason":"setup","repair":"blocked"}}',revision=revision+1
               WHERE machine_id='{rolling}' RETURNING machine_id,revision)
            INSERT INTO box_repairs(machine_id,revision,reason,tools,observed_at)
               SELECT machine_id,revision,'setup','{{}}',now() FROM fault""")
    baseline = "Recheck box1 after preparing it for the first loan"
    plan(baseline, [{"action": "test_box", "target": "@box1", "do": "recheck"}, "Checked the guest."])
    assert 'It is idle again.' in ask(baseline)["answer"]
    assert sql(f"SELECT reference IS NOT NULL FROM test_boxes WHERE machine_id='{rolling}'") == "t"
    guest = h.state.parent / "testbox" / "boxes" / testbox.BOX
    residue = guest / "opt" / "private-recheck-fixture"
    residue.write_text("owner-only finding")
    sql(f"""UPDATE test_boxes SET state='needs_look',
        look='{{"reason":"changes","residue":["private-recheck-fixture"]}}',revision=revision+1
        WHERE machine_id='{rolling}'""")

    def adm_recheck(goal, remote=None, expected="complete"):
        target = "m99" if expected == "blocked" else "@box1"
        ops_admin.answer(h, {goal: {"action": "test_box", "target": target, "do": "recheck"}})
        run = api(f"projects/{pid}/runs", {"role": "ADM", "kind": "ask", "prompt": goal,
                  "setup": True, "request_id": str(uuid.uuid4()),
                  "selection": {"provider": "codex", "workload": "question"}}, remote=remote)
        until = time.monotonic() + 30
        while time.monotonic() < until:
            row = api("state?conversation=" + run["conversation_id"], remote=remote)["runs"][0]
            if row["status"] not in ("queued", "running"):
                assert row["status"] == expected, row
                captures = [c for c in ops_admin.captured(h) if goal in c["prompt"]]
                return row["answer"], captures
            time.sleep(.04)
        raise AssertionError(row)

    url = f"projects/{pid}"
    h.membership(url, pid)
    api(url + "/members", {"login": h.USER, "role": "admin"})
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    goal = "Project admin recheck of an unassigned guest"
    _, recorded = adm_recheck(goal, remote=h.USER, expected="blocked")
    assert not any(t.get("test_box_recheck") for t in picture(recorded[0])["targets"])
    assert sql(f"SELECT state FROM test_boxes WHERE machine_id='{rolling}'") == "needs_look"

    goal = "Owner ADM recheck of blocked box1"
    answer, recorded = adm_recheck(goal)
    assert 'rechecked "box1". It still needs a look' in answer, answer
    shown, = [t for t in picture(recorded[0])["targets"] if t.get("test_box_recheck")]
    assert shown["label"] == "box1" and not shown["assigned"], shown
    assert "private-recheck-fixture" not in answer + "".join(c["prompt"] for c in recorded)
    assert sql(f"SELECT state FROM test_boxes WHERE machine_id='{rolling}'") == "needs_look"

    residue.unlink()
    answer, _ = adm_recheck("Recheck box1 after cleanup")
    assert 'rechecked "box1" and returned it to the pool' in answer, answer
    assert sql(f"SELECT state FROM test_boxes WHERE machine_id='{rolling}'") == "idle"

    sql(f"""INSERT INTO project_environments(project_id,machine_id,dev_checks,verify)
        VALUES('{pid}','{rolling}',true,'make saved-check');
        UPDATE test_boxes SET state='needs_look',look='{{"reason":"changes"}}',revision=revision+1
        WHERE machine_id='{rolling}'""")
    answer, _ = adm_recheck("Project admin recheck of the assigned guest", remote=h.USER)
    assert 'rechecked "box1" and returned it to the pool' in answer, answer
    assert sql(f"SELECT state FROM test_boxes WHERE machine_id='{rolling}'") == "idle"
    assert sql(f"SELECT verify FROM project_environments WHERE project_id='{pid}' AND machine_id='{rolling}'") \
        == "make saved-check"
    sql(f"DELETE FROM project_environments WHERE project_id='{pid}' AND machine_id='{rolling}'")
    print("✓ ADM rechecks rolling guests with scoped access and keeps owner findings private",
          flush=True)
