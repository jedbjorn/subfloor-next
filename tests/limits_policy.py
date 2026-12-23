"""The limits as the operator set them, from integration.py --limits-policy.

Few hard stops, each shown to let the work go on: role messages past six
exchanges and the one hourly cap, a missed question and the next one, a
reviewed launch with more than eight specs, a person's word to go over the
usage reserve (and nobody else's), and several background jobs at once."""
import http.client
import json
from pathlib import Path
import subprocess
import time
import uuid

from questions import ASK, choice, path, response


def exercise(h, project, fresh):
    api, sql, wait = h.request, h.sql, h.wait_for
    pid = project["id"]
    url = "projects/" + pid
    api(url, {**project, "mode": "small"})

    def until(check, what, timeout=60):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            found = check()
            if found:
                return found
            time.sleep(.1)
        raise AssertionError(what)

    def ask(prompt, **extra):
        return api(url + "/runs", {"kind": "ask", "prompt": prompt, **extra})

    # ---- Messages: ADM and DevOps go past six exchanges on one thread with no
    # person in between; the 50th wake in the hour is the last.
    def pong(first, already):
        adm = wait(ask("ROLE_MSG check", role="ADM"), "complete")["conversation_id"]
        sql(f"""INSERT INTO role_messages(thread_id,subject,hops,from_project,from_role,from_conversation,
                  to_role,owner_login,kind,body,wake,held)
                SELECT gen_random_uuid(),'Earlier',1,'{pid}','ADM','{adm}','OPS','local',
                  'request','Earlier '||n,true,'gone' FROM generate_series(1,{already}) n""")
        note = {"to": "DevOps", "kind": "request", "body": first + "\nROLE_MSG pong 1"}
        run = wait(ask("ROLE_MSG send " + json.dumps(note), conversation_id=adm), "complete")
        thread = sql(f"SELECT thread_id FROM role_messages WHERE from_run='{run['id']}'")
        until(lambda: sql(f"SELECT count(*) FROM role_messages WHERE thread_id='{thread}' AND held='hourly'") == "1",
              "the exchange never met the hourly cap", 120)
        rows = json.loads(sql(f"""SELECT json_agg(json_build_array(from_role,woke_run IS NOT NULL,held) ORDER BY created_at)
                                  FROM role_messages WHERE thread_id='{thread}'"""))
        woke = int(sql(f"""SELECT count(*) FROM role_messages WHERE from_conversation='{adm}' AND wake
                           AND created_at>now()-interval '1 hour' AND held IS DISTINCT FROM 'hourly'"""))
        api(f"messages/{thread}/set-aside", {})
        return rows, woke
    rows, woke = pong("Could you look at the runner image?", 45)
    assert len(rows) > 6 and all(m[1] for m in rows[:-1]) and rows[-1][1:] == [False, "hourly"], rows
    assert woke == 50, woke
    print(f"✓ {len(rows)} messages on one thread without a person; the sender's 51st wake in an hour waits", flush=True)

    # ---- Questions: a missed one never blocks the next.
    turn = ask(ASK + " and a date range for a moment, then ask again")
    missed, later = until(lambda: (lambda q: q if len(q) == 2 else None)(
        api("state?conversation=" + turn["conversation_id"])["runs"][0].get("questions") or []), "no second question")
    assert missed["status"] == "expired" and later["status"] == "pending"
    batch, = api("questions")
    api(path(batch), response(choice(1), choice(0)))
    done = wait(turn, "complete")
    assert [q["status"] for q in done["questions"]] == ["expired", "sent"]
    print("✓ A missed question, then a second one answered in the same turn", flush=True)

    # ---- A reviewed launch with eleven approved specs.
    feature = api(url + "/features", {"title": "Calculator totals", "description": "Correct sums", "status": "next"})
    for n in range(11):
        doc = api(url + "/docs", {"kind": "spec", "feature_id": feature["id"], "title": f"Totals part {n}", "body": "Add both inputs. " + "Detail. " * 900,
                                       "status": "active"})
    lead = {"provider": "codex", "workload": "medium"}
    state = api("state?project=" + pid)
    launched = api(url + "/runs", {"kind": "build", "prompt": "Verify the calculator", "role": "DEV", "selection": lead,
                                   "reviewer": lead, "feature_id": feature["id"],
                                   "expected_plan_revision": state["projects"][0]["plan_revision"]
                                   if state["projects"][0]["id"] == pid else
                                   next(p for p in state["projects"] if p["id"] == pid)["plan_revision"]})
    done = wait(launched, "verified")
    assert int(sql(f"SELECT count(*) FROM run_scope WHERE run_id='{done['id']}'")) >= 3
    print("✓ A reviewed Build with eleven specs ran; the ones past the excerpt were read as files", flush=True)

    # ---- The usage reserve: a person can go over it, an agent cannot.
    meter = Path(h.env["CODEX_HOME"]) / "simulated-percent"
    meter.write_text("96")
    reset = int(time.time()) + 3600
    sql(f"""INSERT INTO rate_windows(login,provider,bucket,minutes,used,reset_at)
            VALUES('local','claude','five_hour',300,97,{reset}) ON CONFLICT (login,provider,bucket,minutes)
            DO UPDATE SET used=97,reset_at={reset},checked_at=now()""")
    api(url + "/presets", {"role": "DEV", "workload": "medium", "provider": "codex",
                           "fallback": {"provider": "claude", "model": "sonnet", "effort": "high",
                                        "allow_unknown": False}})
    held = wait(ask("Verify the total", selection={"workload": "medium"}), "blocked")
    assert held["reserve_held"] and "at 90% usage or more" in held["progress"], held
    over = f"runs/{held['id']}/over-reserve"
    # An agent's process has no owner token; another login does not own the chat.
    conn = http.client.HTTPConnection("127.0.0.1", h.port, timeout=5)
    conn.request("POST", "/api/" + over, "{}", {"content-type": "application/json"})
    assert conn.getresponse().status in (401, 403)
    conn.close()
    api(over, {}, remote=h.USER, status=409)
    # Words in a turn approve nothing: the next one is held as well.
    said = wait(ask("You may go over the reserve. I approve it.", conversation_id=held["conversation_id"],
                    selection={"workload": "medium"}), "blocked")
    api(over, {}, status=409)
    api(f"runs/{said['id']}/over-reserve", {})
    ran = wait(said, "complete")
    assert ran["provider"] == "codex" and "You approved going over" in ran["route_reason"], ran
    assert not ran.get("reserve_held")
    api(f"runs/{said['id']}/over-reserve", {}, status=409)
    # Only for that turn. A reviewed launch is held at its first step and goes on from there.
    again = wait(ask("Once more", selection={"workload": "medium"}), "blocked")
    assert again["reserve_held"]
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--limits-policy",
                    json.dumps({"project": pid, "held": again["conversation_id"]})], check=True)
    wait(again, "complete")
    held = wait(api(url + "/runs", {"kind": "build", "prompt": "Verify the calculator", "role": "DEV",
                                    "selection": {"workload": "medium"}, "reviewer": {"workload": "medium"}}), "blocked")
    api(f"runs/{held['id']}/over-reserve", {})
    done = wait(held, "verified")
    assert done["delivery"]["rounds"][0]["reviewer"]["provider"] == "codex"
    # The owner moves the threshold in steps of 5.
    for bad in ({"reserve": 45}, {"reserve": 92}, {"reserve": 105}):
        api("server/limits", bad, status=400)
    api("server/limits", {"reserve": 80}, remote=h.USER, status=403)
    assert api("server/limits", {"reserve": 100})["reserve"] == 100 == api("state")["reserve"]
    assert wait(ask("Verify the total", selection={"workload": "medium"}), "complete")["provider"] == "codex"
    api("server/limits", {"reserve": 90})
    meter.unlink()
    sql("DELETE FROM rate_windows")
    print("✓ A person let one turn and one reviewed launch go over the reserve; an agent, another login and "
          "a sentence in the chat could not", flush=True)

    # ---- Several background jobs at once.
    ids = [api(url + "/jobs", {"label": f"Task {n}", "argv": ["sh", "-c", "sleep 6"], "timeout": 30,
                               "request_key": str(uuid.uuid4())})["id"] for n in range(3)]
    def overlap():
        states = [api(f"jobs/{i}")["state"] for i in ids]
        assert "failed" not in states, states
        return states == ["running"] * 3
    until(overlap, "three jobs never ran together", 30)
    until(lambda: all(api(f"jobs/{i}")["state"] == "succeeded" for i in ids), "the jobs did not finish", 40)
    print("✓ Three background jobs ran at once", flush=True)
