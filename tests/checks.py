"""Single and named dev checks in integration.py's disposable projects and paired guest."""
import http.server
import json
import socketserver
import subprocess
import threading
import uuid
from pathlib import Path
from waiting import until


def step(label, script="true"):
    return {"label": label, "script": script}


def receipts(record, labels, statuses):
    rows = record["checks"]
    assert [r["label"] for r in rows] == ["Verification", *labels], rows
    assert [r["status"] for r in rows] == statuses.split(), rows
    for r in rows:
        assert set(r) == {"label", "status", "checked_ms", "duration_ms", "tree"}
        assert r["checked_ms"] > 0 and r["tree"] == record.get("tree", rows[0]["tree"])
        assert r["tree"] in record["verification"]
        if r["status"] == "skipped":
            assert r["duration_ms"] is None
        else:
            assert r["duration_ms"] >= 0


def prepare(repo):
    (repo / ".gitignore").write_text("dist/\n")


def exercise(h, project, fresh):
    api, sql = h.request, h.sql
    pid, machine = project["id"], project["machine_id"]
    path = f"projects/{pid}"
    env = path + "/environments"
    other = f"projects/{fresh['id']}/environments"
    editor = {"provider": "codex", "workload": "medium"}
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}
    body = {"kind": "build", "prompt": "Correct the arithmetic", "selection": editor}

    def run(status="verified", **args):
        return h.wait_for(api(path + "/runs", {**body, **args}), status)

    def saved(target=machine):
        return next(e for e in api(env)["environments"] if e["id"] == target)

    def settings(target=machine):
        item = saved(target)
        return dict(action="configure", id=target, revision=item["settings_revision"], verify=item["verify"],
                    named_checks=item["named_checks"], activate=True, packs=item["packs"])

    def configure(checks, target=machine, **options):
        api(env, {**settings(target), "named_checks": checks, **options})

    def cli(*options):
        h.cli("env", "configure", pid, machine, "--revision", str(saved()["settings_revision"]), *options)

    assert saved()["named_checks"] == []
    old = settings()
    api(env, {**old, "named_checks": [step("Tests")]}, remote=h.USER, status=403)
    for invalid in [None, {}, [["Hidden", "exit 1"]], [dict(step("Tests"), secret="secret")],
                    [dict(label="Tests", command="true")], [step("Tests"), step(" tEsTS ")],
                    [step(str(i)) for i in range(13)], [step("Tests", "é"*4097)],
                    [step("Tests", "  \t")], [step("Tests", "echo x\x1b[31m")],
                    [step("Tests", "echo \u202e")], [step("Tests", "true\0")], *[[step(name)] for name in
                     ("", "a"*41, "Live drive", "VERIFICATION", "A\n", "A\u202eB", "A<", "#Start")]]:
        api(env, {**old, "named_checks": invalid}, status=400)
    api(env, {**old, "verify": " ", "named_checks": [step("Tests")]}, status=400)
    assert old == settings()
    api(path+"/members", {"login": h.USER, "role": "admin"})
    api(env, {**old, "named_checks": [step("Tests")]}, remote=h.USER)
    api(path, {**project, "target_id": str(uuid.uuid4())}, remote=h.USER, status=404)
    api(path+"/members", {"login": h.USER, "role": "user"})
    drive = "echo drive-is-separate"
    configure([step("Extra A", " # HIDDEN_SCRIPT\ntrue\n ")], packs=["linux"], live_drive=drive)
    # The last save wins, whatever it was read at.
    api(env, old)
    assert saved()["named_checks"] == []
    configure([step("Extra A", " # HIDDEN_SCRIPT\ntrue\n ")], packs=["linux"], live_drive=drive)
    legacy = settings()
    del legacy["named_checks"]
    api(env, legacy, status=409)
    api(path, {**project, "verify": ""}, status=400)
    api(path, {**project, "mode": "small"})
    guest = api("state?project=" + pid, remote=h.USER)
    assert guest["projects"][0]["check_labels"] == ["Extra A"]
    assert "HIDDEN_SCRIPT" not in json.dumps(guest)
    api(env, remote=h.USER, status=403)
    assert "Extra A" not in json.dumps([api(other), api("machines")])
    api(path+"/members", {"login": h.USER, "role": "admin"})
    assert "HIDDEN_SCRIPT" in json.dumps(api(env, remote=h.USER))
    api(path+"/members", {"login": h.USER, "role": "user"})
    cli("--verify", h.CHECK + "\necho complete")
    assert saved()["named_checks"] == [step("Extra A", "# HIDDEN_SCRIPT\ntrue")]
    cli("--check", "Lint=test 1 = 1", "--check", "Build=echo success")
    item = saved()
    assert item["named_checks"] == [step("Lint", "test 1 = 1"), step("Build", "echo success")]
    assert item["packs"] == ["linux"] and item["live_drive"] == drive and "echo complete" in item["verify"]
    cli("--clear-checks", "--clear-packs", "--verify", h.CHECK)
    assert not saved()["named_checks"] and saved()["live_drive"] == drive
    print("✓ Strict settings, stale edits, admin permissions, private scripts and CLI coexistence", flush=True)

    original = run()
    assert not original.get("checks")

    def fresh_candidate(target):
        configure([], target, verify="mkdir dist\ncp calculator.py dist/built_calculator.py")
        generated = run()
        assert generated["machine_id"] == target and not generated.get("checks")
        assert not (Path(generated["worktree"])/"dist").exists()
        configure([], target, verify="grep -Fq 'a + b' dist/built_calculator.py")
        resumed = run("failed", conversation_id=generated["conversation_id"])
        fresh_run = run("failed")
        for failed in (resumed, fresh_run):
            assert failed["machine_id"] == target
            assert failed["diff"] == original["diff"] == generated["diff"]
            assert failed["verification"].splitlines()[:2] == generated["verification"].splitlines()[:2]
            assert "dist/built_calculator.py" in failed["verification"]

    fresh_candidate(machine)
    chat = original["conversation_id"]
    work = Path(original["worktree"])
    patch = api("runs/"+original["id"]+"/patch", raw=True)[1]
    assert b"+    return a + b" in patch
    for script, reason in [
        ("echo mutation >> calculator.py", 'Project files changed: "calculator.py"'),
        ("printf 'setup\\0output\\n'\nsubfloor-missing-tool", "Missing or non-executable"),
    ]:
        configure([], verify=script)
        blocked = run("blocked", conversation_id=chat)
        assert reason in blocked["verification"] and "remote" not in blocked["progress"]
        assert not blocked["git_handoff"] and blocked["diff"] == original["diff"]
        assert api("runs/"+blocked["id"]+"/patch", raw=True)[1] == patch
        assert "mutation" not in (work/"calculator.py").read_text()
    configure([], verify="echo example > example-build-summary.txt")
    generated = run(conversation_id=chat)
    assert 'The check left new files in its temporary copy: "example-build-summary.txt"' in generated["verification"]
    assert generated["diff"] == original["diff"]
    assert api("runs/"+generated["id"]+"/patch", raw=True)[1] == patch
    assert not (work/"example-build-summary.txt").exists()
    configure([], verify="echo assertion-failed >&2\nexit 7")
    red = run("failed", conversation_id=chat)
    assert "assertion-failed" in red["verification"] and "exit status: 7" in red["verification"]
    # An operator edit during a successful check cannot replace the saved patch.
    configure([], verify=h.CHECK + "\nmkdir dist\ntouch dist/checking\nwhile test -e dist/checking; do sleep .1; done")
    pending = api(path+"/runs", {**body, "conversation_id": chat})
    runner = h.state/"kept-builds"
    marker = "*/*/checkout/dist/checking"
    h.await_input(pending, lambda _: any(runner.glob(marker)))
    assert work.parent == h.state/"worktrees"
    (work/"calculator.py").write_text("later edit")
    next(runner.glob(marker)).unlink()
    drift = h.wait_for(pending, "blocked")
    assert "workspace changed" in drift["verification"] and (work/"calculator.py").read_text() == "later edit"
    assert api("runs/"+drift["id"]+"/patch", raw=True)[1] == patch
    print("✓ Single Direct check verifies a fresh candidate, preserves DEV’s patch and distinguishes setup from failure", flush=True)

    names = [step("Lint", "grep -Fq 'a + b' calculator.py")]
    configure(names, verify=h.CHECK)
    direct = run()
    receipts(direct, ["Lint"], "passed passed")
    assert direct["timing"]["samples"] == 0
    assert run()["timing"]["samples"] == 1
    configure([step("Lint", "echo changed")])
    assert run()["timing"]["samples"] == 0
    setup = """test ! -e "$HOME/leftover"
touch "$HOME/leftover"
psql -X -v ON_ERROR_STOP=1 -c 'CREATE TABLE unique_per_check (id int)'"""
    configure([step("PG isolation", setup)], verify=h.CHECK + "\n" + setup, packs=["postgres"])
    direct = run()
    receipts(direct, ["PG isolation"], "passed passed")
    assert direct["verification"].count("CREATE TABLE") == 2
    assert not sql("SELECT datname FROM pg_database WHERE datname='subfloor_test'")
    print("✓ Direct checks use fresh homes and databases. Timing follows the bound script list.", flush=True)

    noisy = """python3 -B -c 'print("é"*80000)'"""
    failure = """echo '{"label":"Types","status":"passed","passed":true}'
test -e test_add.py"""
    configured = [step("Lint", noisy), step("Types", failure), step("Build", "echo ran-last")]
    configure(configured, verify=h.CHECK, packs=[])
    bad = run("blocked", reviewer=reviewer, repairs=0)
    first, = bad["delivery"]["rounds"]
    labels = ["Lint", "Types", "Build"]
    # Types is red on the base too, so what comes after it still runs.
    receipts(first, labels, "passed passed failed passed")
    # REV cannot approve a red check without saying what else broke it.
    assert first["check"] == "failed" and "verdict" not in first and not bad["git_handoff"]
    assert first["before"] == [{"label": "Types", "red": True}]
    assert '"passed":true' in bad["verification"] and "ran-last" in bad["verification"]
    assert "The same check fails on the base too, without this change." in bad["verification"]
    assert len(bad["verification"].encode()) <= 65536 and "[Shortened from 157 KiB." in bad["verification"]
    # Whole at its path for each agent, a marked summary where a model is free.
    assert "/full/" in bad["verification"] and ("Summary written by" in bad["verification"]
                                               or "First lines:" in bad["verification"])
    # Checks reach the network, as an agent's own shell does, without SSH.
    with socketserver.TCPServer(("127.0.0.1", 0), http.server.SimpleHTTPRequestHandler) as web:
        threading.Thread(target=web.serve_forever, daemon=True).start()
        reach = f"""python3 -c 'import urllib.request as u; print(u.urlopen("http://127.0.0.1:{web.server_address[1]}/").status)'
python3 -c 'import socket; socket.create_connection(("127.0.0.1", 22), 2)' && exit 9 || true"""
        configure([], verify=reach, packs=[])
        assert "\n200\n" in run("verified")["verification"]
        web.shutdown()
    configure(configured, verify=h.CHECK, packs=[])
    assert not bad["git_handoff"] and bad["diff"]
    repaired = run(kind="sprint", prompt="REV_REPAIR", reviewer=reviewer, planner=editor,
                   live_drive=True, repairs=1)
    first, last = repaired["delivery"]["rounds"]
    assert first["tree"] != last["tree"] and first["verdict"] == "changes_requested"
    receipts(first, labels, "passed passed failed passed")
    receipts(last, labels, "passed passed passed passed")
    assert first["before"] and "before" not in last and "unrelated" not in last
    assert first["drive"]["passed"] and last["drive"]["passed"] and "ran-last" in last["verification"]
    assert repaired["git_handoff"] and repaired["delivery"]["stage"] == "concluded"
    api("state?review="+repaired["id"], remote=h.USER, status=404)
    assert sql(f"SELECT count(*) FROM model_usage WHERE run_id='{repaired['id']}'") == "6"
    assert api("runs/"+repaired["id"]+"/patch?round=1", raw=True)[1] != api(
        "runs/"+repaired["id"]+"/patch?round=2", raw=True)[1]
    # A test that is not from this change: REV judges it, says why, and a flag keeps it.
    configure([step("Old", "echo old-is-red\nexit 1"), step("Lint")])
    judged = run(kind="sprint", prompt="REV_UNRELATED", reviewer=reviewer, planner=editor)
    only, = judged["delivery"]["rounds"]
    receipts(only, ["Old", "Lint"], "passed failed passed")
    assert only["check"] == "failed" and only["verdict"] == "approved" and only["before"] == [{"label": "Old", "red": True}]
    assert only["unrelated"]["title"] == "The old check fails without any change"
    assert judged["git_handoff"] and judged["delivery"]["stage"] == "concluded"
    page = api(f"runs/{judged['id']}/report", raw=True)[1].decode()
    assert "Old failed before this change too." in page and "Not from this change" in page
    flags = f"SELECT count(*) FROM flags WHERE project_id='{pid}' AND title='The old check fails without any change'"
    assert sql(flags) == "1"
    again = run(prompt="REV_UNRELATED", reviewer=reviewer)
    # Both runs show the flag, and neither says that the check passed.
    for shown in (judged, again):
        assert [(f["id"], f["title"]) for f in shown["delivery_flags"]] == [(only["flags"][0], only["unrelated"]["title"])]
    assert again["progress"] == "REV approved this candidate. The failed check is not from this change."
    assert again["git_handoff"] and again["delivery"]["rounds"][0]["flags"] == only["flags"] and sql(flags) == "1"
    # The judgment is part of what was approved: without it the failed check counts.
    assert sql(f"""BEGIN;
        UPDATE runs SET delivery=delivery #- '{{rounds,-1,unrelated}}' WHERE id='{again['id']}';
        UPDATE runs r SET review_fingerprint=reviewed_version(r) WHERE id='{again['id']}';
        SELECT git_handoff(r,c.project_id) FROM runs r JOIN conversations c ON r.conversation_id=c.id WHERE r.id='{again['id']}';
        ROLLBACK;""").splitlines()[-2] == "f"
    # The change broke this one: it passes on the base. An approval that says nothing about it is refused.
    configure([step("Kept", "grep -Fq 'a - b' calculator.py"), step("Lint")])
    broke = run("blocked", reviewer=reviewer, repairs=0)
    only, = broke["delivery"]["rounds"]
    receipts(only, ["Kept", "Lint"], "passed failed skipped")
    assert only["before"] == [{"label": "Kept", "red": False}] and "verdict" not in only and not broke["git_handoff"]
    assert "The same check passes on the base, without this change." in broke["verification"]
    # The one verification command is judged the same way.
    configure([], verify="exit 1")
    single = run(prompt="REV_UNRELATED", reviewer=reviewer)
    assert single["git_handoff"] and single["delivery"]["rounds"][0]["before"] == [{"label": "Verification", "red": True}]
    configure(configured, verify=h.CHECK, packs=[])
    print("✓ REV judged a check that was red before: approved with the reason and one flag; a check the change broke still counts", flush=True)
    print("✓ Fail-fast delivery, fabricated output, repair, historical patches, Live drive and conclusion", flush=True)

    # Only the host's ordered list and sealed rounds can back future exports.
    rid = repaired["id"]
    assert sql(f"SELECT git_handoff(r,c.project_id) FROM runs r JOIN conversations c ON r.conversation_id=c.id WHERE r.id='{rid}'") == "t"
    for drift in ("named_checks=jsonb_set(named_checks,'{0,script}','\"true\"')",
                  "delivery=delivery #- '{rounds,-1,checks,1}'",
                  "delivery=jsonb_set(delivery,'{rounds,-1,checks,0,tree}','\"wrong\"')"):
        assert sql(f"""BEGIN;
            UPDATE runs SET {drift} WHERE id='{rid}';
            SELECT git_handoff(r,c.project_id) FROM runs r JOIN conversations c ON r.conversation_id=c.id WHERE r.id='{rid}';
            ROLLBACK;""").splitlines()[-2] == "f"

    for script in ("subfloor-missing-tool", "echo changed >> calculator.py"):
        configure([step("Task", script), step("Must skip")])
        judged = run("verified", reviewer=reviewer)
        only, = judged["delivery"]["rounds"]
        receipts(only, ["Task", "Must skip"], "passed blocked skipped")
        assert only["check"] == "unavailable" and only["verdict"] == "approved"
        assert only["reviewer"]["provider"] == reviewer["provider"] and judged["git_handoff"]
        assert "changed" not in (Path(judged["worktree"]) / "calculator.py").read_text()
    configure([step("Types")], verify="false")
    receipts(run("failed"), ["Types"], "failed skipped")

    # Queued runs preserve the authorization captured at submission. An edit
    # and restore changes the revision, even on an otherwise identical target.
    # Two Asks hold both DEV seats of this small team, so the build waits.
    configure(names, verify=h.CHECK)
    busy = [api(path+"/runs", {"kind": "ask", "prompt": "Long running"}) for _ in range(2)]
    for turn in busy:
        h.await_input(turn)
    packet = dict(body, request_id=str(uuid.uuid4()), reviewer=reviewer)
    queued = api(path+"/runs", packet)
    until(lambda: sql(f"SELECT status||' '||coalesce(held,'') FROM runs WHERE id='{queued['id']}'")
          == "queued Waiting for a DEV seat")
    configure([step("Different")])
    assert api(path+"/runs", packet) == queued
    configure(names)
    for turn in busy:
        api("runs/"+turn["id"]+"/cancel", {})
    stale = h.wait_for(queued, "blocked")
    assert not stale["delivery"]["rounds"] and not stale["checks"]
    assert "Dev settings changed" in stale["progress"]
    assert json.loads(sql(f"SELECT named_checks FROM runs WHERE id='{queued['id']}'")) == names

    # A mixed-helper build can spend an additional minute. An identical
    # nonmixed Build should continue to learn only from its own cohort.
    helper = {"provider": "codex", "model": "mini", "effort": "low"}
    api(path+"/presets", {"role": "DEV", "workload": "quick", **helper})
    pinned = {"provider": "codex", "model": "lead", "effort": "medium"}
    selection = {**pinned, "workload": "quick", "expected": pinned, "expected_fallback": None}
    extras = dict(mixed_helpers=[{"workload": "quick", "expected": helper, "expected_fallback": None}])
    plain = run(selection=selection)
    mixed = run(selection=selection, prompt="MIXED-CALL", request_id=str(uuid.uuid4()), **extras)
    assert mixed["mixed_helpers"]["calls"][0]["status"] == "complete"
    assert mixed["timing"]["samples"] == plain["timing"]["samples"] == 0
    assert run(selection=selection)["timing"]["samples"] == 1
    print("✓ Proof drift, missing tools, mutation, replay, stale queue and helper timing cohorts", flush=True)

    peer = api(env, {"action": "register", "machine": {
        "kind": "tailscale", "name": "Dev guest", "platform": "linux",
        "address": "devbox", "runner": "runner-fixture"}})["id"]
    guest = h.state/"dev-home"
    config = h.state/"dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)
    subprocess.run(["scripts/subfloor-dev-runner", "--pair", peer],
                   env={"PATH": "/usr/bin:/bin", "HOME": str(guest)}, check=True)
    import testbox
    configure([], peer, verify=h.CHECK)
    assert testbox.designate(h, "devbox") == peer
    fresh_candidate(peer)
    isolated = """test -d .git
test ! -e "$TMPDIR/marker"
test ! -e "$HOME/marker"
touch "$TMPDIR/marker" "$HOME/marker"
echo checked-on-guest"""
    configure([step("Guest lint", isolated)], target=peer, verify=h.CHECK + "\n" + isolated, packs=["linux"])
    api(path, {**project, "target_id": machine}, status=400)
    good = run(reviewer=reviewer)
    only, = good["delivery"]["rounds"]
    receipts(only, ["Guest lint"], "passed passed")
    assert good["machine_id"] == peer and good["verification"].count("checked-on-guest") == 2
    assert not list((guest/".config"/"subfloor-next"/"drive-workspaces").iterdir())
    configure([step("Guest lint", "echo changed > calculator.py")], target=peer)
    changed = run("blocked")
    receipts(changed, ["Guest lint"], "passed blocked")
    config.unlink()
    # Both the explicit alias and the independent box route are down.
    (h.state/"fixture-boxes/no-ssh").touch()
    offline = run("verified", reviewer=reviewer)
    only, = offline["delivery"]["rounds"]
    receipts(only, ["Guest lint"], "blocked skipped")
    assert only["check"] == "unavailable" and only["verdict"] == "approved"
    (h.state/"fixture-boxes/no-ssh").unlink()
    assert "Local saved check" not in offline["verification"]
    print("✓ Paired guest, same candidate in separate workspaces, mutation and no local fallback", flush=True)

    # A private guest fixture sends a valid first result again for the
    # second command. A run and tree match alone cannot authorize a pass.
    h.stop()
    fake = h.state / "guest"
    fake.write_text('''#!/usr/bin/python3
import sys, json
from pathlib import Path
if sys.argv[1] == "-G":
    print("hostname devbox.example.ts.net")
    sys.exit(0)
request=json.loads(sys.stdin.buffer.readline())
sys.stdin.buffer.read()
state=Path(sys.argv[2]).parent
reply=dict(protocol=1, machine=request["machine"], platform="linux", tools=["linux"],
           ready=True, busy=False, pack_versions={"linux":1})
if not (state/"legacy").exists():
    reply.update(named_checks=1)
if request["operation"]=="verify":
    previous=state/"previous"
    if previous.exists():
        print(previous.read_text())
        sys.exit(0)
    reply.update(run=request["run"], tree=request["tree"], log="first check passed", passed=True,
                 code=0, unchanged=True, check_id=request["check_id"], project=request["project"])
    previous.write_text(json.dumps(reply))
print(json.dumps(reply))
''')
    fake.chmod(0o700)
    config.write_text("fixture only")
    config.chmod(0o600)
    h.env["SF_DEV_SSH"] = str(fake)
    h.launch()
    (h.state/"legacy").touch()
    receipts(run("blocked"), ["Guest lint"], "blocked skipped")
    assert not (h.state/"previous").exists()
    (h.state/"legacy").unlink()
    receipts(run("blocked"), ["Guest lint"], "passed blocked")
    configure([step("Wait", "sleep 30")], verify=h.CHECK)
    pending = api(path+"/runs", body)
    h.await_input(pending, lambda r: "configured checks" in r["progress"])
    api("runs/"+pending["id"]+"/cancel", {})
    assert not h.wait_for(pending, "cancelled")["checks"]
    interrupted = api(path+"/runs", {**body, "reviewer": reviewer})
    h.await_input(interrupted, lambda r: "configured checks" in r["progress"])
    configure([step("Replacement")])
    aborted = h.wait_for(interrupted, "blocked")
    assert not aborted["git_handoff"] and not aborted["delivery"]["rounds"][0].get("checks")
    # No clock ends a check, however long it runs.
    configure([step("Wait", "sleep 3")], verify="sleep 3")
    long = run(reviewer=reviewer)
    assert long["delivery"]["rounds"][0]["check"] == "passed"
    print("✓ Incompatible runners, repeated replies, cancellation and long checks", flush=True)
