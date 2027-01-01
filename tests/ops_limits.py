"""What DevOps does by itself, what needs the owner's tap, and what another
admin's DevOps reaches: integration.py --ops-limits. Fake harness, tailnet,
SSH and boxes only. Access is tested with other people's own requests."""
import base64
import hashlib
import json
import os
from pathlib import Path
import subprocess
import time
import uuid

from fixture_marks import halted
import ops_admin
import ops_fleet
import testbox
from waiting import ended, until

BENCH = "bench.example.ts.net"
STUDIO = "studio.example.ts.net"
APPROVED = 'I approved the connection to "bench". Enroll it, check it, and go on with what it was for.'
THIRD = "third@example.test"
KEYS = ["ssh-ed25519 " + base64.b64encode(b"\0\0\0\x0bssh-ed25519\0\0\0 " + bytes([n]) * 32).decode() for n in (1, 2)]

# Turns the owner did not write follow another label. Such a plan is named by
# words its task contains.
LABELS = r'''
for label in ("Current task (from the server, not the owner):\n", "Current role message (from a role, not the operator):\n"):
    if label in prompt:
        request = prompt.rsplit(label, 1)[1]
        saved = Path(__file__).with_name("fleet-plans.json")
        request = next((k for k in json.loads(saved.read_text()) if k.startswith("~") and k[1:] in request), request)
'''

# One dev machine: what the server's SSH client was told, then the command in
# a folder that acts as the account's home.
SSH = r'''#!/usr/bin/python3 -I
import json, os, sys
from pathlib import Path
here = Path(__file__).parent
args = sys.argv[1:]
with (here / "ssh.log").open("a") as log:
    log.write(json.dumps(args) + "\n")
option = lambda name: next((a.split("=", 1)[1] for a in args if a.startswith("-o" + name + "=")), "")
known = Path(option("UserKnownHostsFile")).read_text().split(" ", 1)
assert args[:2] == ["-F", "none"] and option("StrictHostKeyChecking") == "yes"
assert option("GlobalKnownHostsFile") == "/dev/null" and option("HostKeyAlias") == known[0]
if known[1].strip() != (here / "hostkey").read_text().strip():
    sys.exit("Host key verification failed.")
identity = Path(option("IdentityFile"))
assert identity.stat().st_mode & 0o077 == 0 and option("User") == "sfdev"
if known[0] == "STUDIO":
    os.execv("/usr/bin/python3", ["/usr/bin/python3", "-I", "@ROOT@/tests/fixture_windows_runner.py",
                                  "@ROOT@/scripts/subfloor-dev-runner", str(here / "studio"), str(here / "studio.log")])
os.environ.update(HOME=str(here / "guest"), PATH="/usr/bin:/bin")
os.execv("/bin/sh", ["/bin/sh", "-c", args[-1]])
'''
SCAN = '''#!/bin/sh
here=$(dirname "$0")
echo "$*" >> "$here/scan.log"
echo "# comment"
echo "host $(cat "$here/hostkey")"
'''


def install(h):
    ops_fleet.install(h)
    fake = Path(h.env["SF_CODEX"])
    ops_admin.private_copy(fake, fake, 'answers = Path(os.environ["CODEX_HOME"]) / "ops-answers.json"', LABELS)
    folder = h.state.parent / "bench"
    (folder / "guest").mkdir(parents=True, mode=0o700)
    for name, body in (("ssh", SSH), ("scan", SCAN)):
        (folder / name).write_text(body.replace("STUDIO", STUDIO).replace("@ROOT@", str(h.ROOT)))
        (folder / name).chmod(0o700)
    (folder / "hostkey").write_text(KEYS[0])
    status = h.state.parent / "testbox/status.json"
    net = json.loads(status.read_text())
    net["Peer"]["bench"] = {"ID": "node-bench", "HostName": "bench", "DNSName": BENCH + ".", "OS": "linux", "Tags": ["tag:sf-test"],
                            "Online": True, "TailscaleIPs": ["100.64.0.9"]}
    status.write_text(json.dumps(net))
    h.env.update(SF_DEV_SSH=str(folder / "ssh"), SF_SSH_KEYSCAN=str(folder / "scan"))


