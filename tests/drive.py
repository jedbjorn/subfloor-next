"""Run with tests/integration.py --drive. Only the disposable calculator is served."""
from pathlib import Path
import base64
import json
import os
import shutil
import subprocess
import sys
import time

import testbox
from waiting import until


# Exercise the candidate by making an actual HTTP request. The screenshot and
# transcript differ in the repair round even though the arithmetic stays green.
HTTP = r'''set -eu
test "$PWD" = /workspace
test "$HOME" = /home/subfloor
test -z "${SF_STATE+x}${CODEX_HOME+x}${SSH_AUTH_SOCK+x}"
test -d "$SF_PROOF_DIR"
test ! -e "$SF_PROOF_DIR/answer.png"
python3 -B - <<'SERVER' &
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path
from urllib.parse import urlsplit, parse_qs
from calculator import add
class App(BaseHTTPRequestHandler):
    def do_GET(self):
        params = parse_qs(urlsplit(self.path).query)
        if not params:
            self.send_error(404)
            return
        n = add(int(params["x"][0]), int(params["y"][0]))
        label = "Repaired" if Path("test_add.py").is_file() else "Original"
        self.send_response(200)
        self.send_header("Content-Type","text/html")
        self.end_headers()
        self.wfile.write(f"""<!doctype html><body style="font:30px sans-serif;padding:32px">
          <p>Calculator / {label}</p><h1>Live result: {n}</h1></body>""".encode())
HTTPServer(("127.0.0.1", 8090), App).serve_forever()
SERVER
server=$!
trap 'kill "$server" 2>/dev/null || true' EXIT
url='http://127.0.0.1:8090/add?x=2&y=3'
curl -fs --retry 5 --retry-connrefused --retry-delay 1 "$url" > "$TMPDIR/page"
grep -F 'Live result: 5' "$TMPDIR/page"
grep -F 'Calculator /' "$TMPDIR/page"
'''
FIREFOX = r'''
firefox --headless --window-size 720,320 --screenshot "$SF_PROOF_DIR/answer.png" "$url"
'''
SKIP = r'''
ln -s /etc/passwd "$SF_PROOF_DIR/link.jpg"
mkfifo "$SF_PROOF_DIR/pipe.png"
printf "<script>unsafe</script>" > "$SF_PROOF_DIR/fake.png"
truncate -s 9000000 "$SF_PROOF_DIR/large.webm"
mkdir "$SF_PROOF_DIR/nested"
'''
HAS_FIREFOX = bool(shutil.which("firefox", path="/usr/local/bin:/usr/bin:/bin"))

# Exercise compatibility and response validation without any SSH connection.
SSH = r'''#!/usr/bin/python3
import json, os, subprocess, sys
from pathlib import Path
state = Path(__file__).parent
if sys.argv[1:2] == ["-G"]:
    fixture = sys.argv[0] + ".fixture"
    os.execv(fixture, [fixture, *sys.argv[1:]])
request = sys.stdin.buffer.read()
header = json.loads(request.split(b"\n", 1)[0])
mode = (state / "runner-mode").read_text()
if header["operation"] in ("verify", "drive"):
    with (state / "runner-operations").open("a") as calls:
        calls.write(header["operation"] + "\n")
if (header["operation"], mode) in (("drive", "busy-example"),
                                  ("verify", "busy-direct-example"),
                                  ("status", "busy-opening-example")):
    print(json.dumps(dict(protocol=1, machine=header["machine"], platform="linux", busy=True, ready=False)))
    sys.exit(0)
payload = subprocess.check_output([sys.argv[0] + ".fixture", *sys.argv[1:]], input=request)
reply = json.loads(payload)
if mode == "old":
    reply.pop("live_drive")
elif header["operation"] == "drive":
    if mode == "mismatch":
        reply["round"] += 1
    elif mode == "missing":
        reply.pop("observation")
print(json.dumps(reply))
'''


