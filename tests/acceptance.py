"""Private handoff fixture for integration.py, isolated to the dummy calculator."""
from pathlib import Path
import hashlib
import json
import os
import subprocess
import time

from git_handoff import assert_unchanged, git, snapshot
import test_files
import testbox
from waiting import ended, until


def approve(h, project):
    turn = h.request(f"projects/{project['id']}/runs", {
        "kind": "build", "prompt": "Correct addition",
        "selection": {"provider": "codex", "workload": "medium"},
        "reviewer": {"provider": "claude", "model": "sonnet", "workload": "medium"},
    })
    return h.wait_for(turn, "verified", project["id"])


def integrate(h, project, run, *, detached=False):
    assert h.repo == h.state.parent / "calculator" and (h.repo / ".test-repository").is_file()
    receipt = run["delivery"]["rounds"][-1]
    assert git(h.repo, "rev-parse", "HEAD").decode() == receipt["base"]
    # Keep the reviewed chat's worktree while checking that acceptance leaves
    # both checkouts alone. The worktree cleaner follows the default branch.
    if detached:
        git(h.repo, "switch", "-q", "--detach")
    _, patch = h.request(f"runs/{run['id']}/patch", raw=True)
    git(h.repo, "apply", "--index", "-", data=patch)
    git(h.repo, "commit", "-qm", "Integrated reviewed calculator fix")
    assert git(h.repo, "rev-parse", "HEAD^{tree}").decode() == receipt["tree"]
    return git(h.repo, "rev-parse", "HEAD").decode()


def endpoint(run):
    return f"runs/{run['id']}/acceptance"


def start(h, run, number=None, remote=None):
    """The row the server writes after it merged (acceptance::queue_merged; merge.py drives that)."""
    commit = git(h.repo, "rev-parse", "HEAD").decode()
    h.sql(f"""INSERT INTO acceptance_checks(run_id,project_id,login,machine_id,request_id,revision,source,commit_id,number)
        SELECT run_id,project_id,login,machine_id,gen_random_uuid(),'',source,'{commit}',{number or 'NULL'}
        FROM acceptance_sources WHERE run_id='{run['id']}'""")
    h.request("server/defaults", {})  # Changes nothing and tells the loops, which SQL does not.
    return h.request(endpoint(run), remote=remote)["checks"][0]


def wait(h, run, expected="passed"):
    return ended(lambda: h.request(endpoint(run))["checks"][0], expected)


def settings(h, project, verify=None, drive="", packs=None, target=None, named=None):
    path = f"projects/{project['id']}/environments"
    target = target or project["machine_id"]
    item = next(e for e in h.request(path)["environments"] if e["id"] == target)
    h.request(path, {"action": "configure", "id": target, "revision": item["settings_revision"],
                     "verify": h.CHECK if verify is None else verify, "live_drive": drive,
                     **({"named_checks": named} if named is not None else {}),
                     "packs": packs or [], "activate": True})


def pause(h, project, value):
    key = project["machine_id"]
    machine = next(m for m in h.request("machines")["machines"] if m["id"] == key)
    h.request(f"machines/{key}/pause", {"revision": machine["revision"], "paused": value,
                                       "pause_revision": machine["pause_revision"]})


def reaches(h, url, fn, remote=None):
    return until(lambda: fn(row := h.request(url, remote=remote)["checks"][0]) and row)


def command(h, run):
    return reaches(h, endpoint(run), lambda c: "Running the saved check" in c["detail"])