class Ops:
    """The scripted DevOps, asked as any person."""
    def __init__(self, h):
        self.h, self.plans = h, {}
        self.log = h.fixture_home / "fleet-calls.jsonl"

    def plan(self, request, *steps, **more):
        self.plans[request] = {"steps": list(steps), **more}
        (self.h.fixture_home / "fleet-plans.json").write_text(json.dumps(self.plans))

    def forget(self, request):
        """The next turn with this plan starts at its first step."""
        rows = [r for r in self.calls() if r["request"] != request]
        self.log.write_text("".join(json.dumps(r) + "\n" for r in rows))

    def calls(self, request=None):
        rows = [json.loads(s) for s in self.log.read_text().splitlines()] if self.log.exists() else []
        return [r for r in rows if request is None or r["request"] == request]

    def picture(self, request):
        return json.loads(self.calls(request)[-1]["prompt"].rsplit("Current inventory\n", 1)[1].splitlines()[0])

    def page(self, cid=None, remote=None, project=None, status=200):
        query = "&".join(f"{k}={v}" for k, v in (("project", project), ("conversation_id", cid)) if v)
        return self.h.request("ops" + ("?" + query if query else ""), remote=remote, status=status)

    def send(self, prompt, remote=None, status=200, **more):
        return self.h.request("ops/runs", {"prompt": prompt, "request_id": str(uuid.uuid4()), **more},
                              remote=remote, status=status)

    def wait(self, run, expected="complete", remote=None, project=None):
        row = ended(lambda: next(t for t in self.page(run["conversation_id"], remote, project)["turns"] if t["id"] == run["id"]))
        if expected == "refused":
            return halted(row)
        assert row["status"] == expected, row
        return row

    def ask(self, prompt, *steps, expected="complete", remote=None, **more):
        self.plan(prompt, *steps)
        return self.wait(self.send(prompt, remote, **more), expected, remote, more.get("project"))

    def woken(self, cause, count=1):
        """The latest turn something other than the owner started."""
        def rows():
            return json.loads(self.h.sql(f"""SELECT coalesce(json_agg(x),'[]') FROM (
                SELECT r.id,r.conversation_id,r.status,r.answer,r.prompt FROM ops_requests q JOIN runs r ON r.id=q.run_id
                WHERE q.started_by='{cause}' ORDER BY r.created_at) x"""))
        return until(lambda: len(found := rows()) >= count and found[-1]["status"] not in ("queued", "running") and found[-1],
                     lambda: (cause, rows()), 60)

    def after(self, done):
        """The turn that follows this one in its chat, once it has ended."""
        return until(lambda: (turn := self.page(done["conversation_id"])["turns"][-1])["id"] != done["id"]
                     and turn["status"] not in ("queued", "running") and turn, "the turn after " + done["id"], 60)


def notes(h):
    return {(i["area"], i["source"]) for i in h.request("attention")["items"]}


def exercise(h):
    root = h.repo
    api, sql = h.request, h.sql
    ops = Ops(h)
    fallback(h, ops)
    trust(h, ops)
    windows(h, ops)
    project = api("projects", {"name": "Calculator", "path": str(root), "verify": h.CHECK})
    path = root.parent / "fresh"
    fresh = api("projects", {"path": str(path), "create": True})
    api("projects/" + fresh["id"], {**fresh, "name": "Invoices"})
    h.membership("projects/" + project["id"], project["id"])
    api(f"projects/{project['id']}/members", {"login": h.USER, "role": "admin"})
    box = boxes(h, ops, project, fresh)
    asked(h, ops, project, fresh, box)
    admins(h, ops, project, fresh, box)


def fallback(h, ops, browser=False):
    # This suite uses the host default. Give one existing chat the pair
    # a DevOps role default would supply, without changing the others.
    seed = ops.ask("Check the lead", "Ready.")
    primary = {"provider": "claude", "model": "sonnet", "effort": "high"}
    other = {"provider": "codex", "model": "standard", "effort": None}
    policy = json.dumps({"primary": primary, "fallback": {**other, "allow_unknown": True}})
    h.sql(f"UPDATE runs SET lead_policy='{policy}' WHERE id='{seed['id']}'")
    prompt = "LIMIT_TURN What is running?"
    ops.plan(prompt, "Nothing is running.")
    cid = seed["conversation_id"]
    closed = ops.send("LIMIT_TURN Pause this request", conversation_id=cid)
    assert ops.wait(closed, "blocked")["limited"]["offer"] == other
    if browser:
        subprocess.run(["node", "tests/resume.mjs", str(h.port), "ops", cid, "Close"], check=True)
    else:
        h.request(f"runs/{closed['id']}/limit", {"choice": "close"})
    left = ops.wait(closed, "blocked")
    assert not left["resume_ms"] and left["limited"]["choice"] == "close"
    assert h.sql(f"SELECT closed_at IS NULL FROM conversations WHERE id='{cid}'") == "t"
    assert next(c for c in ops.page(cid)["conversations"] if c["id"] == cid)["paused"]
    assert not ops.calls("LIMIT_TURN Pause this request")
    # Still limited: sending again asks again.
    run = ops.send(prompt, conversation_id=cid)
    paused = ops.wait(run, "blocked")
    assert paused["resume_ms"] and paused["limited"]["offer"] == other and not ops.calls(prompt)
    if browser:
        subprocess.run(["node", "tests/resume.mjs", str(h.port), "ops", cid, "Continue"], check=True)
    else:
        h.request(f"runs/{run['id']}/limit", {"choice": "continue", "pick": other})
    done = ops.wait(run)
    assert done["lead"] == other and done["route_reason"] == "switched by you" and len(ops.calls(prompt)) == 1
    h.sql("UPDATE rate_windows SET reset_at=1 WHERE login='local'")
    after = ops.ask("Keep going", "Still here.", conversation_id=cid)
    assert after["model"] == "standard" and after["provider"] == "codex"
    print("✓ DevOps sends nothing before Continue and stays on the chosen fallback after reset", flush=True)


