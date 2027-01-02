"""Exposure notices on the disposable vault fixture: integration.py --exposure.

A secret that reaches an agent becomes a finding for the operator. Nothing is
blocked or changed, and no value is ever stored, logged or sent back. Every
secret-shaped sample is assembled at run time from pieces."""
import json
import secrets
import select
import subprocess
import uuid
from pathlib import Path
from waiting import until

FIXED = "[redacted secret]"
MEMBER = "member@example.test"


def made(tag):
    # An `sk-` key shape too: the vault match must win over the shape.
    return "sk" + "-" + "exp" + tag + secrets.token_hex(10)


def check(h, project, fresh):
    api, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    echo = Path(h.env["CODEX_HOME"]) / "vault-echo"
    answer_key, role_key, check_key, chat_key = (made(t) for t in ("ans", "role", "chk", "chat"))
    shown_key, read_key = made("shown"), made("read")
    rotated = made("new")
    shape = "ghp" + "_" + secrets.token_hex(18)
    member_shape = "ghp" + "_" + secrets.token_hex(18)
    vault_values = [answer_key, role_key, check_key, rotated, shown_key, read_key]
    every = vault_values + [chat_key, shape, member_shape]

    def say(*values):
        echo.write_text("\n".join(values) + "\n")

    def absent(text, values, where):
        found = [v for v in values if v in text]
        assert not found, (where, len(found))

    def findings(**kw):
        data = api("exposure", **kw)
        absent(json.dumps(data), every, "exposure API")
        return data["findings"]

    def finding(test, count=None, timeout=15):
        """The scanner works beside the turn; wait for it to record."""
        return until(lambda: next((f for f in findings() if test(f) and (count is None or f["count"] == count)), None),
                     lambda: ("finding not recorded", findings()), timeout)

    def entry(name):
        return lambda f: f.get("entry_name") == name

    def rows(run):
        return sql(f"SELECT row_to_json(r)::text FROM runs r WHERE id='{run['id']}'")

    entries = {name: api("vault/entries", {"name": name, "kind": "openai" if name == "Answer key" else "custom", "value": value})
               for name, value in (("Answer key", answer_key), ("Role key", role_key),
                                   ("Check key", check_key), ("Chat key", chat_key),
                                   ("Shown key", shown_key), ("Read key", read_key))}

    # A vault value in an answer: removed as before, and one finding.
    say(answer_key)
    first = h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "VAULT_ECHO"}), "complete")
    assert first["answer"].endswith(f"Key {FIXED}"), first["answer"]
    absent(rows(first), vault_values, "answer row")
    f = finding(entry("Answer key"), 1)
    assert f["kind"] == "vault" and f["status"] == "open" and f["entry_exists"]
    place = f["places"][0]
    assert (place["direction"], place["surface"], place["run"]) == ("model", "answer", first["id"]), place
    # The same value again: one finding, seen twice. The turn is unchanged.
    again = h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "VAULT_ECHO",
                                           "conversation_id": first["conversation_id"]}), "complete")
    assert again["answer"] == first["answer"]
    f = finding(entry("Answer key"), 2)
    assert len([x for x in findings() if x.get("entry_name") == "Answer key"]) == 1
    assert [p["run"] for p in f["places"]] == [again["id"], first["id"]]
    print("✓ A vault value in an answer is removed as before and is one finding, seen twice", flush=True)

    # The operator's own message: a finding sent by the person. The message is unchanged.
    sent = h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "Use this key: " + chat_key}), "complete")
    assert sent["prompt"].endswith(chat_key)
    f = finding(entry("Chat key"))
    assert (f["places"][0]["direction"], f["places"][0]["surface"]) == ("person", "chat message")
    print("✓ A key pasted into a chat is a finding sent by the person", flush=True)

    # A check log: removed as before, a finding from command output.
    repo = Path(project["path"])
    marker = f"{uuid.uuid4()}/failed/1234567890.123456"
    job = f"build/{uuid.uuid4()}/15"
    every.extend([marker, job])
    (repo / "secret.txt").write_text(
        f"{check_key}\nAssertionError: {{'board': {{'token': '{marker}'}}}}\njob_token={job}\n")
    git = ["git", "-c", "user.name=Test", "-c", "user.email=test@example.test", "-c", "core.hooksPath=/dev/null"]
    subprocess.run(git + ["add", "secret.txt"], cwd=repo, check=True)
    subprocess.run(git + ["commit", "-qm", "fixture secret"], cwd=repo, check=True)
    state = api("state?project=" + pid)
    current = next(p for p in state["projects"] if p["id"] == pid)
    api(url, {**current, "verify": "cat secret.txt && " + h.CHECK})
    say(answer_key)
    built = h.wait_for(api(url + "/runs", {"kind": "build", "prompt": "Fix arithmetic"}), "verified", timeout=60)
    assert FIXED in built["verification"], built["verification"][-300:]
    absent(rows(built), vault_values, "check row")
    f = finding(entry("Check key"))
    assert any(p["direction"] == "command" and p["surface"] == "check" for p in f["places"]), f["places"]
    job_warning = finding(lambda x: x["places"][0].get("pattern", {}).get("key") == "job_token")
    assert len([x for x in findings() if x.get("rule") == "password or token assignment"]) == 1
    # The line of each without the value. The other secret's line is left out.
    seen = f["places"][0]["passage"]
    assert (seen["length"], seen["after"]) == (len(check_key), "\n…"), seen
    seen = job_warning["places"][0]["passage"]
    assert seen["length"] == len(job) and seen["before"] == "…\njob_token=", seen
    log = api("exposure/exceptions")
    absent(json.dumps(log), every, "exceptions API")
    assert len(log) == 1 and log[0]["builtin"] == "Board marker" and log[0]["count"] == 1
    current = next(p for p in api("state?project=" + pid)["projects"] if p["id"] == pid)
    api(url, {**current, "verify": h.CHECK})
    print("✓ A vault value in a check log is removed as before and is a command output finding", flush=True)

    # A role message: removed from the recorded body as before, a finding.
    current = next(p for p in api("state?project=" + pid)["projects"] if p["id"] == pid)
    api(url, {**current, "mode": "small"})
    say(role_key)
    block = json.dumps({"to": "ADM", "kind": "info", "body": "Use key @VAULT_ECHO@"})
    role = h.wait_for(api(url + "/runs", {"kind": "ask", "role": "DEV", "prompt": "ROLE_MSG send " + block}),
                      "complete")
    body = sql(f"SELECT body FROM role_messages WHERE from_run='{role['id']}'")
    assert FIXED in body and role_key not in body, body
    # It is seen where the agent gives it: in the command, before anything is sent.
    f = finding(entry("Role key"))
    assert f["count"] == 1 and f["places"][0]["run"] == role["id"], f
    assert all(p["direction"] == "model" for p in f["places"])
    print("✓ A vault value in a role message is removed as before and is a finding", flush=True)

    # A token shape that is not in the vault: information only, nothing removed.
    say(shape)
    info = h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "VAULT_ECHO"}), "complete")
    assert info["answer"].endswith("Key " + shape)
    f = finding(lambda x: x["kind"] == "shape" and x["places"][0]["run"] == info["id"])
    assert f["rule"] == "GitHub token" and "entry_id" not in f
    print("✓ A token-shaped value outside the vault is an information finding and is not removed", flush=True)

    # What an agent's own tools show it, a helper's too. The answer says nothing of it.
    for provider, name, key, detail, direction in (
            ("codex", "Shown key", shown_key, "cat .env", "command"), ("claude", "Read key", read_key, "/work/.env", "file")):
        known = {x["id"] for x in findings()}
        say(key)
        (Path(h.env["CLAUDE_CONFIG_DIR"]) / "vault-echo").write_text(key)
        ran = h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "TOOL_LEAK", "selection": {
            "workload": "medium", "provider": provider}}), "complete")
        absent(rows(ran), vault_values, "run row")
        f = finding(entry(name))
        assert [(p["surface"], p["direction"], p["detail"], p["run"]) for p in f["places"]] == \
            [(direction, direction, detail, ran["id"])], f["places"]
        # `password = …` in a file is ordinary code, not a finding.
        assert {x["id"] for x in findings()} - known == {f["id"]}
    print("✓ A key in a command's output or a file an agent read is a finding; example passwords in code are not",
          flush=True)

    # The badge and Check in carry every open finding.
    open_ids = {x["id"] for x in findings() if x["status"] == "open"}
    items = [i for i in api("attention")["items"] if i["area"] == "exposure"]
    assert len(items) == len(open_ids) >= 5 and all(i["level"] == "red" for i in items), items
    checkin = api("check-in")
    absent(json.dumps(checkin), every, "check-in")
    assert {x["id"] for x in checkin["exposures"]} == open_ids
    assert {x["id"] for x in api("exposure?open=true")["findings"]} == open_ids
    history = api("exposure?history=true")["findings"]
    assert {x["id"] for x in history} == {x["id"] for x in findings() if x["status"] == "handled"}

    # Rotate from a separate client after the browser is already watching Check in.
    answer = finding(entry("Answer key"))
    with subprocess.Popen(["node", "tests/exposure.mjs", str(h.port), "open",
                           json.dumps({"project": pid, "entry": "Answer key", "length": len(job)})],
                          text=True, stdout=subprocess.PIPE) as browser:
        try:
            assert select.select([browser.stdout], [], [], 120)[0], "Check in did not open"
            assert browser.stdout.readline().strip() == "watching-rotation"
            api(f"vault/entries/{entries['Answer key']['id']}/rotate", {"value": rotated, "version": 1})
            output, _ = browser.communicate(timeout=20)
            print(output, end="", flush=True)
            assert browser.returncode == 0
        finally:
            if browser.poll() is None:
                browser.terminate()
    closed = next(x for x in findings() if x["id"] == answer["id"])
    assert (closed["status"], closed["handled_by"]) == ("handled", "rotation"), closed
    print("✓ Rotate goes to the entry and rotating it closes the finding", flush=True)

    # Dismiss closes a finding and records who.
    check_finding = finding(entry("Check key"))
    done = api(f"exposure/{check_finding['id']}/handle", {})["finding"]
    assert (done["status"], done["handled_by"]) == ("handled", "local"), done
    info_finding = finding(lambda x: x["kind"] == "shape" and x["status"] == "open")
    assert api(f"exposure/{info_finding['id']}/handle", {})["finding"]["handled_by"] == "local"
    print("✓ Dismiss closes a finding and records who", flush=True)

    # Members: a member sees findings from their own chats only; never a vault key.
    sql(f"""INSERT INTO operators(login) VALUES ('{h.USER}'),('{MEMBER}') ON CONFLICT DO NOTHING;
            INSERT INTO members(project_id,login,role) VALUES ('{pid}','{h.USER}','user'),('{pid}','{MEMBER}','user')
            ON CONFLICT DO NOTHING""")
    status = api(url + "/runs", {"kind": "ask", "prompt": "Deploy with " + member_shape}, remote=h.USER, raw=True)
    mine = finding(lambda x: x["kind"] == "shape" and x["status"] == "open"
                   and x["places"][0]["direction"] == "person")
    del status
    theirs = findings(remote=h.USER)
    assert [x["id"] for x in theirs] == [mine["id"]], theirs
    assert findings(remote=MEMBER) == []
    api(f"exposure/{mine['id']}/handle", {}, remote=MEMBER, status=404)
    api(f"exposure/{mine['id']}/except", {}, remote=MEMBER, status=404)
    api(f"exposure/{answer['id']}/except", {}, status=404)
    api(f"exposure/{answer['id']}/handle", {}, remote=h.USER, status=404)
    print("✓ A member sees only findings from their own chats and cannot handle another's", flush=True)

    # Leave only history so Check in can prove the open heading really goes away.
    for f in findings():
        if f["status"] == "open":
            api(f"exposure/{f['id']}/handle", {})
    assert not any(i["area"] == "exposure" for i in api("attention")["items"])
    subprocess.run(["node", "tests/exposure.mjs", str(h.port), "handled",
                    json.dumps({"project": pid})], check=True, timeout=180)

    # The browser removed the custom exception. Add it back and print both
    # matches once in a failing named check. Its reports aren't new sightings.
    api(f"exposure/{job_warning['id']}/except", {})
    env = url + "/environments"
    target = next(e for e in api(env)["environments"] if e["id"] == project["machine_id"])
    api(env, {"action": "configure", "id": target["id"], "revision": target["settings_revision"],
              "verify": h.CHECK, "packs": target["packs"], "activate": True,
              "named_checks": [{"label": "Fail", "script": "cat secret.txt; exit 1"}]})
    failed = h.wait_for(api(url + "/runs", {"kind": "build", "prompt": "Fix arithmetic"}), "failed", timeout=60)
    assert [step["status"] for step in failed["checks"]] == ["passed", "failed"]
    assert finding(entry("Check key"), 2)["places"][0]["run"] == failed["id"]
    log = api("exposure/exceptions")
    assert len(log) == 2
    for rule in log:
        matches = api(f"exposure/exceptions/{rule['id']}/matches")
        expected = [failed["id"], built["id"]] if rule["builtin"] else [failed["id"]]
        assert rule["count"] == len(expected) and [m["run"] for m in matches] == expected
    print("✓ History counts each printed match once, not its copies in check reports", flush=True)

    # No stored row, log line or response carries a value. The person's own
    # message is kept as sent (as before), so it and the shapes the agent wrote
    # are checked in the findings tables, the log and the API only.
    pg = {**h.env, "PGHOST": str(h.state / "pg"), "PGDATABASE": "postgres"}
    dump = subprocess.check_output(["pg_dump"], env=pg, text=True)
    absent(dump, vault_values, "database dump")
    tables = subprocess.check_output(["pg_dump", "-t", "exposure_*"],
                                     env=pg, text=True)
    absent(tables, every, "findings tables")
    assert tables.count("\n") > 5
    log = (h.state.parent / "daemon.log").read_text(errors="replace")
    absent(log, every, "server log")
    salt = h.state / "exposure.salt"
    assert salt.stat().st_mode & 0o777 == 0o600 and salt.stat().st_size == 32
    print("✓ No stored row, log line or API response holds a value; the salt is private", flush=True)