def check_git(h, project, run):
    repo, ask, url = h.repo, h.request, endpoint(run)
    approved = run["delivery"]["rounds"][-1]
    assert ask(url) == {"checks": []}
    ask(url, remote=h.USER, status=404)
    ask(url, {}, status=405, raw=True)
    commit = integrate(h, project, run, detached=True)

    def wrong(tree, *parents):
        other = git(repo, "commit-tree", tree, "-m", "Unapproved", *parents).decode()
        git(repo, "update-ref", "HEAD", other)
        git(repo, "replace", other, commit)
        start(h, run)
        refused = wait(h, run, "blocked")
        assert refused["commit"] == other and refused["passed"] is None and not refused["log"]
        git(repo, "replace", "-d", other)
        git(repo, "update-ref", "HEAD", commit)

    wrong(approved["tree"])
    wrong(git(repo, "rev-parse", approved["base"] + "^{tree}").decode(), "-p", approved["base"])
    before = h.sql("SELECT (SELECT count(*) FROM model_usage),(SELECT count(*) FROM runs),"
                   "(SELECT count(*) FROM background_jobs)")
    work = Path(run["worktree"])
    (repo / "calculator.py").write_text("raise Exception('dirty checkout')\n")
    (work / "calculator.py").write_text("raise Exception('private workspace')\n")
    git(repo, "pack-refs", "--all")
    cfg = repo / ".git/config"
    cfg_original = cfg.read_bytes()
    marker = h.state / "host-code"
    attrs = repo / ".git/info/attributes"
    attrs.parent.mkdir(exist_ok=True)
    attrs.write_text("*.py filter=attempt\n")
    with cfg.open("a") as out:
        print(f'[filter "attempt"]\n smudge = touch {marker}\n clean = touch {marker}\n required = true', file=out)
    snapshot_before = snapshot(repo), snapshot(work)
    start(h, run)
    result = wait(h, run)
    assert result["current"] and result["passed"] and not result["number"] and not result["merge"]
    assert result["log"].startswith("Local saved check") and result["target"]["verify"] == h.CHECK
    assert h.cli("acceptance", run["id"])["checks"][0] == result
    assert_unchanged(repo, snapshot_before[0])
    assert_unchanged(work, snapshot_before[1])
    assert not marker.exists()
    assert h.sql("SELECT (SELECT count(*) FROM model_usage),(SELECT count(*) FROM runs),"
                 "(SELECT count(*) FROM background_jobs)") == before
    cfg.write_bytes(cfg_original)
    attrs.unlink()
    git(repo, "restore", "calculator.py")
    assert h.request(f"runs/{run['id']}/bundle", raw=True)[1].startswith(b"# v2 git bundle")

    # What a person recorded on a check in an earlier release stays with it.
    h.sql(f"""INSERT INTO acceptance_decisions(check_id,login,request_id,revision,commit_id,decision)
        SELECT id,login,gen_random_uuid(),'',commit_id,'released' FROM acceptance_checks WHERE id='{result["id"]}'""")
    assert ask(url)["checks"][0]["decisions"][0]["decision"] == "released"
    assert h.request(f"state?review={run['id']}")["runs"][-1]["delivery"] == run["delivery"]
    print("✓ Private CLI, exact history, packed refs and unchanged checkouts despite dirty files and filters", flush=True)


