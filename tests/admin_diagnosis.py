"""ADM advice and baseline evidence on the disposable ops-admin host."""
import json
from pathlib import Path
import time

from fixture_marks import halted
import ops_admin
from waiting import until


def exercise(h, pid, other, root, local, vm, reply, submit, log, guest_wait):
    api, sql = h.request, h.sql
    path = f"projects/{pid}"
    runs = path + "/runs"
    env = path + "/environments"
    contact = h.state / "contact"
    forbidden = (h.CHECK, "diagnosis-private", "dev-builder", "builder-01", "IdentityFile",
                 "guest.example.ts.net", "sfdev", h.USER, h.OWNER, str(h.state), str(root), vm, "Other only")

    def send(goal, response="Advice.", *, manage=False, guest=False, thread=None, status="complete"):
        extra = {"conversation_id": thread} if thread else {}
        body = submit(reply(goal, response), setup=manage, **extra)
        run = api(runs, body, remote=h.USER if guest else None)
        row = (guest_wait if guest else h.wait_for)(run, status)
        assert all(secret not in log()[-1]["prompt"] for secret in forbidden)
        assert all(secret not in row["answer"] for secret in ("diagnosis-private", h.CHECK))
        return row

    def facts():
        captured = log()[-1]
        text = captured["prompt"]
        data = json.loads(text.split("Current project dev facts\n")[1].splitlines()[0])
        # Only a project admin can manage its setup.
        assert captured["can"] == (data["project_role"] == "admin")
        assert ("Subfloor. Role ADM." in text) != captured["resumed"]
        return data

    def assignment(machine):
        return next(t for t in api(env)["environments"] if t["id"] == machine)

    def inactive(name, address):
        return api(f"projects/{other}/environments", {"action": "register", "machine": {
            "name": name, "platform": "linux", "address": address,
            "runner": "diagnosis-private-" + address}})["id"]

    inactive("Other only", "elsewhere")
    machine = inactive("Spare", "spare")
    selected = assignment(vm)
    assert selected["active"] and selected["observation"]["runner"]
    stamp = contact.stat().st_mtime_ns
    first = send("What is wrong with dev?")
    assert not first["setup"] and first["answer"] == "Advice."
    chat = first["conversation_id"]
    assert facts()["project_role"] == "admin" and facts()["server_owner"]
    active, spare = facts()["assigned"]
    assert active["label"] == "Builder" and active["kind"] == "tailscale" and active["platform"] == "linux"
    assert active["observation"] == "fresh" and active["available"] and active["runner"]
    assert active["setup_ready"] and active["packs"]["postgres"]["state"] == "passed"
    assert active["named_checks"] == ["Clean checkout"] and active["verification_saved"]
    assert spare["label"] == "Local" and not spare["active"]
    assert assignment(vm) == selected

    sql(f"""UPDATE dev_machines SET checked_at=now()-interval '6 minutes',
        observation=observation || '{{"detail":"diagnosis-private"}}' WHERE id='{vm}';
        UPDATE machine_maintenance SET paused=true,pause_note='diagnosis-private' WHERE machine_id='{vm}'""")
    send("Check the latest observation", thread=chat)
    active = facts()["assigned"][0]
    assert log()[-1]["resumed"] and active["observation"] == "stale" and active["paused"]
    assert active["available"] is None and active["runner"] is None and not active["setup_ready"]
    assert active["packs"]["postgres"]["state"] == "stale"
    assert assignment(vm)["paused"] and contact.stat().st_mtime_ns == stamp
    sql(f"""UPDATE machine_maintenance SET paused=false,pause_note='',setup_until=now()+interval '60 seconds'
         WHERE machine_id='{vm}';
         UPDATE dev_machines SET checked_at=now(),observation='{{"available":true,"runner":false,
         "detail":"diagnosis-private"}}'::jsonb WHERE id='{vm}'""")
    send("What changed since then?", thread=chat)
    active = facts()["assigned"][0]
    assert active["available"] and not active["runner"] and active["setup_locked"]
    assert not active["setup_ready"] and contact.stat().st_mtime_ns == stamp
    sql(f"""UPDATE machine_maintenance SET setup_until='-infinity' WHERE machine_id='{vm}'""")
    print("✓ ADM Ask used current saved readiness, stale, paused and locked facts without a probe", flush=True)

    requested = send("Request a Linux machine", {"action": "request", "kind": "vm", "platform": "linux",
                     "packs": ["linux"], "note": "diagnosis-private"}, manage=True, guest=True)
    view = send("Is the request pending?", guest=True)["conversation_id"]
    assert facts()["project_role"] == "admin" and not facts()["server_owner"]
    assert facts()["machine_request"]["status"] == "pending" and facts()["machine_request"]["packs"] == ["linux"]
    offer = next(m for m in api("machines")["machines"] if m["id"] == machine)
    api(env + "/request", {"action": "offer", "revision": api(env)["request_revision"], "id": machine,
        "machine_revision": offer["revision"], "pause_revision": offer["pause_revision"], "note": "diagnosis-private"})
    send("Which one was offered?", "Admin-only offer.", guest=True, thread=view)
    assert log()[-1]["resumed"] and facts()["machine_request"]["offer_attached"]
    assert [t["label"] for t in facts()["assigned"] if t["offered"]] == ["Spare"]
    assert not facts()["assigned"][1]["verification_saved"] and not facts()["assigned"][1]["setup_ready"]
    send("Do I still need a runner?", manage=True, guest=True, thread=requested["conversation_id"])
    prompt = log()[-1]["prompt"]
    inventory = json.loads(prompt.rsplit("Current inventory\n", 1)[1].splitlines()[0])
    assert log()[-1]["resumed"] and inventory["machine_request"]["status"] == "offered"
    assert len([t for t in inventory["targets"] if t.get("offered") and t["assigned"] and not t["active"]]) == 1
    assert api(env)["request"]["machine_id"] == machine
    api(env, {"action": "detach", "id": machine, "revision": assignment(machine)["settings_revision"]})
    send("Can I use it now?", guest=True, thread=view)
    assert not facts()["machine_request"]["offer_attached"] and not any(t["offered"] for t in facts()["assigned"])

    hold = submit(reply("Hold diagnosis", "Private answer."), setup=False, conversation_id=view)
    held = api(runs, hold, remote=h.USER)
    until(lambda: log()[-1]["prompt"].endswith("Hold diagnosis"))
    assert log()[-1]["prompt"].endswith("Hold diagnosis")
    api(path + "/members", {"login": h.USER, "role": "user"})
    stopped = guest_wait(held, "failed")
    assert "access changed" in stopped["progress"] and not stopped["answer"]
    send("What can I do?", guest=True, thread=view)
    assert not log()[-1]["resumed"] and facts()["project_role"] == "user"
    assert "Admin-only offer" not in log()[-1]["prompt"] and "Which one was offered?" not in log()[-1]["prompt"]
    assert "machine_request" not in facts() and [t["label"] for t in facts()["assigned"]] == ["Builder"]
    api(path + "/members", {"login": h.USER, "role": "remove"})
    api(runs, submit("Removed user", setup=False, conversation_id=view), remote=h.USER, status=403)
    assert contact.stat().st_mtime_ns == stamp
    print("✓ Member scope, revoked access, pending, offered and detached request facts stayed isolated", flush=True)

    old_head = ops_admin.git(root, "rev-parse", "HEAD")
    setup = {"action": "setup", "target": "local", "run_live": True}
    stale = api(runs, submit(reply("Hold setup before commit", setup)))
    h.await_input(stale)
    ops_admin.git(root, "commit", "--allow-empty", "-qm", "Second revision of the fixture")
    new_head = ops_admin.git(root, "rev-parse", "HEAD")
    (h.fixture_home / "ops-release").touch()
    changed = halted(h.wait_for(stale, "complete"))
    assert "committed project changed" in changed["answer"] and "passed" not in changed["answer"]
    assert old_head != new_head and old_head in log()[-1]["prompt"]
    saved = assignment(local)
    secret = "examplepassword1"
    api("vault/entries", {"name": "example", "kind": "custom", "value": secret})
    output = f"printf 'example failed: %s\\n' '{secret}' >&2\n"
    diagnostic = ("\nOutput:\n", "example failed: [redacted secret]")

    def failure(goal, expected, **change):
        row = send(goal, {**setup, **change}, manage=True)
        halted(row)
        assert all(item in row["answer"] for item in (new_head, "Kept the current dev selection", *expected)), row
        assert secret not in row["answer"]
        assert assignment(vm)["active"] and assignment(local)["verify"] == saved["verify"]
        assert assignment(local)["named_checks"] == saved["named_checks"]
        return row

    failure("Run a failing verification", ["Verification failed · exit 12", *diagnostic],
            verify=output + "exit 12")
    named = failure("Check a proposed migration", ["Verification passed", "Clean checkout passed",
                    "Migration failed · exit 23", *diagnostic, "After skipped", "Live drive skipped"],
                    named_checks=[{"label": "Migration", "script": output + "exit 23"},
                                  {"label": "After", "script": "exit 37"}])
    continued = send("Continue with the saved checks", {**setup, "activate": False, "live_drive": "test -f calculator.py"},
                     manage=True, thread=named["conversation_id"])
    assert log()[-1]["resumed"] and named["answer"] in log()[-1]["prompt"]
    assert "Live drive passed" in continued["answer"] and "inactive" in continued["answer"]
    failure("Run with a missing tool", ["Verification blocked · exit 127", "Clean checkout skipped",
            "Live drive skipped"], verify="printf 'diagnosis-private\\n' >&2\nsf_missing_tool_fixture")
    failure("Try a check that writes files", ["Verification blocked · project files changed",
            'Changed paths include ".cache/example", "calculator.py".', "Live drive skipped"],
            verify="printf 'diagnosis-private\\n' >&2\nmkdir .cache\ntouch .cache/example\necho changed >> calculator.py")
    failure("Find a remote check's generated file", ["Verification blocked · project files changed",
            'Changed paths include ".cache/example".'], target="@Builder", verify="mkdir .cache && touch .cache/example")
    failure("Run a failing drive", ["Live drive failed · exit 7", *diagnostic], live_drive=output + "exit 7")
    assert "no transcript or media" in continued["answer"]
    print("✓ Changed commit, named exit, missing command, modified files, drive failure, silent success and retry", flush=True)

    paired_faults(h, failure)
    send("Which pack failed?", thread=chat)
    assert facts()["assigned"][0]["packs"]["linux"]["state"] == "failed"
    assert not facts()["assigned"][0]["setup_ready"]

    # A long check has no deadline. Cancelling the turn stops it.
    kept = assignment(local)["verify"]
    turn = api(runs, submit(reply("Try the long test", {**setup, "verify": "sleep 60"})))
    locked = f"SELECT 1 FROM machine_maintenance WHERE setup_project='{pid}'"
    until(lambda: sql(locked))
    assert sql(locked)
    time.sleep(1)
    api(f"runs/{turn['id']}/cancel", {})
    h.wait_for(turn, "cancelled")
    until(lambda: not sql(locked))
    assert assignment(local)["verify"] == kept
    assert not sql(f"SELECT 1 FROM machine_maintenance WHERE setup_project='{pid}'")
    print("✓ Paired Linux pack failure, safe skipped steps and a cancelled long check left the target intact", flush=True)


def paired_faults(h, failure):
    # Keep real registration, transport, paired execution and version checks.
    # Only the disposable reply changes, after executing the built-in test.
    script = Path(h.env["SF_DEV_SSH"])
    assert script == h.state / "fixture-transport"
    original = script.read_bytes()
    try:
        ops_admin.private_copy(script, script, '        assert len(action) == 6 and action[4] in ("install", "run")', '''
    import json, subprocess
    data = sys.stdin.buffer.read()
    header = json.loads(data.split(b"\\n", 1)[0])
    reply = json.loads(subprocess.check_output(action, input=data))
    if header["operation"] == "test" and header["pack"] == "linux":
        reply.update(passed=False, observed="diagnosis-private")
    print(json.dumps(reply))
    sys.exit(0)
''')
        failure("Test the paired packs", ["Builder", "linux v1 setup failed", "postgres v1 skipped",
                "Verification skipped", "Clean checkout skipped", "Live drive skipped"], target="@Builder")
    finally:
        script.write_bytes(original)