def trust(h, ops):
    api, sql = h.request, h.sql
    folder, state = h.state.parent / "bench", h.state
    entries = state / "trusted-devices"
    shown = "SHA256:" + base64.b64encode(hashlib.sha256(
        base64.b64decode(KEYS[0].split()[1])).digest()).decode().rstrip("=")

    propose = {"action": "trust_device", "device": "#bench", "account": "sfdev"}
    for account in ("root", "Administrator", "sfdev\n    ProxyCommand x", "-oX"):
        ops.ask("Set up Bench as " + json.dumps(account), {**propose, "account": account}, expected="refused")
    ops.ask("Set up the release box", {**propose, "device": "#prodbox"}, expected="refused")
    assert not api("trust")["devices"]
    done = ops.ask("Set up Bench for checks", propose, "Approve the connection to bench here and I go on.")
    assert shown in done["answer"] and "Asked the owner to approve" in done["answer"], done
    device, = api("trust")["devices"]
    assert device["state"] == "pending" and device["fingerprint"] == shown and device["account"] == "sfdev"
    # The host read the key at the device's tailnet address, by itself.
    assert "100.64.0.9" in (folder / "scan.log").read_text()
    assert ("devops", "trust-approval") in notes(h)

    # A proposal gives access to nothing: no entry, no connection, no target.
    assert not list(entries.iterdir()) and not (folder / "ssh.log").exists()
    early = ops.ask("Enroll bench before anyone approved", {"action": "enroll", "target": "@bench"}, expected="refused")
    assert not list(entries.iterdir()) and not (folder / "ssh.log").exists(), early
    # Nor can an operation approve it.
    for op in ({"action": "approve_device", "device": "#bench"}, {**propose, "approved": True},
               {**propose, "host_key": KEYS[0]}):
        ops.ask("Approve it yourself " + json.dumps(op), op, expected="refused")
    one = "trust/" + device["id"]
    approve = {"action": "approve", "fingerprint": shown}
    for remote in (h.USER, THIRD):
        api("trust", remote=remote, status=403)
        api(one, approve, remote=remote, status=403)
    # Only what the owner saw: another fingerprint, another key or a machine
    # that lost its tag is not approved.
    api(one, {**approve, "fingerprint": "SHA256:" + "A" * 43}, status=409)
    api(one, {"action": "approve"}, status=422, raw=True)
    (folder / "hostkey").write_text(KEYS[1])
    assert "another host key" in api(one, approve, status=409)["error"]
    (folder / "hostkey").write_text(KEYS[0])
    net = state.parent / "testbox/status.json"
    before = net.read_text()
    changed = json.loads(before)
    changed["Peer"]["bench"]["Tags"].append("tag:prod")
    net.write_text(json.dumps(changed))
    api(one, approve, status=409)
    net.write_text(before)
    testbox.discovered(h, BENCH)
    assert not list(entries.iterdir()) and api("trust")["devices"][0]["state"] == "pending"

    # The tap: DevOps goes on by itself in the same chat, pairs and checks.
    ops.plan(APPROVED, {"action": "enroll", "target": "@bench"},
             {"action": "check", "target": "@bench"}, "bench is ready.")
    api(one, approve)
    turn = ops.after(done)
    assert turn["status"] == "complete" and turn["answer"].endswith("bench is ready."), turn
    machine = sql("SELECT id FROM dev_machines WHERE lower(address)='%s'" % BENCH)
    pairing = folder / "guest/.config/subfloor-next/dev-machine"
    assert pairing.read_text().strip() == machine
    files = sorted(entries.iterdir())
    assert len(files) == 2 and all(f.stat().st_mode & 0o777 == 0o600 for f in files)
    assert entries.stat().st_mode & 0o777 == 0o700
    assert api("trust")["devices"][0]["state"] == "approved" and ("devops", "trust-approval") not in notes(h)
    api(one, approve, status=409)
    # What the model reads has the name, never the connection.
    for call in ops.calls():
        for secret in (BENCH, "IdentityFile", str(state), "id_ed25519"):
            assert secret not in call["prompt"], secret
    # A machine that shows another key later is refused by the SSH client.
    (folder / "hostkey").write_text(KEYS[1])
    other = ops.ask("Check bench with its new key", {"action": "check", "target": "@bench"}, expected="refused")
    assert "host key" in other["answer"] and "authorized_keys" in other["answer"], other
    (folder / "hostkey").write_text(KEYS[0])
    # It holds across a restart, and the owner can take it back.
    h.stop()
    h.launch()
    ops.ask("Check bench again", {"action": "check", "target": "@bench"}, "Checked.")
    assert next(t for t in ops.picture("Check bench again")["targets"] if t["label"] == "bench")["trusted"]
    calls = len((folder / "ssh.log").read_text().splitlines())
    api(one, {"action": "remove"}, remote=h.USER, status=403)
    api(one, {"action": "remove"})
    assert not list(entries.iterdir()) and not api("trust")["devices"]
    untrusted = ops.ask("Check bench once more", {"action": "check", "target": "@bench"}, expected="refused")
    assert "paired runner" in untrusted["answer"] and "approve" not in untrusted["answer"]
    assert not next(t for t in ops.picture("Check bench once more")["targets"] if t.get("name") == "bench")["trusted"]
    assert len((folder / "ssh.log").read_text().splitlines()) == calls, "no connection without the entry"
    # Declined, nothing is left, not even what an approval that did not finish wrote.
    ops.ask("Set up Bench, then leave it", propose, "Approve it.")
    waiting = api("trust")["devices"][0]["id"]
    for name in (waiting, waiting + ".known-host"):
        (entries / name).touch(0o600)
    api("trust/" + waiting, {"action": "decline"})
    assert not list(entries.iterdir()) and not api("trust")["devices"]
    # Approved again, it is the machine it was. So is a device added without a connection.
    for again in ("Set up Bench once more", "Set up the added Bench"):
        if "added" in again:
            api("trust/" + api("trust")["devices"][0]["id"], {"action": "remove"})
            sql(f"UPDATE dev_machines SET runner='',revision=revision+1 WHERE id='{machine}'")
        proposed = ops.ask(again, propose, "Approve it.")
        ops.forget(APPROVED)
        api("trust/" + api("trust")["devices"][0]["id"], approve)
        turn = ops.after(proposed)
        assert turn["status"] == "complete" and turn["answer"].endswith("bench is ready."), turn
        assert sql("SELECT string_agg(id::text,',') FROM dev_machines WHERE lower(address)='%s'" % BENCH) == machine
    print("✓ DevOps proposes a machine, only the owner's tap on the shown host key connects it, then it is set up by itself",
          flush=True)