def check_queue(h, project, run):
    url, ask = endpoint(run), h.request
    local = project["machine_id"]
    settings(h, project, packs=["linux"])
    assert ask(url)["checks"][0]["stale"]
    settings(h, project, "exit 3")
    start(h, run)
    assert wait(h, run, "failed")["passed"] is False
    settings(h, project, "echo changed >> calculator.py")
    start(h, run)
    wait(h, run, "blocked")

    def hold():
        settings(h, project, "sleep 20")
        start(h, run)
        return command(h, run)

    a = hold()["id"]
    assert ask("status")["running"] == 1 and ask("status", remote=h.USER)["running"] == 0
    machine = next(m for m in ask("machines")["machines"] if m["id"] == local)
    assert machine["in_flight"] == 1 and ask("harness-updates")["busy"]
    ask(url + "/cancel", {"id": a}, remote=h.USER, status=404)
    h.cli("acceptance", run["id"], "cancel", a)
    wait(h, run, "cancelled")
    assert ask("status")["running"] == 0

    hold()
    pause(h, project, True)
    wait(h, run, "blocked")
    pause(h, project, False)
    hold()
    settings(h, project)
    wait(h, run, "blocked")

    settings(h, project, "sleep 1")
    start(h, run)
    command(h, run)
    git(h.repo, "commit", "--allow-empty", "-qm", "Concurrent integration")
    assert wait(h, run, "blocked")["current"] is False
    assert all(not c["current"] for c in ask(url)["checks"])

    hold()
    # Checks run beside turns (src/scheduler.rs): a Build starts while one runs.
    build = ask(f"projects/{project['id']}/runs", {"kind": "build", "prompt": "Long running"})
    assert h.wait_for(build, "running")["timing"]["ahead"] is None
    ask(f"runs/{build['id']}/cancel", {})
    h.wait_for(build, "cancelled")
    # A check the server went down with runs again by itself, however it ended.
    # No clock ends it: a person does.
    for down in (h.stop, lambda: (h.daemon.kill(), h.daemon.wait(timeout=10))):
        down()
        h.launch()
        check = command(h, run)
        time.sleep(2)
        assert ask(endpoint(run))["checks"][0]["status"] == "running"
        ask(url + "/cancel", {"id": ask(url)["checks"][0]["id"]})
        wait(h, run, "cancelled")
        hold()
    ask(url + "/cancel", {"id": ask(url)["checks"][0]["id"]})
    wait(h, run, "cancelled")
    until(lambda: ask("status")["running"] == 0)
    assert not list((h.state / "runner-scratch").iterdir())
    # A cancelled check or Live drive measured what it measured, from the
    # project's test files, which it reads and cannot change.
    test_files.put(h, project["id"], "input.txt", b"made-up input")
    ask(f"projects/{project['id']}/features", {"title": "Measured", "status": "next"})
    number = h.sql(f"SELECT max(number) FROM feature_numbers WHERE project_id='{project['id']}'")
    measure = lambda name: (f"mkdir -p benchmarks/feature-{number}\n"
                            'if (echo x >> "$SF_TEST_FILES/input.txt") 2>/dev/null; then exit 1; fi\n'
                            f'cat "$SF_TEST_FILES/input.txt" > benchmarks/feature-{number}/{name}.md\nsleep 60')
    for name, verify, drive in (("integrated", measure("integrated"), ""), ("driven", h.CHECK, measure("driven"))):
        settings(h, project, verify, drive)
        start(h, run)
        until(lambda: list(h.state.rglob(name + ".md")), lambda: "It wrote nothing: " + name)
        ask(url + "/cancel", {"id": ask(url)["checks"][0]["id"]})
        wait(h, run, "cancelled")
        body = h.sql(f"SELECT body FROM benchmark_current WHERE project_id='{project['id']}' AND name='{name}'")
        assert body == "made-up input", (name, body)
    ask(f"projects/{project['id']}/test-files?path=input.txt", {}, method="DELETE")
    settings(h, project, named=[])
    print("✓ Machine use, pauses, drift, cancellation, graceful shutdown and crash cleanup", flush=True)


DRIVE = """python3 -B -c 'from calculator import add; print(add(2, 3))'
echo R0lGODlhAQABAIAAAAAAAP///ywAAAAAAQABAAACAUwAOw== | base64 -d > "$SF_PROOF_DIR/answer.gif"
"""

EXTRA = [
    {"label": "Tests", "script": 'grep -q "a + b" calculator.py && touch "$HOME/from-tests" # PRIVATE_TEST'},
    {"label": "Lint", "script": 'test ! -e "$HOME/from-tests" && echo lint-finished'},
]