def paired_recovery(home, machine, project, run, check):
    """Run the paired command directly with a disposable Linux account."""
    runner = "scripts/subfloor-dev-runner"
    scratch = home / ".config/subfloor-next/drive-workspaces"
    generic = home / "tmp"
    generic.mkdir()
    env = {"HOME": str(home), "PATH": os.environ["PATH"], "TMPDIR": str(generic)}
    status = {"protocol": 1, "machine": machine, "operation": "status"}

    def message(header, pack=b""):
        return json.dumps(header).encode() + b"\n" + pack

    def invoke(header=status, pack=b"", *, fail=False, command=(runner,)):
        result = subprocess.run(command, env=env, input=message(header, pack), capture_output=True, timeout=10)
        if fail:
            assert result.returncode and not result.stdout
            return
        assert result.returncode == 0, result.stderr
        return json.loads(result.stdout)

    available = invoke()
    assert available["ready"] and scratch.stat().st_mode & 0o777 == 0o700
    # Simulate low space only on the managed volume.
    low = """import runpy, shutil, sys
from pathlib import Path
from types import SimpleNamespace
root = Path.home() / ".config/subfloor-next/drive-workspaces"
shutil.disk_usage = lambda path: SimpleNamespace(free=0 if Path(path) == root else 2**30)
runpy.run_path(sys.argv.pop(), run_name="__main__")
"""
    assert not invoke(command=(sys.executable, "-I", "-c", low, runner))["ready"]

    outside = generic / "candidate-0_a12345"
    outside.mkdir(mode=0o700)
    saved = outside / "notes"
    saved.write_text("keep")
    scratch.rmdir()
    scratch.symlink_to(generic, target_is_directory=True)
    invoke(fail=True)
    assert saved.read_text() == "keep"
    scratch.unlink()
    assert invoke()["ready"]
    link = scratch / "candidate-0_a12345"
    link.symlink_to(outside, target_is_directory=True)
    unknown = scratch / "candidate-my-manual-copy"
    unknown.mkdir(mode=0o700)

    # Send the real earlier tree without launching a second daemon or using SSH.
    tree = run["delivery"]["rounds"][0]["tree"]
    pack = subprocess.check_output(["git", "pack-objects", "--stdout", "--revs", "--quiet", "--threads=1"],
                                   cwd=run["worktree"], input=(tree + "\n").encode(), env=env)
    verify = {**status, "operation": "verify", "packs": ["linux"], "project": project,
              "run": run["id"], "tree": tree, "script": check, "bytes": len(pack)}
    # Exit the fixture shell as soon as its parent goes away, even on failure.
    pause = check + '\npwd > "$TMPDIR/pending"\nfor i in $(seq 100); do test -d "/proc/$PPID" || exit; sleep .1; done'
    with subprocess.Popen([runner], env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
        try:
            child.stdin.write(message({**verify, "script": pause}, pack))
            child.stdin.close()
            until(lambda: any(scratch.glob("candidate-*/pending")) or child.poll() is not None)
            pending, = scratch.glob("candidate-*/pending")
            workspace = pending.parent / "workspace"
            assert Path(pending.read_text().strip()) == workspace
            assert "a + b" in (workspace / "calculator.py").read_text()
            busy = invoke()
            assert busy["busy"] and not busy["ready"] and pending.exists()
        finally:
            child.kill()
            child.wait(timeout=5)

    invoke({**status, "machine": "00000000-0000-0000-0000-000000000000"}, fail=True)
    assert pending.is_file()
    (workspace / "link").symlink_to(outside, target_is_directory=True)
    assert invoke()["ready"] and not pending.parent.exists()
    partial = scratch / "candidate-abcd1234"
    partial.mkdir(mode=0o700)
    (partial / "partial.png").write_bytes(b"partial")
    result = invoke(verify, pack)
    assert result["passed"] and result["unchanged"] and result["tree"] == tree
    if "postgres" in available["tools"]:
        # A long paired home can put the full socket name past the Linux limit.
        database = check + '''
test "$PGHOST" -ef "$TMPDIR"
psql -XAt -c 'SELECT current_database()'
psql "$DATABASE_URL" -XAt -c 'SELECT current_database()'
'''
        result = invoke({**verify, "packs": ["postgres"], "script": database}, pack)
        assert result["passed"] and result["log"].count("subfloor_test") == 2
    assert set(scratch.iterdir()) == {link, unknown} and link.is_symlink() and unknown.is_dir()
    assert saved.read_text() == "keep"
    link.unlink()
    unknown.rmdir()
    print("✓ Paired Linux recovery on status and check after SIGKILL, busy slot, private volume and links", flush=True)


def exercise(h, project):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    endpoint = url + "/environments"
    body = {"kind": "build", "prompt": "Exercise the calculator",
            "selection": {"provider": "claude", "workload": "medium", "model": "sonnet"},
            "reviewer": {"provider": "codex", "workload": "big", "model": "standard"},
            "live_drive": True}
    scratch = h.state / "drive-workspaces"

    def env(machine):
        return next(e for e in request(endpoint)["environments"] if e["id"] == machine)

    def state():
        return next(p for p in request("state")["projects"] if p["id"] == pid)

    def settings(machine, **extra):
        previous = env(machine)
        return {"action": "configure", "id": machine, "revision": previous["settings_revision"],
                "verify": h.CHECK, "activate": True, "packs": ["linux"], **extra}

    def launch(**extra):
        return request(url + "/runs", {**body, **extra})

    local = project["machine_id"]
    assert project["mode"] == "solo" and env(local)["live_drive"] == ""
    request(url + "/runs", body, status=400)
    first = state()["environment_revision"]
    bad = settings(local, live_drive="too long" * 2048)
    request(endpoint, bad, status=400)
    request(endpoint, settings(local, live_drive="nul\x00"), status=400)
    initial = settings(local, live_drive=HTTP, packs=[])
    request(endpoint, initial, remote=h.USER, status=403)
    request(endpoint, initial)
    request(endpoint, initial)  # The last save wins, also from an earlier read.
    changed = state()
    assert changed["environment_revision"] == first + 1 and changed["live_drive"] == HTTP.strip()
    request(endpoint, settings(local))  # older pack-only and project clients
    assert request(url, project)["live_drive"] == HTTP.strip()
    assert env(local)["live_drive"] == HTTP.strip()
    assert all(not p["live_drive"] for p in request("state")["projects"] if p["id"] != pid)
    assert request(endpoint + "/" + local + "/check", {})["observation"]["live_drive"]
    print("✓ Live drive is optional, project-admin scoped, revisioned and compatible with older edits", flush=True)

    direct = wait(launch(live_drive=False, reviewer=None), "verified")
    assert not direct["delivery"]
    quick = wait(h.cli("run", pid, "build", body["prompt"], "--live-drive",
                       "--provider", "claude", "--review-provider", "codex"), "verified")
    assert quick["delivery"]["repairs"] == 1
    first, = quick["delivery"]["rounds"]
    drive = first["drive"]
    assert drive["passed"] and not drive["proofs"] and not drive["omitted"]
    assert "Live result: 5" in drive["log"] and first["tree"] in drive["log"]
    assert "Private loopback" in drive["log"] and "0 accepted TCP" not in drive["log"]
    assert not list(scratch.iterdir())
    print("✓ Quick Solo interaction read the live candidate over private loopback, with transcript only", flush=True)

    def configure(script, machine=local):
        request(endpoint, settings(machine, live_drive=script))

    # The first proof's foreign key holds a lock on the run. Delay the second
    # insert across a monitor tick and bound a stalled commit as in --helpers.
    png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
    configure(HTTP + f'echo {png} | base64 -d | tee "$SF_PROOF_DIR/answer.png" > "$SF_PROOF_DIR/result.png"\n')
    sql("""CREATE FUNCTION pause_proof() RETURNS trigger LANGUAGE plpgsql AS $$
              BEGIN
                IF EXISTS (SELECT FROM outputs WHERE run_id=NEW.run_id AND drive_round=NEW.drive_round) THEN
                  SET LOCAL idle_in_transaction_session_timeout = '5s';
                  PERFORM pg_sleep(1);
                END IF;
                RETURN NEW;
              END $$;
           CREATE TRIGGER pause_proof BEFORE INSERT ON outputs
           FOR EACH ROW WHEN (NEW.drive_round = 1) EXECUTE FUNCTION pause_proof()""")
    try:
        row = wait(launch(prompt="REV_DRIVE"), "verified")
    finally:
        sql("DROP TRIGGER pause_proof ON outputs; DROP FUNCTION pause_proof()")
    proofs = row["delivery"]["rounds"][0]["drive"]["proofs"]
    assert sorted(p["name"] for p in proofs) == ["drive-1-answer.png", "drive-1-result.png"]
    assert all(request("outputs/" + p["id"], raw=True)[1] == base64.b64decode(png) for p in proofs)
    print("✓ Live drive committed both proofs while the delivery monitor checked the run", flush=True)

    def test_rounds(machine, **extra):
        configure(HTTP + (FIREFOX if HAS_FIREFOX else "") + SKIP, machine)
        row = wait(launch(prompt="REV_REPAIR" + (" REV_DRIVE" if HAS_FIREFOX else ""), **extra), "verified")
        assert row["machine_id"] == machine
        original, repaired = row["delivery"]["rounds"]
        assert original["tree"] != repaired["tree"]
        images = []
        for number, item in enumerate((original, repaired), 1):
            drive = item["drive"]
            assert drive["passed"] and drive["omitted"] and item["tree"] in drive["log"]
            for left in ("link.jpg (not a plain file)", "pipe.png (not a plain file)", "nested (not a plain file)",
                         "fake.png (no PNG, GIF, JPEG, WebP, MP4 or WebM)"):
                assert left in drive["log"].split("Not taken as proof: ")[1].split("\n")[0], drive["log"]
            label = "Original" if number == 1 else "Repaired"
            assert "Calculator / " + label in drive["log"]
            if not HAS_FIREFOX:
                assert not drive["proofs"]
                continue
            image, = drive["proofs"]
            assert image["kind"] == "image" and image["name"] == f"drive-{number}-answer.png"
            output = "outputs/" + image["id"]
            request(output, remote=h.USER, status=404)
            headers, data = request(output, raw=True)
            assert headers["content-type"] == "image/png" and data.startswith(b"\x89PNG")
            images.append(data)
            assert sql(f"""SELECT count(*) FROM outputs WHERE run_id='{row['id']}'
                AND id='{image['id']}' AND drive_round={number}
                AND expires_at BETWEEN now()+interval '71 hours' AND now()+interval '72 hours'""") == "1"
        if images:
            assert images[0] != images[1]
            proof = original["drive"]["proofs"][0]["id"]
            sql(f"UPDATE outputs SET expires_at=now()-interval '1 second' WHERE id='{proof}'")
            request("outputs/" + proof, status=410)
            assert request("outputs/" + repaired["drive"]["proofs"][0]["id"], raw=True)[1] == images[1]
            assert request("state?review=" + row["id"])["runs"][-1]["status"] == "verified"
        assert not list(scratch.iterdir())
        return row

    test_rounds(local)
    print("✓ Distinct candidate receipts after repair, unsupported media and links omitted" +
          (", real Firefox PNGs visible only to the operator and expiring independently" if HAS_FIREFOX
           else " (Firefox unavailable, image checks skipped)"), flush=True)

    if HAS_FIREFOX:
        configure(HTTP + FIREFOX)
        turn = launch(prompt="REV_DELAY REV_DRIVE")
        h.await_input(turn, lambda item: item["delivery"]["stage"] == "review")
        time.sleep(0.35)  # The fixture spends 1.5 seconds judging this round.
        sql(f"UPDATE outputs SET bytes=bytes || 'x'::bytea WHERE run_id='{turn['id']}' AND drive_round=1")
        stale = wait(turn, "blocked")
        assert "proof" in stale["progress"].lower(), stale["progress"]
        print("✓ A changed proof during judgment blocks approval, later expiry preserves a completed outcome", flush=True)

    for script, status in [("test -f calculator.py", "verified"), ("exit 1", "blocked")]:
        configure(script)
        drive = wait(launch(), status)["delivery"]["rounds"][0]["drive"]
        assert drive["passed"] == (status == "verified") and "no transcript or media" in drive["log"]

    # Stop after the result is durable but before the optional media commits.
    configure(f'echo {png} | base64 -d > "$SF_PROOF_DIR/answer.png"')
    sql("""CREATE FUNCTION pause_media() RETURNS trigger LANGUAGE plpgsql AS $$
           BEGIN PERFORM pg_sleep(4); RETURN NEW; END $$;
           CREATE TRIGGER pause_media BEFORE INSERT ON outputs
           FOR EACH ROW WHEN (NEW.drive_round = 1) EXECUTE FUNCTION pause_media()""")
    try:
        turn = launch()
        saved = h.await_input(turn, lambda r: r["delivery"]["rounds"] and r["delivery"]["rounds"][0].get("drive"))
        drive = saved["delivery"]["rounds"][0]["drive"]
        assert drive["passed"] and drive["omitted"] and not drive["proofs"]
        h.crash()
    finally:
        sql("DROP TRIGGER pause_media ON outputs; DROP FUNCTION pause_media()")
    h.launch()
    assert wait(turn, "verified")["delivery"]["rounds"][0]["drive"] == drive
    print("✓ Silent drive exits stand. Restart during media storage did not rerun a passing drive", flush=True)

    for script, reason in [("missing-drive-command", "unavailable"),
                           (HTTP + "echo mutation >> calculator.py\n", 'Project files changed: "calculator.py"')]:
        configure(script)
        failed = wait(launch(), "blocked")
        assert reason.lower() in failed["progress"].lower(), failed["progress"]
        assert failed["diff"] and not list(scratch.iterdir())
        assert "mutation" not in (Path(failed["worktree"]) / "calculator.py").read_text()
    print("✓ Unavailable command and mutating scenario blocked with original work preserved", flush=True)

    configure(HTTP + "exit 5\n")
    red = wait(launch(prompt="DRIVE_APPROVE_REFUSED Exercise the calculator"), "blocked")
    attempt, = red["delivery"]["rounds"]
    assert not attempt["drive"]["passed"] and "Live result: 5" in attempt["drive"]["log"]
    assert attempt["check"] == "passed" and attempt["verdict"] == "inconclusive" and not red["git_handoff"]
    assert red["delivery"]["stage"] == "blocked", red["delivery"]["stage"]
    reviews = sql(f"SELECT count(*) FROM model_usage WHERE run_id='{red['id']}' AND step IN ('review','recheck','recheck2')")
    assert reviews == "1", reviews
    print("✓ A failed interaction reaches REV: approve is refused at once and another mark stops delivery", flush=True)

    # Cancel or change the environment during a real exercise, then restart
    # with a leftover partial candidate. None of these should replay work.
    for stop in ("cancel", "stale"):
        slow = HTTP + "touch drive-in-progress\nsleep 120\n"
        configure(slow)
        turn = launch()
        h.await_input(turn, lambda _: bool(list(scratch.glob("candidate-*/checkout/drive-in-progress"))))
        if stop == "cancel":
            request("runs/" + turn["id"] + "/cancel", {})
            wait(turn, "cancelled")
        else:
            configure(HTTP)
            configure(slow)
            wait(turn, "blocked")
        assert not list(scratch.iterdir())
        assert sql(f"SELECT count(*) FROM outputs WHERE run_id='{turn['id']}' AND drive_round IS NOT NULL") == "0"
    h.stop()
    leftover = scratch / "candidate-P7zUx2"
    leftover.mkdir()
    (leftover / "partial.png").write_bytes(b"partial")
    temp = h.state.parent / "generic-tmp"
    temp.mkdir()
    unrelated = temp / "subfloor-q90Mxn"
    unrelated.mkdir()
    (unrelated / "notes").write_text("keep")
    h.env["TMPDIR"] = str(temp)
    h.launch()
    assert not list(scratch.iterdir())
    print("✓ Cancellation, target revision and restart clean temporary checkouts without publishing partial proof", flush=True)

    # Kill only this disposable daemon. TempDir destructors do not run.
    runner = h.state / "runner-scratch"
    assert runner.stat().st_mode & 0o777 == 0o700

    def interrupt(turn, staged):
        assert staged.is_file()
        h.daemon.kill()
        h.daemon.wait(timeout=10)
        assert staged.is_file()
        h.launch()
        # The interrupted step is a record of its own: the restart runs it
        # again from the worktree. Cancelling it then cleans up as before.
        resumed = f"SELECT count(*) FROM runs WHERE parent_run='{turn['id']}' AND restarts=1 AND status='running'"
        until(lambda: sql(resumed) == "1", "The interrupted step did not resume")
        request("runs/" + turn["id"] + "/cancel", {})
        row = wait(turn, "cancelled")
        assert not list(runner.iterdir()) and not list(scratch.iterdir())
        assert not (staged.exists() and staged.is_relative_to(runner)) and list(temp.glob("subfloor-*")) == [unrelated]
        assert (unrelated / "notes").read_text() == "keep"
        assert "a + b" in (Path(row["worktree"]) / "calculator.py").read_text()
        assert b"+    return a + b" in request("runs/" + turn["id"] + "/patch", raw=True)[1]
        return row

    request(endpoint, settings(local, live_drive=HTTP, verify=h.CHECK + "\ntest ! -e checking\ntouch checking\nsleep 120"))
    turn = launch()
    kept, marker = h.state / "kept-builds", "*/*/checkout/checking"
    h.await_input(turn, lambda _: any(kept.glob(marker)))
    # The folder stays for the next check, which runs only without this file.
    interrupt(turn, next(kept.glob(marker)))
    print("✓ Hard stop during verification leaves nothing for the next check to find, resumes the step and keeps the conversation edits and saved patch", flush=True)

    configure(HTTP + f'echo {png} | base64 -d > "$SF_PROOF_DIR/answer.png"\n')
    turn = launch(prompt="REV_DRIVE REV_WAIT")
    path = "work-*/proofs/drive-1-answer.png"
    active = h.await_input(turn, lambda r: r["delivery"]["stage"] == "review" and
                           any(runner.glob(path)) and len(list(runner.iterdir())) >= 3)
    staged = next(runner.glob(path))
    copy = staged.parent.parent
    assert copy.stat().st_mode & 0o777 == 0o700
    assert "a + b" in (copy / "candidate/calculator.py").read_text()
    assert "+    return a + b" in (copy / "changes.patch").read_text()
    # A second host must lose the lock before it can sweep a live review.
    second = subprocess.run(["scripts/subfloor", "serve"], env={**h.env, "SF_PORT": "0"},
                            capture_output=True, timeout=10)
    assert second.returncode and b"Subfloor is already running on this computer." in second.stderr
    assert staged.read_bytes() == base64.b64decode(png)
    row = interrupt(turn, staged)
    proof, = active["delivery"]["rounds"][0]["drive"]["proofs"]
    assert row["delivery"]["rounds"][0]["drive"]["proofs"] == [proof]
    output = "outputs/" + proof["id"]
    request(output, remote=h.USER, status=404)
    assert request(output, raw=True)[1] == base64.b64decode(png)
    sql(f"UPDATE outputs SET expires_at=now()-interval '1 second' WHERE id='{proof['id']}'")
    request(output, status=410)
    h.stop()
    h.launch()
    assert sql(f"SELECT bytes IS NULL FROM outputs WHERE id='{proof['id']}'") == "t"
    assert not list(runner.iterdir()) and not staged.exists()
    print("✓ Hard stop during REV removes staged proof, patch and code, resumes the review. Authorized proof survives until expiry", flush=True)

    remote = request(endpoint, {"action": "register", "machine": {
        "name": "Test dev", "kind": "tailscale", "platform": "linux",
        "address": "devbox", "runner": "runner-fixture"}})["id"]
    config = h.state / "dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)
    home = h.state / "dev-home"
    subprocess.run(["scripts/subfloor-dev-runner", "--pair", remote],
                   env={"PATH": os.environ["PATH"], "HOME": str(home)}, check=True)
    paired_recovery(home, remote, pid, quick, h.CHECK)
    assert testbox.designate(h, "devbox") == remote
    assert h.cli("env", "prepare-dev", pid, remote)["id"] == remote
    assert env(remote)["live_drive"] == ""
    assert request(endpoint + "/" + remote + "/check", {})["observation"]["live_drive"]
    request(url, {**project, "mode": "small"})
    team = test_rounds(remote, kind="sprint", planner=body["reviewer"])
    assert team["delivery"]["conclusion"]
    assert not list((home / ".config/subfloor-next/drive-workspaces").iterdir())
    assert state()["live_drive"] == env(remote)["live_drive"] != env(local)["live_drive"]
    print("✓ Paired Linux Team sprint checked both exact candidates and carried the repaired proof to PLN", flush=True)

    configure("python3 -B -c 'from calculator import add; print(add(2, 3))'", remote)
    h.stop()
    ssh = h.state / "fake-dev-ssh"
    ssh.write_text(SSH)
    ssh.chmod(0o700)
    ssh.with_suffix(".fixture").symlink_to(h.env["SF_DEV_SSH"])
    h.env["SF_DEV_SSH"] = str(ssh)
    mode = h.state / "runner-mode"
    mode.write_text("old")
    h.launch()
    old = wait(launch(), "blocked")
    assert old["diff"] and "Live drive" in old["progress"], old["progress"]
    candidate, = old["delivery"]["rounds"]
    assert candidate["check"] == "passed" and not candidate["drive"] and not old["git_handoff"]
    wait(launch(live_drive=False, reviewer=None), "verified")
    for case in ("missing", "mismatch"):
        mode.write_text(case)
        stopped = wait(launch(), "blocked")
        assert "Live drive" in stopped["progress"]
        assert not stopped["delivery"]["rounds"][0]["drive"]
    # Report busy only when the drive dispatches, after the preceding
    # status probe and verification have succeeded. Resume only the drive.
    calls = h.state / "runner-operations"
    calls.write_text("")
    mode.write_text("busy-example")
    turn = launch()
    key = turn["id"]
    step = (f"FROM runs WHERE parent_run='{key}' AND step='check'")
    until(lambda: sql(f"SELECT count(*) {step} AND status='queued' AND machine_wait_since IS NOT NULL") == "1",
          "the busy live drive to queue its step")
    assert sql(f"SELECT tries {step}") == "0"
    assert sql(f"SELECT delivery#>>'{{rounds,0,check}}' FROM runs WHERE id='{key}'") == "passed"
    sql(f"UPDATE runs SET machine_wait_since=now()-interval '16 minutes' WHERE parent_run='{key}' AND step='check'")
    assert any(item["id"] == key and item.get("machine_wait") for item in request("check-in")["questions"])
    mode.write_text("example-ready")
    saved = wait(turn, "verified", timeout=60)
    assert saved["delivery"]["rounds"][0]["drive"]["passed"]
    assert calls.read_text().splitlines().count("verify") == 1
    assert sql(f"SELECT count(*) {step} AND machine_wait_since IS NULL AND tries=0") == "1"
    mode.write_text("busy-direct-example")
    plain = launch(live_drive=False, reviewer=None)
    key = plain["id"]
    pending = f"FROM runs WHERE id='{key}' AND machine_wait_since IS NOT NULL AND direct_candidate IS NOT NULL"
    checkpoint = until(lambda: sql(f"SELECT direct_candidate::text {pending}"),
                       "the direct Build to save its answer and patch before waiting")
    checkpoint = json.loads(checkpoint)
    assert checkpoint["answer"] and checkpoint["diff"]
    stamp = sql(f"SELECT machine_wait_since::text {pending}")
    h.crash()
    h.launch()
    assert sql(f"SELECT machine_wait_since::text {pending}") == stamp
    mode.write_text("example-ready")
    saved = wait(plain, "verified", timeout=60)
    assert checkpoint["answer"].strip() in saved["answer"] and checkpoint["diff"] == saved["diff"]
    assert sql(f"SELECT direct_candidate IS NULL AND machine_wait_since IS NULL FROM runs WHERE id='{key}'") == "t"

    mode.write_text("busy-opening-example")
    planned = launch(kind="sprint", planner=body["reviewer"], prompt="PLN_BUSY_BOX Exercise the calculator")
    key = planned["id"]
    steps = f"FROM runs WHERE parent_run='{key}'"
    until(lambda: sql(f"SELECT count(*) {steps} AND step='develop'") != "0",
          "development to start while the readiness probe reports a busy box")
    assert sql(f"SELECT count(*) {steps} AND step='plan' AND machine_wait_since IS NOT NULL") == "0"
    mode.write_text("example-ready")
    assert wait(planned, "verified", timeout=90)["delivery"]["conclusion"]
    print("✓ Busy verification preserves the Build across restart. Planning starts on a busy box and the saved live drive resumes without spending a try.", flush=True)
    print("✓ Older runner still verifies ordinary builds. Missing and mismatched observations cannot pass", flush=True)


def thinking(h, project):
    """What the page shows while an agent works."""
    pid = project["id"]
    url = "projects/" + pid
    h.request(url, {**project, "mode": "small"})
    target = next(e for e in h.request(url + "/environments")["environments"] if e["id"] == project["machine_id"])
    h.request(url + "/environments", {"action": "configure", "id": target["id"],
              "revision": target["settings_revision"], "activate": True, "packs": [],
              "verify": "sleep 1.5\n" + h.CHECK, "live_drive": "sleep 1\n" + HTTP})
    # The page shows a build queued behind one running turn.
    h.request("server/turns", {"turns": 1})
    subprocess.run(["node", "tests/thinking.mjs", str(h.port), pid], check=True)