def windows(h, ops):
    """A tagged Windows machine has no shared route. The owner's approval is its only way in."""
    api, sql = h.request, h.sql
    status = h.state.parent / "testbox/status.json"
    before = status.read_text()
    net = json.loads(before)
    net["Peer"]["studio"] = {"ID": "node-studio", "HostName": "studio", "DNSName": STUDIO + ".", "OS": "windows",
                             "Tags": ["tag:sf-test"], "Online": True, "TailscaleIPs": ["100.64.0.10"]}
    status.write_text(json.dumps(net))
    machine = testbox.discovered(h, STUDIO)
    subprocess.run(["scripts/subfloor-dev-runner", "--pair", machine], check=True, capture_output=True,
                   env={"PATH": os.environ["PATH"], "HOME": str(h.state.parent / "bench/studio")})
    record = lambda: sql(f"SELECT state,revision,look,upkeep FROM test_boxes WHERE machine_id='{machine}'")
    direct = "Use run_on_machine and windows_desktop directly on Windows pool machines."
    seen = record()
    for task in ("prepare", "check", "recheck"):
        said = ops.ask("Studio: " + task, {"action": "test_box", "target": "@studio", "do": task}, expected="refused")
        assert direct in said["answer"], said
    assert record() == seen and seen.startswith("idle|")

    approved = APPROVED.replace("bench", "studio")
    ops.plan(approved, {"action": "enroll", "target": "@studio"}, {"action": "check", "target": "@studio"}, "studio is ready.")
    # First with what a prepare over the shared route once left, then blank.
    for left in ("marked", "blank"):
        if left == "marked":
            sql(f"""UPDATE test_boxes SET state='needs_look',revision=revision+1,look='{{"reason":"setup","upkeep":"prepare",
                    "at":1,"repair":"blocked","login_refused":true,"note":"The test box refused the connection. Check its Tailscale SSH rule and account."}}'
                    WHERE machine_id='{machine}'""")
        done = ops.ask(f"Set up Studio, {left}", {"action": "trust_device", "device": "#studio", "account": "sfdev"}, "Approve it.")
        ops.forget(approved)
        device = next(d for d in api("trust")["devices"] if d["name"] == "studio")
        api("trust/" + device["id"], {"action": "approve", "fingerprint": device["fingerprint"]})
        turn = ops.after(done)
        assert turn["status"] == "complete" and turn["answer"].endswith("studio is ready."), turn
        assert sql(f"SELECT runner<>'' FROM dev_machines WHERE id='{machine}'") == "t" and record().startswith("idle|")
        assert not sql(f"SELECT 1 FROM box_leases WHERE machine_id='{machine}'")
        said = ops.ask(f"Prepare Studio, {left}", {"action": "test_box", "target": "@studio", "do": "prepare"}, expected="refused")
        assert direct in said["answer"], said
        api("trust/" + device["id"], {"action": "remove"})
        sql(f"UPDATE dev_machines SET runner='',revision=revision+1 WHERE id='{machine}'")
    status.write_text(before)
    until(lambda: sql(f"SELECT live FROM test_boxes WHERE machine_id='{machine}'") == "f", "Studio to leave the tailnet")
    print("✓ A Windows machine is enrolled over the approved connection, marked or blank, and never over the shared route",
          flush=True)