def check_named(h, project, run):
    ask, url = h.request, endpoint(run)
    settings(h, project, drive=DRIVE, named=EXTRA)
    # The registered checkout has dirty files. Only the integrated commit
    # contains the approved calculator, which each script and drive must see.
    (h.repo / "calculator.py").write_text("raise Exception('registered checkout')\n")
    start(h, run)
    receipt = wait(h, run)
    git(h.repo, "restore", "calculator.py")
    assert receipt["current"] and receipt["passed"] and receipt["drive"]["passed"]
    assert receipt["target"]["check_labels"] == ["Tests", "Lint"] and "named_checks" not in receipt["target"]
    assert "lint-finished" in receipt["log"] and "lint-finished" not in receipt["drive"]["log"]
    checks = receipt["checks"]
    assert [c["label"] for c in checks] == ["Verification", "Tests", "Lint"]
    assert all(c["tree"] == receipt["tree"] and c["status"] == "passed" for c in checks)
    assert all(c["checked_ms"] > 0 and c["duration_ms"] >= 0 for c in checks)
    assert "PRIVATE_TEST" not in json.dumps(ask(url))
    ask(url, remote=h.USER, status=404)
    h.sql(f"""UPDATE acceptance_checks SET checks=jsonb_set(checks,'{{1,duration_ms}}','909090')
             WHERE id='{receipt["id"]}'""")
    assert not ask(url)["checks"][0]["current"]
    h.sql(f"""UPDATE acceptance_checks SET checks=jsonb_set(checks,'{{1,duration_ms}}','{checks[1]["duration_ms"]}')
             WHERE id='{receipt["id"]}'""")
    assert ask(url)["checks"][0]["current"]

    for script, status in (("echo 'all checks passed'; exit 2", "failed"),
                           ("echo changed >> calculator.py", "blocked"),
                           ("missing-fixture-command", "blocked")):
        settings(h, project, drive=DRIVE, named=[dict(EXTRA[0], script=script), EXTRA[1]])
        if status == "failed":
            # A script edit under the same label invalidates the proof.
            updated = ask(url)["checks"][0]
            assert updated["stale"] and updated["checks"] == checks
        start(h, run)
        row = wait(h, run, status)
        assert not row["current"] and not row["drive"] and "lint-finished" not in row["log"]
        assert row["passed"] is (False if status == "failed" else None)
        assert [c["status"] for c in row["checks"]] == ["passed", status, "skipped"]
        assert row["checks"][2]["duration_ms"] is None

    settings(h, project, named=[dict(EXTRA[0], script="sleep 15"), EXTRA[1]])
    active = start(h, run)
    command(h, run)
    ask(url + "/cancel", {"id": active["id"]})
    cancelled = wait(h, run, "cancelled")
    assert not cancelled["current"] and not cancelled["checks"] and cancelled["passed"] is None
    # Unknown saved fields cannot enable a hidden command or reach the view.
    where = f"project_id='{project['id']}' AND machine_id='{project['machine_id']}'"
    h.sql(f"""UPDATE project_environments SET named_checks=jsonb_set(named_checks,
        '{{0,unknown}}','"PRIVATE_FIELD"') WHERE {where}""")
    start(h, run)
    wait(h, run, "blocked")
    assert "PRIVATE_FIELD" not in json.dumps(ask(url))
    h.sql(f"UPDATE project_environments SET named_checks=named_checks #- '{{0,unknown}}' WHERE {where}")
    settings(h, project, named=[])
    print("✓ Named integration checks, independent drive, sealed history and safe incomplete evidence", flush=True)


