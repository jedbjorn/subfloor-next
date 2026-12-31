"""DevOps runs the server: test boxes on the fake tailnet and hypervisor, an
audit, work across two projects and a bounded repository read. Fake harness
and fake hypervisor only."""
import json
import re
from pathlib import Path
import subprocess
import time
import uuid

from fixture_marks import STOPPED, halted
import ops_admin
import testbox

# A scripted lead in the disposable Codex copy. Each plan is a list of steps
# for `fixture_marks.Inventory`: operations up to the first that fails, then
# the final prose. It reads only what the host gives it.
PLANNER = r'''
plans = Path(__file__).with_name("fleet-plans.json")
# ADM's later steps repeat the original request under the operator label.
# Earlier role messages in the inbox do not select a plan.
current = re.split(r"Current (?:operator request|role message [^\n]+):\n", prompt)[-1]
wakes = re.findall(r"FLEET_WAKE ([A-Za-z ]+)", current)
if wakes:
    request = wakes[-1]
elif current.startswith("The person went through your questions") and "End the loan on box1?" in current:
    request = "Owner approves release"
if plans.exists() and request in json.loads(plans.read_text()):
    plan = json.loads(plans.read_text())[request]
    calls = Path(__file__).with_name("fleet-calls.jsonl")
    import fixture_marks
    if prompt.startswith("Subfloor. Role OPS."):
        fixture_marks.through(machine_call)
    inventory = fixture_marks.Inventory(prompt)
    server = inventory.now.get("server", {})
    if plan.get("hold"):
        release = Path(__file__).with_name("fleet-release")
        release.with_name("fleet-held").touch()
        while not release.exists():
            time.sleep(.025)
    if plan.get("kind") == "blocked":
        names = {p["project"]: p["name"] for p in server["projects"]}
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
        inventory.run({"action": "audit", "parts": ["work"]})
        queued = [w["work"] for w in inventory.now["server"]["work"]
                  if w["project"] == inventory.handle("$" + plan["project"]) and w["status"] == "queued"]
        # Both handles come from one look: the list is shorter when the second command runs.
        answer = inventory.steps([{"action": "cancel_work", "work": w} for w in queued[:2]]
                                 + ["Cancelled the queued work in " + plan["project"] + "."])
    else:
        answer = fixture_questions.put(inventory.steps(plan["steps"]), prompt, can_ask, machine_call)
    with calls.open("a") as out:
        print(json.dumps(dict(request=request, prompt=prompt, answer=answer, did=inventory.did, now=inventory.now)), file=out)
    emit("item/completed", item={"type":"agentMessage","phase":"final_answer","text":answer})
    emit("turn/completed", turn={"id":turn,"status":"completed"})
    sys.exit(0)
'''


def git(repo, *args):
    return subprocess.check_output(["git", "-c", "user.name=Test", "-c", "user.email=test@example.test",
                                    "-c", "core.hooksPath=/dev/null", "-C", str(repo), *args], text=True)