def boxes(h, ops, project, fresh):
    """Residual findings wait for the owner, who can ask DevOps for help."""
    api, sql = h.request, h.sql
    machine = testbox.discovered(h, testbox.BOX)
    sql(f"UPDATE dev_machines SET name='Test box' WHERE id='{machine}'")
    api(f"machines/{machine}/test-box", {"revision": 1})
    box = testbox.Box(h, machine, project["id"], fresh["id"])
    accept = f"machines/{machine}/test-box/accept"

    def finding(source):
        state = box.owner()["box"]
        assert state["state"] == "needs_look" and not state.get("devops"), state
        assert "devops" not in state["look"]
        items = [i["level"] for i in api("attention")["items"] if i["area"] == "server" and i["source"] == source]
        assert items == ["red"], items
        assert not any(i["source"] == source for i in api("attention", remote=h.USER)["items"])
        assert sql("SELECT count(*) FROM ops_requests WHERE started_by='box'") == "0"
        return state["revision"]

    before = sql("SELECT count(*) FROM ops_requests")
    dirty(h, box)
    time.sleep(3)  # let the duty scan see this finding
    revision = finding("test-box-changes")
    assert sql("SELECT count(*) FROM ops_requests") == before
    assert (box.root / "opt/left").is_dir()

    # A running sprint needs the guest for a later check. Recovery can run
    # while that sprint waits, but must respect an active setup reservation.
    sprint = sql(f"""WITH chat AS (INSERT INTO conversations(project_id,owner_login,title,role)
                          VALUES ('{box.pid}','local','Pending check','DEV') RETURNING id)
                     INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify,machine_id)
                          SELECT id,'sprint','Pending check','running',now(),'Test box','','{machine}' FROM chat
                          RETURNING id""").splitlines()[0]
    sql(f"UPDATE machine_maintenance SET setup_until=now()+interval '5 minutes' WHERE machine_id='{machine}'")
    wait = {"action": "wait", "target": "@Test box"}
    inspect = {"action": "box_command", "target": "@Test box", "command": 'ls "$SF_BOX_ROOT/opt"'}
    remove = {"action": "box_command", "target": "@Test box", "command": 'rmdir "$SF_BOX_ROOT/opt/left"'}
    recheck = {"action": "test_box", "target": "@Test box", "do": "recheck"}
    prompt = "Check /opt/left on Test box and remove the empty directory."
    ops.plan(prompt, wait, inspect, remove, recheck, "Test box is back in use.")
    run = ops.send(prompt)
    until(lambda: "to be free" in sql(f"SELECT progress FROM runs WHERE id='{run['id']}'"),
              "the owner's cleanup to wait for setup")
    assert sql(f"SELECT started_by FROM ops_requests WHERE run_id='{run['id']}'") == "owner"
    api(accept, {"revision": revision}, status=409)
    assert (box.root / "opt/left").is_dir()
    sql(f"UPDATE machine_maintenance SET setup_until='-infinity' WHERE machine_id='{machine}'")
    turn = ops.wait(run)
    assert "needs a look before its next use" in turn["answer"] and "Done.\nleft\n" in turn["answer"], turn
    assert turn["answer"].endswith("back in use.") and not (box.root / "opt/left").exists()
    assert box.owner()["box"]["state"] == "idle"
    assert ("server", "test-box-changes") not in notes(h)
    assert sql(f"SELECT status FROM runs WHERE id='{sprint}'") == "running"
    ran = sql(f"SELECT count(*) FROM machine_commands WHERE machine_id='{machine}'")
    assert ran == "2", ran

    # A normal drain on a clean machine still waits for the sprint itself.
    ops.plan("Wait after cleanup", wait, "Free.")
    run = ops.send("Wait after cleanup")
    until(lambda: "to be free" in sql(f"SELECT progress FROM runs WHERE id='{run['id']}'"), "a normal drain")
    sql(f"UPDATE runs SET status='failed',finished_at=now() WHERE id='{sprint}'")
    assert "is free now" in ops.wait(run)["answer"]
    print("✓ Residue raised one private item and no turn. Owner-requested cleanup waited for setup and verified the result.", flush=True)

    # A chat answer cannot certify cleanup. The same issue stays open until
    # an owner check passes, and the next idle command is recorded.
    dirty(h, box)
    revision = finding("test-box-changes")
    ops.ask("What was left on Test box?", "I could not tell who owns the remaining directory.")
    assert finding("test-box-changes") == revision
    (box.root / "opt/left").rmdir()
    api(accept, {"revision": revision})
    ops.ask("Run a command on the idle box", {"action": "box_command", "target": "@Test box", "command": "id"},
            "The box is idle.")
    assert sql(f"SELECT count(*) FROM machine_commands WHERE machine_id='{machine}'") == "3"

    # A saved sign-in is also for the owner alone.
    dirty(h, box, credentials=True)
    revision = finding("test-box-credentials")
    (box.root / "opt/left").rmdir()
    (box.home / ".netrc").unlink()
    api(accept, {"revision": revision}, status=409)
    assert api(f"machines/{machine}/test-box/recheck", {"revision": revision})["ok"]
    assert ("server", "test-box-credentials") not in notes(h)

    # The reservation covers preflight, before a command record exists.
    dirty(h, box)
    revision = finding("test-box-changes")
    prompt = "Remove the verified empty directory on Test box and recheck."
    ops.plan(prompt, remove, recheck, "Back in use.", hold=True)
    run = ops.send(prompt)
    until((h.fixture_home / "fleet-held").exists, "the owner-requested cleanup")
    rows = (h.ROOT / "src/scheduler.rs").read_text().split('const SNAPSHOT: &str = "', 1)[1].split('";', 1)[0]
    assert sql(f"SELECT s.class FROM ({rows}) s WHERE s.id='{run['id']}'") == "0"
    gate = box.folder / "hold-status"
    gate.touch()
    (h.fixture_home / "fleet-release").touch()
    try:
        until(gate.read_text, "the command preflight")
        # An accept waits for the command and takes nothing meanwhile.
        try:
            api(accept, {"revision": revision}, timeout=1)
            raise AssertionError("accepted during a command")
        except TimeoutError:
            assert box.owner()["box"]["state"] == "needs_look"
        assert not box.lease() and (box.root / "opt/left").is_dir()
    finally:
        gate.unlink(missing_ok=True)
    assert ops.wait(run)["answer"].endswith("Back in use.") and box.owner()["box"]["state"] == "idle"
    (h.fixture_home / "fleet-release").unlink()
    assert sql("SELECT count(*) FROM ops_requests WHERE started_by='box'") == "0"
    print("✓ Owner help kept the command exclusive. Only a verified check cleared the finding.", flush=True)
    return box


def dirty(h, box, credentials=False):
    """A finished run's box as the release left it, with the change really there."""
    (box.root / "opt/left").mkdir()
    if credentials:
        (box.home / ".netrc").write_text("machine example.test login a password b\n")
    look = {"reason": "credentials" if credentials else "changes", "residue": ["File added: /opt/left"], "more": 0,
            **({"credentials": ["~/.netrc"]} if credentials else {}), "note": None}
    h.sql(f"UPDATE test_boxes SET state='needs_look',look='{json.dumps(look)}'::jsonb,revision=revision+1 "
          f"WHERE machine_id='{box.machine}'")