def check_drive(h, project, run):
    url, ask = endpoint(run), h.request
    settings(h, project, drive=DRIVE, packs=["linux"])
    start(h, run)
    passed = wait(h, run)
    assert passed["drive"]["passed"] and passed["target"]["packs"] == ["linux"]
    assert "Scenario output\n5" in passed["drive"]["log"] and passed["current"]
    proof, = passed["drive"]["proofs"]
    path = "outputs/" + proof["id"]
    headers, image = ask(path, raw=True)
    assert headers["Content-Type"] == "image/gif" and proof["available"] and proof["expires_at"]
    assert proof["sha256"] == hashlib.sha256(image).hexdigest()
    ask(path, remote=h.USER, status=404)
    assert image == ask(path, remote=h.OWNER, raw=True)[1]
    assert proof["id"] not in json.dumps(ask("state?review=" + run["id"]))
    assert proof["id"] not in json.dumps(ask("projects/" + project["id"] + "/outputs"))
    assert not list((h.state / "drive-workspaces").iterdir())

    # Recover the state after the drive committed, before the final seal.
    h.stop()
    h.sql(f"UPDATE acceptance_checks SET status='running',finished_at=NULL,seal=NULL WHERE id='{passed['id']}'")
    h.launch()
    resumed = wait(h, run)
    assert resumed["current"] and resumed["drive"]["proofs"][0]["id"] == proof["id"]

    h.sql(f"UPDATE outputs SET bytes=bytes || 'x'::bytea WHERE id='{proof['id']}'")
    changed = ask(url)["checks"][0]
    assert not changed["current"] and not changed["drive"]["proofs"][0]["available"]
    h.sql(f"UPDATE outputs SET expires_at=now()-interval '1 minute',bytes=NULL WHERE id='{proof['id']}'")
    ask(path, status=410)
    expired = ask(url)["checks"][0]
    assert expired["current"] and not expired["drive"]["proofs"][0]["available"]
    h.sql(f"UPDATE acceptance_checks SET log='changed' WHERE id='{passed['id']}'")
    assert not ask(url)["checks"][0]["current"]
    settings(h, project, drive="test -f calculator.py")
    start(h, run)
    silent = wait(h, run)
    assert silent["current"] and "no transcript or media" in silent["drive"]["log"]
    settings(h, project, drive="exit 1")
    start(h, run)
    failed = wait(h, run, "failed")
    assert failed["passed"] and not failed["drive"]["passed"] and not failed["current"]
    settings(h, project, drive="echo changed >> calculator.py; echo hello")
    start(h, run)
    wait(h, run, "blocked")
    print("✓ Private expiring proof, independent digest, saved Live drive failure and changed files", flush=True)

    env = "projects/" + project["id"] + "/environments"
    target = ask(env, {"action": "register", "machine": {
        "name": "Test dev", "kind": "tailscale", "platform": "linux",
        "address": "devbox", "runner": "runner-fixture"}})["id"]
    cfg = h.state / "dev_ssh_config"
    cfg.write_text("fixture only")
    cfg.chmod(0o600)
    home = h.state / "dev-home"
    settings(h, project, target=target, packs=["linux"], drive=DRIVE)
    assert testbox.designate(h, "devbox") == target
    start(h, run)
    blocked = wait(h, run, "blocked")
    assert blocked["passed"] is None and not blocked["log"]
    settings(h, project, target=target, packs=["linux"], drive=DRIVE, named=EXTRA)
    start(h, run)
    blocked = wait(h, run, "blocked")
    assert [c["status"] for c in blocked["checks"]] == ["blocked", "skipped", "skipped"]
    subprocess.run(["scripts/subfloor-dev-runner", "--pair", target],
                   env={"PATH": os.environ["PATH"], "HOME": str(home)}, check=True)
    start(h, run)
    receipt = wait(h, run)
    assert receipt["current"] and receipt["log"].count("Remote saved check") == 3
    assert all(c["tree"] == receipt["tree"] and c["status"] == "passed" for c in receipt["checks"])
    assert receipt["drive"]["passed"] and receipt["target"]["id"] == target
    assert receipt["drive"]["proofs"][0]["id"] != proof["id"]
    assert not list((home / ".config/subfloor-next/drive-workspaces").iterdir())
    settings(h, project)
    assert ask(url)["checks"][0]["stale"]
    print("✓ Missing paired target stops safely, paired runner uses the chosen tree, packs and Live drive", flush=True)


