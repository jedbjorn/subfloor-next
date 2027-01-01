"""Role-to-role messages on a disposable host: integration.py --messages.

The fake harnesses run `sc message` and answer received messages on
ROLE_MSG markers (tests/fixture_messages.py). Every check reads what the host
recorded and what each turn's prompt actually said."""
import json
from pathlib import Path
import time

WOKEN = "Current role message (from a role, not the operator):"


def exercise(h, project, fresh):
    api, sql = h.request, h.sql
    pid, other = project["id"], fresh["id"]
    api("projects/" + pid, {**project, "mode": "small"})
    home = h.fixture_home
    # The fake harness works only in a checkout marked as the test repository.
    marker = Path(fresh["path"]) / ".test-repository"
    if not marker.exists():
        marker.write_text("Subfloor integration test")

    def send(target):
        return "ROLE_MSG send " + json.dumps(target)

    def chat(cid, project_id=pid, remote=None):
        return api(f"state?conversation={cid}&project={project_id}", remote=remote)["runs"]

    def finished(run, project_id=pid, remote=None, expect="complete", timeout=40):
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            for row in chat(run["conversation_id"], project_id, remote):
                if row["id"] == run["id"] and row["status"] not in ("queued", "running"):
                    assert row["status"] == expect, row
                    return row
            time.sleep(.1)
        raise AssertionError(f"{run} did not finish")

    def turn(role, prompt, project_id=pid, cid=None, remote=None, expect="complete"):
        body = {"kind": "ask", "prompt": prompt}
        body.update({"conversation_id": cid} if cid else {"role": role})
        return finished(api(f"projects/{project_id}/runs", body, remote=remote), project_id, remote, expect)

    def ops(prompt, cid=None):
        run = api("ops/runs", {"prompt": prompt, "request_id": str(__import__("uuid").uuid4()),
                               **({"conversation_id": cid} if cid else {})})
        for _ in range(400):
            page = api("ops?conversation_id=" + run["conversation_id"])
            row = next(t for t in page["turns"] if t["id"] == run["id"])
            if row["status"] not in ("queued", "running"):
                return row
            time.sleep(.05)
        raise AssertionError("DevOps fixture timed out")

    def settle(timeout=60):
        """Until nothing is queued or running and no wake is due."""
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            # One statement, so a wake landing between two counts is not missed.
            busy = sql("""SELECT (SELECT count(*) FROM runs WHERE status IN ('queued','running'))
                + (SELECT count(*) FROM role_messages WHERE wake AND held IS NULL AND woke_run IS NULL
                    AND delivered_run IS NULL)""")
            if busy == "0":
                return
            time.sleep(.1)
        raise AssertionError("Role messages did not settle")

    def rows(where):
        return json.loads(sql(f"""SELECT coalesce(json_agg(m ORDER BY m.created_at),'[]') FROM (
            SELECT id,thread_id,subject,hops,from_role,to_role,from_project,to_project,from_conversation,
                to_conversation,from_run,kind,body,wake,held,woke_run,delivered_run,created_at
            FROM role_messages WHERE {where}) m"""))

    def prompts(role=None):
        path = home / "msg-prompts.jsonl"
        lines = [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []
        return [p["prompt"] for p in lines if role is None or p["role"] == role]

    def sent_by(row):
        return [m for m in row.get("role_messages", []) if m["place"] == "sent"]

    def count(table="role_messages"):
        return int(sql(f"SELECT count(*) FROM {table}"))

    # ---- DEV escalates to ADM; ADM's chat is woken and answers; DEV reads it.
    escalation = {"to": "ADM", "kind": "escalation",
                  "body": "Which runner image should the dev check use?\nROLE_MSG answer"}
    dev = turn("DEV", "Check the runner. " + send(escalation))
    item, = dev["role_messages"]
    assert dev["answer"] == f"Sent to ADM on thread {item['thread_id']}.", dev["answer"]
    assert (item["place"], item["from_role"], item["to_role"], item["kind"]) == ("sent", "DEV", "ADM", "escalation")
    settle()
    sent, = rows(f"from_run='{dev['id']}'")
    assert sent["wake"] and sent["woke_run"] and sent["hops"] == 1 and not sent["held"]
    assert sent["subject"] == "Which runner image should the dev check use?"
    adm_cid = sent["to_conversation"]
    woken = next(r for r in chat(adm_cid) if r["id"] == sent["woke_run"])
    assert woken["kind"] == "ask" and woken["role_messages"][0]["place"] == "woke"
    assert woken["answer"] == "Use the fixture runner image #7.", woken
    assert sql(f"SELECT role FROM conversations WHERE id='{adm_cid}'") == "ADM"
    text = prompts("ADM")[-1]
    assert WOKEN in text and 'Message from DEV 1 in project "Calculator" · escalation · thread ' + sent["thread_id"] in text
    assert "DEV is working on" in text and "not by the operator" in text
    assert "Current operator request:" not in text
    assert "You can write to DevOps, and DEV only after the operator allows it" in text
    reply, = rows(f"thread_id='{sent['thread_id']}' AND from_role='ADM'")
    # It only wrote an answer: the task is not done for that.
    assert (reply["kind"], reply["wake"], reply["to_conversation"]) == ("info", False, dev["conversation_id"])
    assert reply["body"] == "Use the fixture runner image #7."
    shown = chat(dev["conversation_id"])[-1]["role_messages"][0]
    assert shown["reply"]["body"] == "Use the fixture runner image #7." and shown["reply"]["kind"] == "info"
    nxt = turn("DEV", "ROLE_MSG check what came back", cid=dev["conversation_id"])
    text = prompts()[-1]
    assert "Role messages for you since your last turn" in text
    assert "From ADM · info · thread " + sent["thread_id"] in text and "Use the fixture runner image #7." in text
    assert rows(f"id='{reply['id']}'")[0]["delivered_run"] == nxt["id"]
    assert [m["place"] for m in nxt["role_messages"]] == ["read"]
    assert nxt["context_stats"]["resumed"], nxt["context_stats"]
    print("✓ DEV escalates to ADM, ADM's chat wakes once and its answer reaches DEV's next turn", flush=True)

    # ---- The person writes to a woken turn as it ends: who asked gets both answers.
    home = Path(h.env["CODEX_HOME"])
    late = turn("DEV", send({"to": "ADM", "kind": "request", "body": "Which image now?\nROLE_MSG late"}))
    until = time.monotonic() + 30
    while not (home / "msg-late.started").exists():
        assert time.monotonic() < until, "ADM was not woken"
        time.sleep(.1)
    asked, = rows(f"from_run='{late['id']}'")
    woken = {"id": asked["woke_run"], "conversation_id": asked["to_conversation"]}
    api(f"runs/{woken['id']}/steer", h.update("ROLE_MSG say Keep the old one too."))
    h.await_input(woken, lambda r: r["inputs"][0]["status"] == "sending")
    (home / "msg-late").touch()
    assert h.wait_for(woken, "complete")["answer"] == "Use image #8.\n\nKeep the old one too."
    back, = rows(f"thread_id='{asked['thread_id']}' AND from_role='ADM'")
    assert back["body"] == "Use image #8.\n\nKeep the old one too.", back
    print("✓ A woken turn that goes on with the person's update answers its thread with both answers", flush=True)

    # ---- ADM escalates to DevOps, and the answer comes back.
    adm = turn("ADM", "Builder is down. " + send({
        "to": "DevOps", "kind": "escalation", "body": "Builder is offline for the Calculator checks.\nROLE_MSG answer"}),
        cid=adm_cid)
    settle()
    # The person's turn resumes the native session the woken turn started.
    assert adm["context_stats"]["resumed"], adm["context_stats"]
    up, = rows(f"from_run='{adm['id']}'")
    assert up["to_role"] == "OPS" and up["to_project"] is None and up["woke_run"]
    ops_cid = up["to_conversation"]
    page = api("ops?conversation_id=" + ops_cid)
    woken = next(t for t in page["turns"] if t["id"] == up["woke_run"])
    assert woken["role_messages"][0]["place"] == "woke" and woken["status"] == "complete"
    text = prompts("OPS")[-1]
    assert WOKEN in text and 'Message from ADM in project "Calculator" · escalation' in text
    back, = rows(f"thread_id='{up['thread_id']}' AND from_role='OPS'")
    assert back["kind"] == "info" and back["to_conversation"] == adm_cid and not back["wake"]
    assert back["body"] == "Use the shared runner image from yesterday."
    turn("ADM", "ROLE_MSG check", cid=adm_cid)
    assert "From DevOps · info" in prompts()[-1]
    print("✓ ADM escalates to DevOps and DevOps's answer comes back on the thread", flush=True)

    # ---- DevOps writes to the admins of two projects about one issue.
    issue = "The shared runner image changed; rebuild your dev check once.\nROLE_MSG answer"
    before = {p: int(sql(f"""SELECT count(*) FROM runs r JOIN conversations c ON c.id=r.conversation_id
                              WHERE c.project_id='{p}' AND c.role='ADM'""")) for p in (pid, other)}
    bridge = ops("Tell both projects. ROLE_MSG ops " + json.dumps([
        {"action": "message", "to": "@Calculator", "kind": "escalation", "body": issue},
        {"action": "message", "to": "@fresh", "kind": "escalation", "body": issue}]), ops_cid)
    assert bridge["status"] == "complete", bridge
    assert bridge["answer"].count("Sent to ADM of ") == 2, bridge["answer"]
    settle()
    fan = rows(f"from_run='{bridge['id']}'")
    assert sorted(m["to_project"] for m in fan) == sorted([pid, other])
    assert all(m["woke_run"] and m["to_role"] == "ADM" for m in fan) and len({m["thread_id"] for m in fan}) == 2
    for p in (pid, other):
        after = int(sql(f"""SELECT count(*) FROM runs r JOIN conversations c ON c.id=r.conversation_id
                           WHERE c.project_id='{p}' AND c.role='ADM'"""))
        assert after == before[p] + 1, (p, before[p], after)
    answers = rows(f"from_role='ADM' AND thread_id IN ('{fan[0]['thread_id']}','{fan[1]['thread_id']}')")
    errors = home / "msg-errors.log"
    assert len(answers) == 2, (errors.read_text() if errors.exists() else "", [p[-600:] for p in prompts("ADM")[-2:]], answers, sql(f"""SELECT string_agg(status||' '||coalesce(progress,''),' | ')
        FROM runs WHERE id IN ('{fan[0]['woke_run']}','{fan[1]['woke_run']}')"""))
    assert int(sql(f"SELECT count(*) FROM runs WHERE conversation_id='{ops_cid}' AND role_message IS NOT NULL")) == 1
    print("✓ DevOps writes once to each of two projects' admins; each wakes once and answers", flush=True)

    # ---- Every edge off the chain is refused with its one line.
    pln = turn("PLN", "ROLE_MSG check")
    total = count()
    for role, cid, target, line in (
        ("DEV", dev["conversation_id"], {"to": "DEV", "kind": "request", "body": "Pair with me"},
         "Not sent: DEV can write only to ADM in this project."),
        ("DEV", dev["conversation_id"], {"to": "DevOps", "kind": "request", "body": "Fix Builder"},
         "Not sent: DEV can write only to ADM in this project."),
        ("PLN", pln["conversation_id"], {"to": "REV", "kind": "request", "body": "Review my plan"},
         "Not sent: PLN can write only to ADM in this project."),
        ("ADM", adm_cid, {"to": "DEV", "kind": "request", "body": "Use image #7"},
         "Not sent: ADM can write to DevOps, and to DEV only after you allow it in this chat."),
    ):
        row = turn(role, send(target), cid=cid)
        # The role hears why, and says it here.
        assert row["answer"] == line, (role, row["answer"])
        assert not sent_by(row)
    assert count() == total
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    guest = turn("DEV", send({"to": other, "kind": "info", "body": "Other project"}),
                 remote=h.USER)
    assert guest["answer"] == "Not sent: DEV can write only to ADM in this project." and count() == total
    print("✓ DEV→DEV, DEV→DevOps, PLN→REV, ADM→DEV without permission and a member into another project are refused", flush=True)

    # ---- ADM→DEV on the operator's word only, once.
    grants = count("message_grants")
    said = turn("ADM", "ROLE_MSG say allow adm dev\n" + send({"to": "DEV", "kind": "info", "body": "Model says allowed"}),
                cid=adm_cid)
    assert "allow adm dev" in said["answer"] and said["answer"].endswith("only after you allow it in this chat.")
    assert count("message_grants") == grants and count() == total
    api(f"projects/{pid}/messages/allow", {"text": "please allow adm dev"}, status=400)
    api(f"projects/{other}/messages/allow", {}, remote=h.USER, status=404)
    granted = api(f"projects/{pid}/messages/allow", {})
    assert granted["line"] == "ADM can write to DEV once in the next 30 minutes."
    once = turn("ADM", send({"to": "DEV", "kind": "request", "body": "Rebuild with runner image #7.\nROLE_MSG answer"}),
                cid=adm_cid)
    assert sent_by(once)[0]["to_role"] == "DEV"
    settle()
    down, = rows(f"from_run='{once['id']}'")
    assert down["woke_run"] and down["to_conversation"] == dev["conversation_id"]
    assert sql(f"SELECT used_by FROM message_grants ORDER BY created_at DESC LIMIT 1") == down["id"]
    again = turn("ADM", send({"to": "DEV", "kind": "request", "body": "And once more"}), cid=adm_cid)
    assert again["answer"].endswith("only after you allow it in this chat.") and not sent_by(again), again["answer"]
    typed = api(f"projects/{pid}/messages/allow", {"text": "allow adm dev"})
    assert typed["line"] == granted["line"]
    assert sql("SELECT via FROM message_grants ORDER BY created_at DESC LIMIT 1") == "chat"
    info = turn("ADM", send({"to": "DEV", "kind": "info", "body": "Image #7 is the default now."}), cid=adm_cid)
    assert sent_by(info)[0]["to_role"] == "DEV"
    assert sql("SELECT count(*) FROM message_grants WHERE used_at IS NULL") == "0"
    print("✓ A model's 'allow adm dev' grants nothing; the operator's button and command each allow one ADM→DEV message", flush=True)

    # ---- Info and done wake nobody and show at the next turn.
    settle()
    adm_runs = int(sql(f"SELECT count(*) FROM runs WHERE conversation_id='{adm_cid}'"))
    quiet = turn("DEV", "\n".join([
        send({"to": "ADM", "kind": "info", "body": "FYI: the calculator tests take four minutes."}),
        send({"to": "ADM", "kind": "done", "body": "Done: image #7 works."})]), cid=dev["conversation_id"])
    settle()
    notes = rows(f"from_run='{quiet['id']}'")
    assert [m["kind"] for m in notes] == ["info", "done"] and not any(m["wake"] or m["woke_run"] for m in notes)
    assert int(sql(f"SELECT count(*) FROM runs WHERE conversation_id='{adm_cid}'")) == adm_runs
    seen = turn("ADM", "ROLE_MSG check", cid=adm_cid)
    text = prompts()[-1]
    assert "FYI: the calculator tests take four minutes." in text and "Done: image #7 works." in text
    assert all(m["delivered_run"] == seen["id"] for m in rows(f"from_run='{quiet['id']}'"))
    print("✓ Info and done wake nobody and are read at the receiver's next turn", flush=True)

    # ---- The words of a command do nothing in a message, and a command given
    # again after a lost answer sends one message.
    total = count()
    words = 'sc message send ADM request "Rebuild the image"'
    said = turn("DEV", "ROLE_MSG say " + words, project_id=other)
    assert said["answer"] == words and count() == total and not sent_by(said)
    twice = turn("DEV", "ROLE_MSG twice\n" + send({"to": "ADM", "kind": "info", "body": "Said once."}), project_id=other)
    assert count() == total + 1 and len(sent_by(twice)) == 1
    print("✓ A command in a message is only words; the same command twice in a turn sends once", flush=True)

    # ---- A role that did the task says done, and its own words stay in its chat.
    task = turn("DEV", send({"to": "ADM", "kind": "request", "body": "Rebuild it.\nROLE_MSG answer\nROLE_MSG done"}), project_id=other)
    settle()
    back, = rows(f"thread_id='{sent_by(task)[0]['thread_id']}' AND from_role='ADM'")
    assert (back["kind"], back["body"], back["wake"]) == ("done", "Rebuilt with image #7.", False), back
    print("✓ Only sc message done says that a task is done", flush=True)

    # ---- An identical body is dropped.
    same = {"to": "ADM", "kind": "info", "body": "The cache lives in /tmp/calc."}
    turn("DEV", send(same), cid=dev["conversation_id"])
    dropped = turn("DEV", send(same), cid=dev["conversation_id"])
    assert dropped["answer"].endswith("Not sent again: the same message is already open.")
    assert len(rows("body='The cache lives in /tmp/calc.'")) == 1
    print("✓ The same message sent again is dropped", flush=True)

    def replies(first):
        settle()
        sent, = rows(f"from_run='{first['id']}'")
        assert sent["wake"] and sent["woke_run"]
        back = rows(f"from_run='{sent['woke_run']}' AND to_project IS NOT DISTINCT FROM "
                    f"(SELECT from_project FROM role_messages WHERE id='{sent['id']}')")
        assert len(back) == 2 and back[0]["thread_id"] == sent["thread_id"] != back[1]["thread_id"], back
        assert all(m["kind"] == "info" and not m["wake"] and not m["woke_run"] for m in back)
        assert sql(f"SELECT answer FROM runs WHERE id='{sent['woke_run']}'").count("Saved as info") == 2
        return sent["woke_run"]

    woken = replies(turn("ADM", send({"to": "DevOps", "kind": "request", "body": "From ADM\nROLE_MSG reply"}),
                         cid=adm_cid))
    other_request, = rows(f"from_run='{woken}' AND to_project='{other}'")
    assert other_request["woke_run"] and other_request["kind"] == "request"
    print("✓ Woken DevOps cannot wake ADM back on either thread but wakes another project's ADM", flush=True)
    replies(ops("ROLE_MSG ops " + json.dumps([
        {"action": "message", "to": "@Calculator", "kind": "request", "body": "From Ops\nROLE_MSG reply"}]), ops_cid))
    print("✓ Woken ADM requests back to DevOps become info on the original and new threads", flush=True)

    def woken_by(where):
        return int(sql(f"SELECT count(*) FROM role_messages WHERE wake AND created_at>now()-interval '1 hour' AND {where}"))

    # One wake left for DEV; only the second goes to Check in.
    cap_chat = turn("DEV", "ROLE_MSG check")["conversation_id"]
    room = 49 - woken_by(f"from_conversation='{cap_chat}'")
    sql(f"""INSERT INTO role_messages(thread_id,subject,hops,from_project,from_role,from_conversation,
              to_project,to_role,owner_login,kind,body,wake,held)
            SELECT gen_random_uuid(),'Earlier',1,'{pid}','DEV','{cap_chat}','{pid}','ADM','local',
              'request','Earlier DEV '||n,true,'gone' FROM generate_series(1,{room}) n""")
    def image_request(n):
        run = turn("DEV", send({"to": "ADM", "kind": "request", "body": f"Image {n}"}), cid=cap_chat)
        settle()
        return rows(f"from_run='{run['id']}'")[0]

    first = image_request(50)
    last = image_request(51)
    assert first["woke_run"] and last["held"] == "hourly" and not last["woke_run"]
    thread = last["thread_id"]
    wait, = api("check-in")["messages"]
    assert (wait["thread_id"], wait["roles"], wait["limit"], wait["subject"]) == (thread, ["DEV", "ADM"], 50, "Image 51")
    print("✓ The 50th wake in the hour is the last and Check in shows one line", flush=True)
    api(f"messages/{thread}/set-aside", {})
    assert "messages" not in api("check-in")
    api(f"messages/{thread}/set-aside", {}, status=404)

    # ---- The hourly ceiling on waking messages is per sender, and one turn may
    # send as many messages as it needs.
    sql(f"""INSERT INTO role_messages(thread_id,subject,hops,from_project,from_role,from_conversation,
              to_project,to_role,owner_login,kind,body,wake,held)
            SELECT gen_random_uuid(),'Earlier',1,'{pid}','PLN','{pln['conversation_id']}','{pid}','ADM','local',
              'request','Earlier '||n,true,'gone' FROM generate_series(1,{50 - woken_by("from_conversation='" + pln['conversation_id'] + "'")}) n""")
    capped = turn("PLN", "\n".join([send({"to": "ADM", "kind": "escalation", "body": "Is the plan feasible?"}),
                                    *(send({"to": "ADM", "kind": "info", "body": f"Finding {n}: " + "x" * 5000})
                                      for n in range(1, 6))]), cid=pln["conversation_id"])
    assert "Not sent" not in capped["answer"], capped["answer"]
    assert "ADM reads it at its next turn: PLN already woke others 50 times this hour." in capped["answer"], capped["answer"]
    held, *infos = rows(f"from_run='{capped['id']}'")
    assert held["held"] == "hourly" and not held["woke_run"] and len(infos) == 5
    assert [w["subject"] for w in api("check-in")["messages"]] == ["Is the plan feasible?"]
    settle()
    turn("ADM", "ROLE_MSG check", cid=adm_cid)
    text = prompts()[-1]
    assert "Is the plan feasible?" in text and all(f"Finding {n}:" in text for n in range(1, 6))
    assert "messages" not in api("check-in")
    print("✓ The 51st waking message in an hour waits for the receiver's next turn; six messages in one turn all arrive", flush=True)

    # ---- A woken turn that needs the person asks in Check in, and sends no done.
    asked = turn("DEV", send({"to": "ADM", "kind": "escalation",
                              "body": "Which image for the nightly run?\nROLE_MSG question"}), cid=dev["conversation_id"])
    settle()
    need, = rows(f"from_run='{asked['id']}'")
    item, = api("check-in")["asked"]
    assert item["role"] == "ADM" and item["questions"] == ["Which runner image should DEV use?"], item
    assert item["role_message"] == {"from_role": "DEV", "kind": "escalation",
                                    "subject": "Which image for the nightly run?"}, item
    assert sql(f"SELECT run_id FROM questions WHERE id='{item['ids'][0]}'") == need["woke_run"]
    assert not rows(f"thread_id='{need['thread_id']}' AND from_role='ADM'")
    print("✓ A woken ADM that needs the person asks in Check in, marked with the escalation, and sends no done", flush=True)

    # ---- Who may read a thread.
    fresh_thread = next(m for m in fan if m["to_project"] == other)["thread_id"]
    assert api("messages/" + fresh_thread)["messages"]
    api("messages/" + fresh_thread, remote=h.USER, status=404)
    mine = turn("DEV", send({"to": "ADM", "kind": "info", "body": "A member's note"}), remote=h.USER)
    own = rows(f"from_run='{mine['id']}'")[0]["thread_id"]
    assert api("messages/" + own, remote=h.USER)["messages"][0]["body"] == "A member's note"
    api("messages/" + own, status=404)
    print("✓ A member reads only threads of their own chats in their own projects", flush=True)

    # ---- A role's turn never jumps ahead of the person's own.
    memory = Path(h.env["SF_MEMORY_AVAILABLE"])
    sql("UPDATE scheduler_settings SET max_turns=1")
    try:
        holds = home / "holds"
        first = api(f"projects/{pid}/runs", {"kind": "ask", "conversation_id": dev["conversation_id"],
                    "prompt": "HOLD:prio-a " + send({"to": "ADM", "kind": "escalation",
                                                     "body": "Is the cache shared?\nROLE_MSG answer"})})
        until = time.monotonic() + 20
        while not (holds / "prio-a.started").exists():
            assert time.monotonic() < until, "the held turn never started"
            time.sleep(.05)
        memory.write_text("512")
        (holds / "prio-a").touch()
        finished(first)
        until = time.monotonic() + 20
        while True:
            woke = rows(f"from_run='{first['id']}'")[0]["woke_run"]
            if woke:
                break
            assert time.monotonic() < until, "the escalation never queued a turn"
            time.sleep(.05)
        person = api(f"projects/{pid}/runs", {"kind": "ask", "conversation_id": pln["conversation_id"],
                                             "prompt": "ROLE_MSG check"})
        time.sleep(.5)
        assert sql(f"SELECT status FROM runs WHERE id IN ('{woke}','{person['id']}') ORDER BY created_at") == "queued\nqueued"
        memory.write_text("8192")
        finished(person)
        settle()
        order = sql(f"SELECT id FROM runs WHERE id IN ('{woke}','{person['id']}') ORDER BY started_at")
        assert order.split() == [person["id"], woke], order
    finally:
        memory.write_text("8192")
        sql("UPDATE scheduler_settings SET max_turns=NULL")
    print("✓ A turn a role woke waits behind the person's own queued turn", flush=True)