def asked(h, ops, project, fresh, box):
    """A role or a project asked, not the owner: what can be undone is done."""
    api, sql = h.request, h.sql
    pid = project["id"]
    env = f"projects/{pid}/environments"
    assert box.machine not in [e["id"] for e in api(env)["environments"]]
    # Neither a guest fault nor a dedicated machine request starts a chat.
    broken = testbox.discovered(h, testbox.VMBOX)
    def blocked_boxes():
        return sum(i["source"].startswith("test-box-") and i["level"] == "red" for i in api("attention")["items"])

    before = blocked_boxes()
    sql(f"""UPDATE test_boxes SET state='needs_look',look='{{"reason":"unreachable"}}' WHERE machine_id='{broken}'""")
    api(env + "/request", {"action": "request", "revision": 0, "kind": "tailscale", "platform": "linux", "packs": [],
                           "note": "Private request note"}, remote=h.USER)
    time.sleep(2.2)  # allow the host's queue scan to run
    assert sql("SELECT count(*) FROM ops_requests WHERE started_by='request'") == "0"
    assert sql(f"SELECT look ? 'devops' FROM test_boxes WHERE machine_id='{broken}'") == "f"
    assert sql("SELECT count(*) FROM ops_requests WHERE started_by='box'") == "0"
    assert blocked_boxes() == before + 1
    sql(f"UPDATE test_boxes SET state='idle',look=NULL WHERE machine_id='{broken}'")
    assert blocked_boxes() == before
    turn = ops.ask("Offer the shared machine", {"action": "offer", "request": "%", "target": "@Test box"},
                   expected="refused")
    assert "Test boxes are shared" in turn["answer"], turn
    pending = api(env, remote=h.USER)
    assert pending["request"]["status"] == "pending"
    api(env + "/request", {"action": "cancel", "revision": pending["request_revision"]}, remote=h.USER)
    assert all("Private request note" not in c["prompt"] for c in ops.calls())

    # The owner's ADM asks for two things. One can be undone, the other needs
    # the owner's own word; the turn goes on after the refusal.
    message = "~Please pause Test box and forget bench"
    ops.plan(message, {"action": "pause", "target": "@Test box"}, {"action": "forget_machine", "target": "@bench", "anyway": True},
             {"action": "resume", "target": "@Test box"}, "Paused and resumed it. Forgetting bench needs the owner.")
    grant = sql(f"SELECT grant_id FROM members WHERE project_id='{pid}' AND login='local'")
    assert grant
    send = "ROLE_MSG send " + json.dumps({"to": "DevOps", "kind": "request", "body": message[1:]})
    api(f"projects/{pid}/runs", {"kind": "ask", "role": "ADM", "prompt": send})
    turn = ops.woken("message")
    assert "Paused new work" in turn["answer"] and "Resumed new work" in turn["answer"], turn
    assert "Not done: this cannot be undone" in turn["answer"], turn
    assert sql("SELECT count(*) FROM dev_machines WHERE lower(address)='%s'" % BENCH) == "1"
    # The owner cannot forget a live tagged device, even after explicit dev pairing.
    gone = ops.ask("Forget bench", {"action": "forget_machine", "target": "@bench"}, expected="refused")
    assert "A shared test box cannot be forgotten." in gone["answer"]
    assert sql("SELECT count(*) FROM dev_machines WHERE lower(address)='%s'" % BENCH) == "1"

    # A busy machine: DevOps waits for it instead of asking for another.
    holder = sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                       VALUES ('{pid}','local','Installer check','DEV') RETURNING id)
                     INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify,machine_id)
                       SELECT id,'build','Installer check','running',now(),'Local','',
                              '00000000-0000-0000-0000-000000000001' FROM c RETURNING id""").splitlines()[0]
    sql(f"""INSERT INTO box_leases(machine_id,holder_kind,run_id,project_id,login,role,why,phase,until,heartbeat_until,before)
            SELECT machine_id,'run','{holder}','{pid}','local','DEV','installer check','held',
                   now()+interval '20 minutes',now()+interval '1 hour',reference FROM test_boxes
            WHERE machine_id='{box.machine}'""")
    ops.plan("Wait for the box", {"action": "wait", "target": "@Test box"}, "It is free.")
    run = ops.send("Wait for the box")
    until(lambda: "Waiting for" in ops.page(run["conversation_id"])["turns"][-1]["progress"], "the wait to show")
    sql(f"UPDATE runs SET status='failed',finished_at=now() WHERE id='{holder}'")
    assert "is free now" in ops.wait(run)["answer"]
    # A Build that waits for a turn is not waited for: this wait may hold the last one.
    sql("UPDATE scheduler_settings SET max_turns=1")
    queued = sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                       VALUES ('{pid}','local','Later check','DEV') RETURNING id)
                     INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify,machine_id,cancel_requested)
                       SELECT id,'build','Later check','queued','Test box','','{box.machine}',true FROM c RETURNING id""").splitlines()[0]
    assert "is free" in ops.ask("Wait for the box again", {"action": "wait", "target": "@Test box"}, "Free.")["answer"]
    sql(f"UPDATE runs SET status='cancelled',finished_at=now() WHERE id='{queued}'")
    sql("UPDATE scheduler_settings SET max_turns=NULL")
    print("✓ A role's reversible request is carried out, assigning a shared box refused, a busy box waited for",
          flush=True)