def check_tagged(h, project, run):
    """The host can pair a newly discovered guest without a private SSH target."""
    ask, sql, url = h.request, h.sql, endpoint(run)
    env = f"projects/{project['id']}/environments"
    address = "build-lab.example.ts.net"
    guest = h.state / "fixture-boxes/boxes" / address
    testbox.make_box(guest)
    machine = testbox.discovered(h, address)
    ask(env, {"action": "prepare_dev", "id": machine})
    settings(h, project, target=machine, packs=["linux"])
    assert sql(f"SELECT runner='' FROM dev_machines WHERE id='{machine}'") == "t"
    marker = guest / "home/sf-test/.config/subfloor-next/dev-machine"
    assert not marker.exists()
    before = sql("SELECT count(*) FROM runs")

    # Hold a repair pending until the integration worker has seen the request.
    # Its sole slot stays free, and cancellation works while waiting.
    sql(f"""WITH gap AS (
        UPDATE test_boxes SET state='needs_look',revision=revision+1,look='{{"reason":"access"}}'
        WHERE machine_id='{machine}' RETURNING machine_id,revision)
        INSERT INTO box_repairs(machine_id,revision,reason,tools,observed_at,next_probe)
        SELECT machine_id,revision,'access','{{}}',now(),'infinity' FROM gap""")
    queued = start(h, run)
    until(lambda: sql(f"SELECT status='queued' AND tries=0 AND retry_at IS NOT NULL "
                      f"FROM acceptance_checks WHERE id='{queued['id']}'") == "t",
          "the borrowed machine waits without spending a retry")
    assert ask(url)["checks"][0]["status"] == "queued" and not marker.exists()
    before_wait = ask("check-in")
    assert 0 < before_wait["refresh_in"] <= 900000
    assert all(row.get("waiting_check") != queued["id"] for row in before_wait["questions"])
    sql(f"UPDATE acceptance_checks SET machine_wait_since=now()-interval '16 minutes' WHERE id='{queued['id']}'")
    waiting = until(lambda: next((row for row in ask("check-in")["questions"]
                                  if row.get("waiting_check") == queued["id"]), None),
                    "the check waiting for a box")
    assert waiting["id"] == run["id"] and "Will try again." in waiting["progress"], waiting
    ask(url + "/cancel", {"id": queued["id"]})
    wait(h, run, "cancelled")
    assert all(row.get("waiting_check") != queued["id"] for row in ask("check-in")["questions"])
    check = start(h, run)
    sql(f"UPDATE box_repairs SET next_probe=now() WHERE machine_id='{machine}'")
    receipt = wait(h, run)
    assert receipt["id"] == check["id"] and receipt["current"] and receipt["passed"]
    assert receipt["target"]["id"] == machine and "Remote saved check" in receipt["log"]
    assert marker.read_text().strip() == machine

    # Also inject a fault at the exact transition to running. A repair can
    # reserve the idle guest even though the check has already started.
    sql(f"""CREATE FUNCTION acceptance_fault() RETURNS trigger LANGUAGE plpgsql AS $$
        BEGIN
            UPDATE test_boxes SET state='needs_look',revision=revision+1,look='{{"reason":"access"}}'
                WHERE machine_id=NEW.machine_id;
            RETURN NEW;
        END $$;
        CREATE TRIGGER acceptance_fault AFTER UPDATE OF status ON acceptance_checks
        FOR EACH ROW WHEN (NEW.status='running' AND NEW.machine_id='{machine}' AND OLD.machine_wait_since IS NULL)
        EXECUTE FUNCTION acceptance_fault()""")
    check = start(h, run)
    receipt = wait(h, run)
    sql("DROP TRIGGER acceptance_fault ON acceptance_checks; DROP FUNCTION acceptance_fault()")
    assert receipt["id"] == check["id"] and receipt["current"] and receipt["passed"]
    assert sql(f"SELECT count(*) FROM box_repairs WHERE machine_id='{machine}' AND verified_at IS NOT NULL") == "2"
    # The fixture keeps the same name but ceases advertising the peer ID.
    # Neither a past receipt nor the saved runner grants a new dispatch.
    guest.rename(guest.with_name("withdrawn"))
    until(lambda: sql(f"SELECT live FROM test_boxes WHERE machine_id='{machine}'") != "t", "The guest stayed eligible without its peer ID", timeout=15)
    withdrawn = ask(url)["checks"][0]
    assert "Tailscale" in withdrawn["stale"] and not withdrawn["current"]
    assert sql("SELECT count(*) FROM runs") == before
    settings(h, project)
    print("✓ Integration on a tag-only guest resumes after repair before and during the check without extra turns", flush=True)


def check_pending_position(h, url, sprint, queued):
    # Another user's turn runs beside the owner's queued private check and never sees it.
    build = h.request(url + "/runs", {"kind": "ask", "prompt": "Beside the check"}, remote=h.USER)

    def row():
        state = h.request("state?conversation=" + build["conversation_id"], remote=h.USER)
        wire = json.dumps(state)
        assert queued["id"] not in wire and sprint["id"] not in wire
        return next(r for r in state["runs"] if r["id"] == build["id"])

    until(lambda: row()["status"] not in ("queued", "running"))
    assert row()["status"] == "complete"

    # It counts in nobody's queue position, so cancelling it concerns only its owner.
    h.request(endpoint(sprint) + "/cancel", {"id": queued["id"]})
    row()
    print("✓ A private check runs beside another operator's turn and never appears in their state", flush=True)