def repository(path):
    path.mkdir(parents=True)
    git(path, "init", "-q", "-b", "main")
    (path / "README.md").write_text(f"# {path.name}\n")
    git(path, "add", ".")
    git(path, "commit", "-qm", "fixture")
    return path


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
                if expected == "refused":
                    return halted(row)
                assert expected is None or row["status"] == expected, row
                return row
            time.sleep(.04)
        raise AssertionError(row)

    def ask(request, expected="complete"):
        return wait(api("ops/runs", {"prompt": request, "request_id": str(uuid.uuid4())}), expected)

    def operations(request):
        return [d["operation"]["action"] for c in calls(request) for d in c["did"]]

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
    last = calls(goal)[-1]["now"]["server"]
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
        result = ask(retry, "complete" if changes == 1 else "refused")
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
                                              '"m99" is not in the inventory, it is gone. sc ops inventory shows what is there now.'),
        "Add a device that isn't listed": ([{"action": "add_device", "device": "d99"}],
                                           '"d99" is not in the inventory, it is gone. sc ops inventory shows what is there now.'),
    }
    for request, (steps, error) in refusals.items():
        plan(request, steps + ["unreachable"])
        refused = ask(request, "refused")
        assert refused["answer"].endswith(error), (request, refused["answer"])
    for request, step, error in [
        ("Reset box1", {"action": "test_box", "target": "@box1", "do": "reset"},
         'A rolling box has no VM the server runs. Check it, accept it or release it instead.'),
        ("Adopt a VM that isn't listed", {"action": "adopt_box", "target": "@box1", "vm": "made-up",
                                          "snapshot": "clean"}, None),
    ]:
        plan(request, [step, "unreachable"])
        refused = ask(request, "refused")
        assert error is None or refused["answer"].endswith(error), refused["answer"]
        if error is None:
            assert refused["answer"].endswith(("Pick a VM from the list.", "Pick a snapshot from the list.")), \
                refused["answer"]
    assert sql("SELECT count(*) FROM test_boxes") == "2"
    # ADM needs the harness marker from the start. Keep the two-commit history checked below.
    alpha = repository(repos / "alpha")
    (alpha / ".test-repository").write_text("Subfloor integration test")
    git(alpha, "add", ".test-repository")
    git(alpha, "commit", "-q", "--amend", "--no-edit")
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
    refused = ask("Make the release box a test box", "refused")
    assert refused["answer"].endswith("Production devices cannot be test boxes."), refused["answer"]
    plan("Restart the release box", [{"action": "test_box", "target": "@Release box", "do": "restart"}, "x"])
    refused = ask("Restart the release box", "refused")
    assert refused["answer"].endswith('"Release box" is not a shared test box.')
    assert sql("SELECT count(*) FROM test_boxes") == "2"
    for request, step, error in [
        ("Forget box2", {"action": "forget_machine", "target": "@box2"}, "A shared test box cannot be forgotten."),
        ("Forget the release box", {"action": "forget_machine", "target": "@Release box"},
         "Detach every project before forgetting this machine."),
    ]:
        plan(request, [step, "unreachable"])
        assert ask(request, "refused")["answer"].endswith(error)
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
    git(alpha, "commit", "-q", "--allow-empty", "-m", "Add the parser")
    (alpha / "README.md").write_text("# alpha\n\nchanged\n")
    (alpha / "scratch.txt").write_text("untracked\n")
    beta = api("projects", {"name": "beta", "path": str(repository(repos / "beta")),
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
    queued = [api(f"projects/{beta}/runs", {"kind": "ask", "prompt": f"Queued behind DevOps {n}"})["id"] for n in range(4)]
    for one in queued:
        for _ in range(100):
            if sql(f"SELECT held FROM runs WHERE id='{one}'") == "Waiting for a free turn":
                break
            time.sleep(.05)
    (h.fixture_home / "fleet-release").touch()
    done = wait(run, "complete")
    states = [sql(f"SELECT status FROM runs WHERE id='{one}'") for one in queued]
    for one in queued[2:]:
        api(f"runs/{one}/cancel", {})
    api("server/turns", {"turns": None})
    assert states[:2] == ["cancelled"] * 2 and "cancelled" not in states[2:], states
    assert "Work that is stuck or waiting on a person" in done["answer"]
    assert 'Cancelled w' in done["answer"] and 'in "beta". Running work stops at its next safe point.' in done["answer"]
    assert sql(f"SELECT status FROM runs WHERE id='{stopped}'") == "blocked"
    print("✓ DevOps cancels two neighbouring turns of another project by the handles of one look, and no other", flush=True)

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
    assert re.search(r'- p[0-9a-f]{6} "alpha": you \(', receipt) and "Worktree sizes" not in receipt
    assert re.search(r'- m[0-9a-f]{6} "box2" \(tailscale, linux\): snapshots test box, idle, census today, shared test pool, 0 selected for dev',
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
    repository(repos / "gamma")
    plan("Add gamma", [{"action": "add_project", "folder": "~/Repos/gamma"}, "Added."])
    added = ask("Add gamma")["answer"]
    assert 'Added project "gamma" from ~/Repos/gamma: ' in added, added
    gamma = sql("SELECT id FROM projects WHERE name='gamma'")
    repository(repos.parent / ".hidden-repo")
    plan("Add the hidden repo", [{"action": "add_project", "folder": "~/.hidden-repo"}, "unreachable"])
    assert ask("Add the hidden repo", "refused")["answer"].endswith("credential stores.")
    subprocess.run(["rm", "-rf", str(repos / "gamma")], check=True)
    (repos / "gamma").symlink_to("/usr/share")
    plan("Show gamma's repository", [{"action": "read_repo", "project": "$gamma"}, "unreachable"])
    refused = ask("Show gamma's repository", "refused")["answer"]
    assert refused.endswith("Choose a folder in the server account's home, outside hidden folders, "
                            "Subfloor's state and credential stores."), refused
    sql(f"UPDATE projects SET path='{h.state}' WHERE id='{gamma}'")
    plan("Show gamma's repository again", [{"action": "read_repo", "project": "$gamma"}, "unreachable"])
    refused = ask("Show gamma's repository again", "refused")["answer"]
    assert refused.endswith("credential stores."), refused
    print("✓ DevOps adds a project from its folder, never a hidden one. The repository read names branch, changes and recent subjects; links out and state are refused",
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
    box = testbox.Box(h, rolling, pid, beta)
    home = guest / "home/sf-test"
    recheck = {"action": "test_box", "target": "@box1", "do": "recheck"}
    command = {"action": "box_command", "target": "@box1", "command": "sudo -n echo repaired"}
    take = {"action": "test_box", "target": "@box1", "do": "accept"}
    reason = "The new setting is intentional."
    state = f"SELECT state FROM test_boxes WHERE machine_id='{rolling}'"
    owner = f"machines/{rolling}/test-box"

    # Let the real driver consider a waiter during the command.
    goal = "Install probe on idle box1"
    plan(goal, [{**command, "command": 'sudo -n pacman -S probe && touch "$SF_BOX_ROOT/started"; '
                 'timeout 30 sh -c \'until test -e "$SF_BOX_ROOT/finish"; do sleep .1; done\''}, "Installed."])
    run = api("ops/runs", {"prompt": goal, "request_id": str(uuid.uuid4())})
    box.until(lambda: (guest / "started").exists(), "idle command to start")
    assert sql(state) == "idle" and box.owner()["box"]["look"] is None
    loan = testbox.request_box(box, "local")
    testbox.swept(box)
    assert not box.lease() and sql(f"SELECT status FROM box_queue WHERE run_id='{loan}'") == "waiting"
    (guest / "finish").touch()
    assert "Done." in wait(run, "complete")["answer"]
    box.until(lambda: box.lease() == "held", "the waiting loan")
    assert sql(f"SELECT reference::text LIKE '%probe%' FROM test_boxes WHERE machine_id='{rolling}'") == "t"
    print("✓ An idle command holds off a waiter and takes a fresh reference before the loan", flush=True)

    until = sql(f"SELECT to_char(until AT TIME ZONE 'UTC','YYYY-MM-DD HH24:MI:SS') FROM box_leases WHERE machine_id='{rolling}'")
    plan("Try a command on loan", [command, "Finished."])
    assert until + " UTC" in ask("Try a command on loan")["answer"]
    for op in ("accept", "recheck"):
        assert until in api(owner + "/" + op, {"revision": box.owner()["box"]["revision"]}, status=409)["error"]
    print("✓ A loan refuses repairs with its end time", flush=True)

    def wake(goal, actions, project=None, login="local", expected="complete"):
        if project:
            ops_admin.answer(h, {goal: [*actions, "Finished."]})
        else:
            plan(goal, [*actions, "Finished."])
        to = f"'{project}','ADM'" if project else "NULL,'OPS'"
        source = "DEV" if project else "ADM"
        message = sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
              VALUES ('{project or pid}','{login}','Repair','{source}') RETURNING id)
            INSERT INTO role_messages(thread_id,subject,hops,from_project,from_role,from_conversation,
              to_project,to_role,owner_login,kind,body,wake)
            SELECT gen_random_uuid(),'Repair',1,'{project or pid}','{source}',id,{to},'{login}',
               'request','FLEET_WAKE {goal}',true FROM c RETURNING id""").splitlines()[0]
        row = f"FROM runs WHERE role_message='{message}'"
        box.until(lambda: sql("SELECT status " + row) not in ("", "queued", "running"), goal, 45)
        answer = sql("SELECT answer " + row)
        assert sql("SELECT status " + row) == "complete", (goal, answer, sql("SELECT progress " + row))
        assert answer.endswith(STOPPED) == (expected == "refused"), (goal, answer)
        return answer

    # A real loan leaves a new admin setting. The look reports its directory.
    residue = guest / "etc/sudoers.d"
    residue.mkdir()
    (residue / "fixture").touch()
    release = {"action": "test_box", "target": "@box1", "do": "release"}
    question = "End the loan on box1?"
    reply = wake("Confirm release", [release, "Question for you: " + question])
    assert "owner's own word" in reply and box.lease() == "held", reply
    qid = sql(f"SELECT id FROM questions WHERE role='OPS' AND body='{question}'")
    assert qid
    plan("Owner approves release", [release, "Released."])
    api("questions/submit", {"id": str(uuid.uuid4()), "answers": [{"id": qid, "version": 1, "choice": 0}]})
    answered = f"FROM runs r JOIN question_answers a ON a.run_id=r.id WHERE a.asked_run=(SELECT run_id FROM questions WHERE id='{qid}')"
    box.until(lambda: sql("SELECT r.status " + answered) not in ("", "queued", "running"), "the owner's answer")
    reply = sql("SELECT r.answer " + answered)
    assert "Ended the lease" in reply, reply
    assert sql("SELECT r.role_message IS NOT NULL " + answered) == "t"
    print("✓ Only the owner's yes lets message-woken DevOps end the loan", flush=True)
    sql(f"UPDATE runs SET status='complete',finished_at=now() WHERE id='{loan}'")
    box.until(lambda: not box.lease() and sql(state) == "needs_look", "withheld return", 100)
    assert sql(f"SELECT project_id FROM box_blocks WHERE machine_id='{rolling}' AND closed_at IS NULL") == pid
    leftover = home / "after-return"

    url = f"projects/{pid}"
    h.membership(url, pid)
    api(url + "/members", {"login": h.USER, "role": "admin"})
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    (repos / "beta/.test-repository").write_text("Subfloor integration test")
    for project, login, name in [(pid, h.USER, "alpha"), (beta, "local", "beta")]:
        goal = "Repair for " + name
        answer = wake(goal, [command, recheck], project, login)
        assert "repaired" in answer and "Still withheld" in answer, answer
        assert ("sudoers.d" in answer) == (project == pid), answer
        if project != pid:
            captured = [c for c in ops_admin.captured(h) if c["request"] == goal]
            assert captured and "another project's loan" in answer and "sudoers.d" not in str(captured)
        assert "Only DevOps or the server owner" in wake("Take for " + name, [take], project, login, "refused")
        print(f"✓ Woken ADM for {name} runs sudo and rechecks, reads only its own findings and cannot accept", flush=True)
    goal = "Save setup on the unassigned guest"
    ops_admin.answer(h, {goal: {"action": "setup", "target": "@box1", "verify": "make test"}})
    run = api(f"projects/{pid}/runs", {"role": "ADM", "kind": "ask", "prompt": goal,
              "setup": True, "request_id": str(uuid.uuid4()),
              "selection": {"provider": "codex", "workload": "question"}}, remote=h.USER)
    def adm():
        return api("state?conversation=" + run["conversation_id"], remote=h.USER)["runs"][0]
    box.until(lambda: adm()["status"] not in ("queued", "running"), goal)
    assert halted(adm()) and "unassigned test box" in adm()["answer"], adm()["answer"]
    assert not sql(f"SELECT 1 FROM project_environments WHERE machine_id='{rolling}'")
    print("✓ Seeing an unassigned guest does not let another admin configure it", flush=True)

    leftover.mkdir()
    assert "one-line reason" in wake("Try without reason", [take], expected="refused")
    assert leftover.exists() and sql(state) == "needs_look"
    assert "Accepted" in wake("Take the setting", [{**take, "reason": reason}])
    event = json.loads(sql(f"SELECT detail FROM box_events WHERE machine_id='{rolling}' AND kind='accepted' ORDER BY id DESC LIMIT 1"))
    assert event["who"] == "DevOps" and not event["asked"] and event["reason"] == reason and event["at"]
    assert "sudoers.d" in str(event["lines"]) and event["moved"] == ["/home/sf-test/after-return"], event
    assert not leftover.exists() and list((guest / "var/subfloor-returns").glob("*/home/sf-test/after-return"))
    assert sql(state) == "idle"
    (residue / "fixture").unlink()
    residue.rmdir()
    print("✓ DevOps takes a withheld machine by itself only with a reason; the event records the move and findings", flush=True)

    sql(f"UPDATE machine_maintenance SET paused=true WHERE machine_id='{rolling}'")
    waiting = testbox.request_box(box, "local")
    plan("Work while paused", [command, recheck, "Checked."])
    answer = ask("Work while paused")["answer"]
    assert "repaired" in answer and "idle again" in answer and not box.lease(), answer
    assert sql(f"SELECT status FROM box_queue WHERE run_id='{waiting}'") == "waiting"
    sql(f"UPDATE runs SET status='cancelled',finished_at=now() WHERE id='{waiting}'")
    print("✓ Pause keeps loans out but allows command and recheck", flush=True)

    # No actual sign-in: the location alone is a finding.
    marker = home / ".env"
    marker.write_text("fixture only")
    plan("Command with saved sign-in", [command, "Finished."])
    answer = ask("Command with saved sign-in")["answer"]
    assert ".env" in answer and "owner" in answer and sql(state) == "needs_look", answer
    assert ".env" in wake("Refuse to take", [{**take, "reason": reason}], expected="refused")
    assert ".env" in wake("Refuse ADM command", [command], beta)
    assert ".env" in api(owner + "/accept", {"revision": box.owner()["box"]["revision"]}, status=409)["error"]
    marker.unlink()
    assert api(owner + "/recheck", {"revision": box.owner()["box"]["revision"]})["ok"]
    print("✓ A sign-in place refuses commands and acceptance until the owner clears it", flush=True)

    # An unconfirmed desktop command is not permission to stop the session.
    (guest / "fake-state/desktop").touch()
    (guest / "fake-state/units-running").write_text("gdm.service loaded active running\n")
    (guest / ".drop-check").touch()
    answer = wake("Lose a command reply", [{**command, "command": "echo once"}, recheck], beta)
    assert "did not report back" in answer and "server owner can take" in answer, answer
    assert "gdm.service" in answer and "another project's loan" not in answer, answer
    answer = wake("Check interrupted machine", [recheck], pid, h.USER)
    assert "gdm.service" not in answer and "another project's loan" not in answer, answer
    assert "did not report back" in answer and "server owner can take" in answer, answer
    assert sql(state) == "needs_look" and not (guest / "fake-state/stops").exists()
    old = box.owner()["box"]["revision"]
    (guest / "etc/ssh").mkdir()
    assert not api(owner + "/recheck", {"revision": old})["ok"]
    assert "/etc/ssh" in api(owner + "/accept", {"revision": old}, status=409)["error"]
    print("✓ Desktop work stays running, and a stale click returns the changed lines", flush=True)

    # Too little room for the move does not block the owner's decision.
    (guest / "fake-state/free").write_text("0")
    leftover.mkdir()
    ps = guest / "fakebin/ps"
    ps.write_text('#!/bin/sh\ntest "$3 $4" = "-o comm=" || exit 1\nfor i in $(/usr/bin/seq 25); do echo "/bin/app$i"; done\n')
    ps.chmod(0o755)
    assert api(owner + "/accept", {"revision": box.owner()["box"]["revision"]})["ok"]
    event = json.loads(sql(f"SELECT detail FROM box_events WHERE machine_id='{rolling}' AND kind='accepted' ORDER BY id DESC LIMIT 1"))
    assert event["who"] == "owner" and event["asked"] and event["reason"] is None
    assert event["processes"] == [f"app{i}" for i in range(1, 21)], event
    assert event["left_in_place"] == ["/home/sf-test/after-return"] and leftover.exists() and sql(state) == "idle"
    print("✓ The owner can take a paused guest with an unmoved path and up to 20 program names on record", flush=True)

    sql(f"""UPDATE test_boxes SET state='needs_look',look='{{"reason":"changes"}}',
            revision=revision+1,reference=NULL WHERE machine_id='{rolling}'""")
    answer = wake("Missing picture", [recheck], beta, expected="refused")
    assert "DevOps" in answer and "server owner" in answer, answer
    marker.write_text("fixture only")
    answer = wake("Missing picture and sign in", [recheck])
    assert ".env" in answer and "owner" in answer and sql(state) == "needs_look", answer
    marker.unlink()
    assert "idle again" in wake("Restore picture", [recheck])
    assert sql(f"SELECT reference IS NOT NULL FROM test_boxes WHERE machine_id='{rolling}'") == "t"
    print("✓ Only DevOps or the owner can recheck without a reference, never over a sign-in", flush=True)

    sql(f"""INSERT INTO project_environments(project_id,machine_id,dev_checks,verify)
        VALUES('{pid}','{rolling}',true,'make saved-check')""")
    assert "returned it to the pool" in wake("Recheck assigned guest", [recheck], pid, h.USER)
    assert sql(f"SELECT verify FROM project_environments WHERE project_id='{pid}' AND machine_id='{rolling}'") == "make saved-check"
    print("✓ Assigned guest recheck keeps the project's saved check", flush=True)

    # A hard restart cannot run the command guard's destructor. Exercise the
    # actual queue after restart with an unpaused machine and a live waiter.
    sql(f"UPDATE machine_maintenance SET paused=false WHERE machine_id='{rolling}'")
    goal = "Interrupt an idle repair"
    plan(goal, [{**command, "command": 'touch "$SF_BOX_ROOT/repair-started"; sleep 15'}, "Interrupted."])
    run = api("ops/runs", {"prompt": goal, "request_id": str(uuid.uuid4())})
    box.until((guest / "repair-started").exists, "the command to reach the guest")
    h.crash()
    h.launch()
    assert sql(f"SELECT state FROM machine_commands WHERE run_id='{run['id']}'") == "lost"
    waiting = testbox.request_box(box, "local")
    testbox.swept(box)
    assert sql(state) == "needs_look" and not box.lease()
    assert box.owner()["box"]["look"]["reason"] == "changes"
    assert sql(f"SELECT status FROM box_queue WHERE run_id='{waiting}'") == "waiting"
    assert "did not report back" in sql(f"SELECT look->>'note' FROM test_boxes WHERE machine_id='{rolling}'")
    sql(f"UPDATE runs SET status='cancelled',finished_at=now() WHERE id='{waiting}'")
    print("✓ A crash before a command reports back keeps the restarted pool from lending the guest", flush=True)