def admins(h, ops, project, fresh, box):
    """Another admin's DevOps, from the outside."""
    api, sql = h.request, h.sql
    pid, other = project["id"], fresh["id"]
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    private = api("projects/" + other + "/environments", {"action": "register", "machine": {
        "name": "Hidden builder", "kind": "tailscale", "address": "private", "platform": "linux"}})["id"]
    owners = ops.ask("What does this server run?", "Calculator and Invoices.")
    mine = dict(project=pid)
    page = ops.page(remote=h.USER, project=pid)
    assert page["conversations"] == [] and page["turns"] == []

    # No project, someone else's project, an unknown one, or the owner's chat.
    ops.page(remote=h.USER, status=403)
    for wrong in (other, str(uuid.uuid4())):
        ops.page(remote=h.USER, project=wrong, status=404)
        ops.send("Look around", remote=h.USER, project=wrong, status=404)
    ops.send("Look around", remote=h.USER, status=403)
    ops.page(project=pid, status=400)
    ops.page(owners["conversation_id"], remote=h.USER, project=pid, status=404)
    ops.send("Look around", remote=h.USER, conversation_id=owners["conversation_id"], status=404, **mine)
    choice = {"provider": "codex", "model": None, "effort": None}
    ops.send("Look around", remote=h.USER, choice=choice, save_choice=True, status=400, **mine)

    # What it reads: this project's machines and nothing of the server.
    turn = ops.ask("Which machines are there?", "Local and Test box.", remote=h.USER, **mine)
    call = ops.calls("Which machines are there?")[-1]["prompt"]
    picture = ops.picture("Which machines are there?")
    assert picture["role"] == "OPS" and "server" not in picture, picture.keys()
    names = {t.get("name", t["label"]) for t in picture["targets"]}
    assert names == {"Local"}, picture["targets"]
    assert {b["machine"] for b in picture["test_boxes"]} == {"Test box", "bench", "box2"}
    for secret in ("Hidden builder", BENCH, testbox.BOX, "sf-test", "Invoices", str(h.state), h.OWNER, h.USER,
                   "manage-fleet", "read_repo", "server_update", "trust_device", "box_command", "What does this server run?",
                   "prodbox", "Private request note"):
        assert secret not in call, secret

    # What it does: the closed list, on this project's own machines.
    good = ops.ask("Check Local", {"action": "check", "target": "local"}, "Checked.", remote=h.USER, **mine)
    assert good["status"] == "complete"
    refused = [
        {"action": "pause", "target": "@Test box"}, {"action": "forget_machine", "target": "@Test box"},
        {"action": "box_command", "target": "@Test box", "command": "id"}, {"action": "audit"},
        {"action": "trust_device", "device": "d1", "account": "sfdev"}, {"action": "list_vms"},
        {"action": "read_repo", "project": "p1"}, {"action": "server_update", "do": "check"},
        {"action": "offer", "request": "r1", "target": "@Test box"}, {"action": "setup", "target": "local"},
        {"action": "test_box", "target": "@Test box", "do": "release"},
        {"action": "test_box", "target": "@Test box", "do": "retire"},
        {"action": "message", "to": "p1", "kind": "info", "body": "Hello"},
        {"action": "check", "target": "m9"}, {"action": "check", "target": private},
        {"action": "check", "target": "@Hidden builder"}, {"action": "add_device", "device": "d1"},
        {"action": "pin_addon", "addon": "a1"}, {"action": "cli_update", "cli": "codex", "do": "check"},
    ]
    before = sql("SELECT md5(string_agg(m::text,'' ORDER BY m.id)) FROM (SELECT id,name,paused,pause_revision FROM dev_machines "
                 "JOIN machine_maintenance ON machine_id=id) m")
    for i, op in enumerate(refused):
        row = ops.ask(f"Forbidden {i}", op, expected="refused", remote=h.USER, **mine)
        assert "Hidden" not in row["answer"].replace(op.get("target", ""), "") and BENCH not in json.dumps(row), row
    after = sql("SELECT md5(string_agg(m::text,'' ORDER BY m.id)) FROM (SELECT id,name,paused,pause_revision FROM dev_machines "
                "JOIN machine_maintenance ON machine_id=id) m")
    assert before == after
    print("✓ A project admin's DevOps reads and does only what its closed list and its own machines allow", flush=True)

    # Private to that admin: not the owner's lists, not another admin's.
    cid = turn["conversation_id"]
    assert cid not in json.dumps(ops.page()) and cid not in json.dumps(api("check-in"))
    ops.page(cid, status=404)
    assert cid not in json.dumps(api("state?project=" + pid, remote=h.USER)["conversations"]), "not in the project's chats"
    api(f"state?conversation={cid}&project={pid}", status=404)
    api(f"projects/{pid}/runs", {"kind": "ask", "conversation_id": cid, "prompt": "x"}, remote=h.USER, status=404)
    # Its own admin finds it in Check in, by project.
    question = ops.ask("Ask me something", "Question for you: Which box?", remote=h.USER, **mine)
    waits = [a for a in api("check-in", remote=h.USER)["asked"] if a["role"] == "OPS"]
    assert waits and waits[0]["project_id"] == pid and waits[0]["conversation_id"] == question["conversation_id"], waits
    assert ("devops", "devops-question") not in notes(h), "not the owner's"

    # A request of the member's ADM reaches their own DevOps, not the server's.
    server_turns = sql("SELECT count(*) FROM ops_requests q JOIN runs r ON r.id=q.run_id JOIN conversations c "
                       "ON c.id=r.conversation_id WHERE c.project_id IS NULL")
    ops.plan("~Check our box please", {"action": "check", "target": "local"}, "Checked it.")
    send = "ROLE_MSG send " + json.dumps({"to": "DevOps", "kind": "request", "body": "Check our box please"})
    api(f"projects/{pid}/runs", {"kind": "ask", "role": "ADM", "prompt": send}, remote=h.USER)
    rows = until(lambda: (rows := json.loads(sql(
        "SELECT coalesce(json_agg(json_build_object('login',c.owner_login,'project',c.project_id,"
        "'status',r.status,'answer',r.answer)),'[]') FROM ops_requests q JOIN runs r ON r.id=q.run_id "
        "JOIN conversations c ON c.id=r.conversation_id WHERE r.prompt LIKE '%Check our box please%'")))
        and rows[0]["status"] not in ("queued", "running") and rows, "the turn about our box", 60)
    assert rows and rows[0]["login"] == h.USER and rows[0]["project"] == pid and rows[0]["status"] == "complete", rows
    assert server_turns == sql("SELECT count(*) FROM ops_requests q JOIN runs r ON r.id=q.run_id JOIN conversations c "
                               "ON c.id=r.conversation_id WHERE c.project_id IS NULL")

    # The role ends while a turn runs: nothing more happens, and the chats are gone.
    ops.plan("Hold and restart", {"action": "check", "target": "local"}, "Done.", hold=True)
    held = ops.send("Hold and restart", remote=h.USER, **mine)
    until(lambda: sql(f"SELECT status FROM runs WHERE id='{held['id']}'") == "running", "the held turn")
    api(f"projects/{pid}/members", {"login": h.USER, "role": "user"})
    (h.fixture_home / "fleet-release").touch()
    status = until(lambda: (status := sql(f"SELECT status||':'||setup_taken FROM runs WHERE id='{held['id']}'"))
                   .split(":")[0] not in ("queued", "running") and status)
    # The command is refused in a turn that is already ending, so that turn can end by itself.
    assert status in ("blocked:false", "failed:false", "cancelled:false", "complete:false"), status
    ops.page(remote=h.USER, project=pid, status=403)
    ops.page(cid, remote=h.USER, project=pid, status=403)
    ops.send("Still there?", remote=h.USER, status=403, **mine)
    assert cid not in json.dumps(api("check-in", remote=h.USER))
    # Nor its questions. An answer already sent waits instead of being tried for ever.
    assert "OPS" not in json.dumps(api("check-in", remote=h.USER).get("asked", []))
    assert "OPS" not in json.dumps(api("questions", remote=h.USER)["questions"])
    late = sql(f"""INSERT INTO question_answers(id,submission,owner_login,project_id,role,conversation_id,title,body,items,questions)
                   VALUES (gen_random_uuid(),gen_random_uuid(),'{h.USER}','{pid}','OPS','{cid}','Which box?','Test box','[]','{{}}')
                   RETURNING id||' '||retry_at""").splitlines()[0]
    time.sleep(4)
    assert sql(f"SELECT id||' '||retry_at FROM question_answers WHERE delivered_at IS NULL AND id='{late.split()[0]}'") == late
    sql(f"DELETE FROM question_answers WHERE id='{late.split()[0]}'")
    # Their ADM writes to the server's DevOps, like any plain member's.
    ops.plan("~Our box is slow today", "I will look at it.")
    send = "ROLE_MSG send " + json.dumps({"to": "DevOps", "kind": "request", "body": "Our box is slow today"})
    api(f"projects/{pid}/runs", {"kind": "ask", "role": "ADM", "prompt": send}, remote=h.USER)
    until(lambda: sql("SELECT c.owner_login||coalesce(c.project_id::text,'')||r.status FROM runs r JOIN conversations c "
                          "ON c.id=r.conversation_id WHERE c.role='OPS' AND r.prompt LIKE '%Our box is slow today%'")
              == "localcomplete", "the server's DevOps to read a plain member's message")
    # An upgrade moves an admin's unread message to their own DevOps, and leaves this one there.
    text = (h.ROOT / "migrations/0131_devops_limits.sql").read_text()
    move = "UPDATE role_messages m" + text.split("UPDATE role_messages m", 1)[1].split(";", 1)[0] + ";"
    whose = "SELECT 'to '||owner_login||coalesce(to_project::text,'') FROM role_messages WHERE body='Our box is slow today';"
    moved = sql(f"""BEGIN; UPDATE role_messages SET woke_run=NULL,delivered_run=NULL WHERE body='Our box is slow today';
                    {move} {whose} UPDATE members SET role='admin' WHERE project_id='{pid}' AND login='{h.USER}';
                    {move} {whose} ROLLBACK""")
    assert [r for r in moved.splitlines() if r.startswith("to ")] == ["to local", "to " + h.USER + pid], moved
    # Admin again is a new grant. A plain member and a stranger never get in.
    api(f"projects/{pid}/members", {"login": h.USER, "role": "admin"})
    ops.page(remote=h.USER, project=pid)
    api(f"projects/{pid}/members", {"login": h.USER, "role": "remove"})
    ops.page(remote=h.USER, project=pid, status=403)
    ops.page(remote=THIRD, project=pid, status=403)
    print("✓ Its chats are that admin's alone, and end with the role", flush=True)