def check_sprint_and_member(h, project, run):
    ask = h.request
    pid = project["id"]
    url = f"projects/{pid}"
    base = run["delivery"]["rounds"][-1]["base"]
    git(h.repo, "switch", "-q", "--detach", base)
    ask(url, {**project, "mode": "small"})
    editor = {"provider": "codex", "workload": "medium"}
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}
    body = {"kind": "sprint", "prompt": "Correct addition", "selection": editor, "reviewer": reviewer}
    for params in ({"reviewer": None}, {}):
        turn = h.wait_for(ask(url + "/runs", body | params), "verified")
        ask(endpoint(turn), status=404)
    settings(h, project, named=EXTRA)
    sprint = h.wait_for(ask(url + "/runs", body | {"planner": reviewer}), "verified")
    assert sprint["delivery"]["stage"] == "concluded"
    report = f"runs/{sprint['id']}/report"
    original = ask(report, raw=True)[1]
    profile = Path(ask("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()
    guest = ask(url + "/runs", body | {"kind": "build"}, remote=h.USER)
    row = ended(lambda: ask("state?review=" + guest["id"], remote=h.USER)["runs"][-1])
    assert row["git_handoff"] and row["delivery"]["rounds"][-1]["tree"] == sprint["delivery"]["rounds"][-1]["tree"]
    integrate(h, project, sprint)
    start(h, sprint)
    integrated = wait(h, sprint)
    assert integrated["current"] and len(integrated["checks"]) == 3
    assert [c["label"] for c in integrated["checks"]] == [
        c["label"] for c in sprint["delivery"]["rounds"][-1]["checks"]]
    assert original == ask(report, raw=True)[1]
    assert ask(f"runs/{sprint['id']}/bundle", raw=True)[1].startswith(b"# v2 git bundle")
    print("✓ Concluded Team sprint preserves the signed-off report, ordinary sprints stay separate", flush=True)

    # A check no longer waits behind turns: it starts at once beside them, can
    # be cancelled, and a checkout that moves while it runs blocks it.
    settings(h, project, "sleep 15", named=[])
    queued = start(h, sprint)
    assert queued["status"] in ("queued", "running")
    check_pending_position(h, url, sprint, queued)
    wait(h, sprint, "cancelled")
    assert start(h, sprint)["status"] in ("queued", "running")
    command(h, sprint)
    git(h.repo, "commit", "--allow-empty", "-qm", "Concurrent integration during the check")
    assert wait(h, sprint, "blocked")["passed"] is None

    guest_url = endpoint(guest)
    ask(guest_url, status=404)
    start(h, guest, remote=h.USER)
    reaches(h, guest_url, lambda c: "Running the saved check" in c["detail"], h.USER)
    ask(url + "/members", {"role": "remove", "login": h.USER})
    ask(guest_url, remote=h.USER, status=403)
    ask(url + "/members", {"role": "user", "login": h.USER})
    invitation = ask("state", remote=h.USER)["invitations"][0]
    ask("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)
    assert reaches(h, guest_url, lambda c: c["status"] == "blocked", h.USER)["passed"] is None
    settings(h, project)
    h.sql(f"UPDATE runs SET diff=diff||'drift' WHERE id='{sprint['id']}'")
    ask(endpoint(sprint), status=404)
    print("✓ Cancellation, a checkout moved during the check, revocation and immediate reinvite, invalidated approval", flush=True)


def exercise(h, project, other):
    # Shorten retry delays here without shortening cleanup in the browser checks.
    h.stop()
    h.env["SF_PR_WATCH_SCALE"] = "0.05"
    h.launch()
    run = approve(h, project)
    check_git(h, project, run)
    check_queue(h, project, run)
    check_drive(h, project, run)
    check_tagged(h, project, run)
    check_named(h, project, run)
    check_sprint_and_member(h, project, run)
