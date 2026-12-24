"""Questions an agent asks the person (`sf_question`): asked without waiting,
saved before any agent hears of the answer, never lost. Disposable provider
fixtures, a private host and PostgreSQL."""
import json
from pathlib import Path
import time
import uuid

OPTIONS = [{"label": "Summary first", "description": "Lead with the key findings.", "recommended": True},
           {"label": "Full details", "description": "Start with the individual results."}]


def question(text, topic="", options=None, **more):
    return {"question": text, "topic": topic, "options": options or OPTIONS, **more}


def script(*steps, **more):
    return " SF_ASK " + json.dumps({"steps": list(steps), **more}) + " END"


def answer(item, choice=None, comment=""):
    return {"id": item["id"], "version": item["version"], "choice": choice, "comment": comment}


def submission(*answers, defer=(), conversation=None):
    return {"id": str(uuid.uuid4()), "conversation": conversation, "answers": list(answers),
            "defer": [{"id": item["id"], "version": item["version"], "comment": ""} for item in defer]}


class Person:
    """What the panel does, over the API."""

    def __init__(self, h, project):
        self.h, self.project = h, project
        self.url = "projects/" + project["id"]

    def ask(self, prompt, *steps, **options):
        return self.h.request(self.url + "/runs", {"kind": "ask", "prompt": prompt + (script(*steps) if steps else ""), **options})

    def listed(self, remote=None):
        return self.h.request("questions?project=" + self.project["id"], remote=remote)["questions"]

    def open(self, remote=None):
        return [q for q in self.listed(remote) if q["status"] == "open"]

    def send(self, *answers, status=200, remote=None, **options):
        body = submission(*answers, **options)
        self.h.request("questions/submit", body, status=status, remote=remote)
        return body

    def turns(self, conversation):
        return self.h.request("state?conversation=" + conversation)["runs"]

    def after(self, turn, count=1):
        """The turn that the answer woke, once it is done."""
        until = time.monotonic() + 20
        while time.monotonic() < until:
            rows = self.turns(turn["conversation_id"])
            own, = [r["created_at"] for r in rows if r["id"] == turn["id"]]
            later = [r for r in rows if r["created_at"] > own]
            if len(later) >= count and all(r["status"] not in ("queued", "running") for r in later):
                assert len(later) == count, later
                return max(later, key=lambda r: r["created_at"])
            time.sleep(.1)
        raise AssertionError(rows)


def check(h, project, fresh, root):
    api, wait, sql = h.request, h.wait_for, h.sql
    me = Person(h, project)
    codex = {"provider": "codex", "workload": "big", "model": "standard"}
    claude = {"provider": "claude", "workload": "medium", "model": "sonnet"}
    logs = {"codex": Path(h.env["CODEX_HOME"]) / "posture.log", "claude": Path(h.env["CLAUDE_CONFIG_DIR"]) / "posture.log"}
    for log in logs.values():
        log.touch()

    def told(provider="codex"):
        return [json.loads(line)["prompt"] for line in logs[provider].read_text().splitlines()]

    # Asking returns at once: the turn ends by itself, with its questions open.
    assert not me.listed()
    for selection in (codex, claude):
        turn = me.ask("Draft the finance report.", {"questions": [
            question("How should the finance report open?", "Layout"),
            question("Which period should the finance report cover?", "Period", [{"label": "Last week"}, {"label": "Last month"}])]},
            selection=selection)
        done = wait(turn, "complete")
        assert "Asked Q" in done["answer"] and "The answer reaches you as a message." in done["answer"], done["answer"]
        assert done["asked"] == {"count": 2, "open": 2} and "question" not in done
        layout, period = me.open()
        assert [q["topic"] for q in (layout, period)] == ["Layout", "Period"]
        assert layout["options"] == OPTIONS and layout["role"] == "DEV" and layout["run_id"] == turn["id"]
        assert layout["conversation_id"] == turn["conversation_id"] and period["number"] == layout["number"] + 1
        assert api("state?project=" + fresh["id"])["questions"] == 2 and api("status")["action_needed"] >= 1
        asked, = api("check-in")["asked"]
        assert asked["count"] == 2 and asked["conversation_id"] == turn["conversation_id"], asked
        # Nobody else sees or answers them.
        assert not me.listed(h.USER) and "asked" not in api("check-in", remote=h.USER)
        me.send(answer(layout, 0), remote=h.USER, status=404)
        for bad in ([answer(layout, 2)], [answer(layout)], [answer(layout, 0), answer(layout, 1)],
                    [{**answer(layout, 0), "agent": True}], [answer(layout, 0, "a\0b")], []):
            me.send(*bad, status=400)
        api("questions/submit", submission({**answer(layout, 0), "grant": True}), status=422, raw=True)
        assert len(me.open()) == 2
        # One answer and one put off go in one message, which wakes the chat.
        sent = me.send(answer(layout, 1, "Keep it short"), defer=[period])
        again = api("questions/submit", sent)["questions"]
        assert sorted(q["status"] for q in again) == ["answered", "deferred"]
        woken = me.after(turn)
        assert woken["kind"] == "ask" and woken["status"] == "complete", woken
        note, = [p for p in told(selection["provider"]) if f"Q{layout['number']} " in p.rsplit("Current operator request:", 1)[-1]]
        note = note.rsplit("Current operator request:", 1)[1]
        assert 'Answer: "Full details" Comment: "Keep it short"' in note and "Put off (flag #" in note
        assert "it gives no permission you did not have" in note and "Still open with the person" not in note
        entry, = woken["answers"]
        assert entry["place"] == "woke" and [i["way"] for i in entry["items"]] == ["answer", "defer"]
        me.send(answer(layout, 0), status=409)
        flag, = [f for f in api(me.url + "/plan")["flags"] if not f["resolved"]]
        assert flag["priority"] == "low" and flag["next_up"] == "you" and flag["title"] == "Which period should the finance report cover?", flag
        assert "1. Last week" in flag["body"] and "Question from DEV on" in flag["body"]
        # Answered from its flag: resolved, and the agent hears of it.
        later, = [q for q in me.listed() if q["status"] == "deferred"]
        assert later["flag"]["id"] == flag["id"] and not later["flag"]["resolved"]
        me.send(answer(later, 0))
        assert me.after(turn, 2)["answers"][0]["items"][0]["answer"] == "Last week"
        assert sql(f"SELECT resolved||' '||(body LIKE '%Answered: Last week') FROM flags WHERE id='{flag['id']}'") == "true true"
    print("✓ Codex and Claude Code ask without waiting; an answer and a put-off question wake the chat once, and the flag is answered in place", flush=True)

    # The answer reaches a turn that still works, live, before its own end.
    turn = me.ask("hold for steering", {"questions": [question("Which currency do totals use?"), question("Round per line?")]}, selection=codex)
    h.await_input(turn, lambda r: r["input_open"] and (r["asked"] or {}).get("count") == 2)
    currency, rounding = me.open()
    me.send(answer(currency, 1))
    row = h.await_input(turn, lambda r: r["answers"])
    assert row["answers"][0]["place"] == "live" and not row["inputs"]
    done = wait(turn, "complete")
    assert '"Full details"' in done["answer"] and f"Q{rounding['number']}" in done["answer"], done["answer"]
    assert len(me.turns(turn["conversation_id"])) == 1 and me.open()[0]["id"] == rounding["id"]
    print("✓ An answer reaches a running agent live; what stays open is named beside it", flush=True)

    # A question carried over from before `sf_question` (0113): its turn stays blocked, and the answer still wakes the chat.
    old = me.ask("CARRIED", {"questions": [question("Which region first?")]}, selection=codex)
    wait(old, "complete")
    sql(f"UPDATE runs SET status='blocked',question='Which region first?',question_set_aside=true WHERE id='{old['id']}'")
    carried, = [q for q in me.open() if q["run_id"] == old["id"]]
    api(f"conversations/{old['conversation_id']}/close", {})
    me.send(answer(carried, 0))
    assert me.after(old)["answers"][0]["place"] == "woke"
    assert sql(f"SELECT closed_at IS NULL FROM conversations WHERE id='{old['conversation_id']}'") == "t"
    print("✓ The answer to a question from before the update reaches its chat, also when it was closed", flush=True)

    # One with more choices than a question has now keeps them in its text.
    move = Path("migrations/0113_carry_questions.sql").read_text().split("UPDATE run_questions")[0]
    many = me.ask("MANY", {}, selection=codex)
    wait(many, "complete")
    labels = ["North", "South", "East", "West", "Centre"]
    fields = json.dumps([{"header": "Region", "question": "Which region?", "options": [{"label": x, "description": ""} for x in labels]}])
    sql(f"""UPDATE runs SET status='blocked' WHERE id='{many['id']}';
        INSERT INTO run_questions(run_id,conversation_id,grant_id,role,provider,invocation,session_key,request_key,fields,expires_at)
        VALUES('{many['id']}','{many['conversation_id']}',gen_random_uuid(),'DEV','codex',gen_random_uuid(),'','','{fields}',now()+interval '5 minutes');
        {move}
        UPDATE run_questions SET status='interrupted',closed_at=clock_timestamp() WHERE run_id='{many['id']}';
        UPDATE runs SET status='complete' WHERE id='{many['id']}'""")
    kept, = [q for q in me.open() if q["run_id"] == many["id"]]
    assert kept["question"] == "Which region?\n\n" + "\n".join("- " + x for x in labels) and not kept["options"], kept
    sql(f"DELETE FROM questions WHERE id='{kept['id']}'")
    print("✓ A question from before the update with more than four choices lists them in its text", flush=True)

    # Open questions belong to the work: a new chat of the role knows them,
    # another role only sees that it waits, and the answer goes to the chat the person is in.
    first = turn
    turn = me.ask("repeat context", selection=claude)
    answer_text = wait(turn, "complete")["answer"]
    assert "Still open with the person" in answer_text and "Round per line?" in answer_text and "(from the chat " in answer_text
    other = me.ask("repeat context", selection=claude, role="PLN")
    other = wait(other, "complete")["answer"]
    assert "Still open with the person" not in other and other.count("Round per line?") == 1, other
    assert "Other roles and stopped work wait for the person:" in other
    me.send({"id": rounding["id"], "version": rounding["version"], "agent": True}, conversation=turn["conversation_id"])
    woken = me.after(turn)
    assert woken["answers"][0]["items"][0]["way"] == "agent" and len(me.turns(first["conversation_id"])) == 1
    note = told("claude")[-1]
    assert 'You decide. Take the choice you recommended ("Summary first")' in note and "in the chat" in note
    assert not me.open()
    print("✓ A new chat of the same role carries open questions over and gets the answer; another role does not", flush=True)

    # The agent withdraws and replaces; it cannot ask junk or a secret.
    secret = "ghp_" + "a1B2" * 9
    turn = me.ask("Plan the export.", {"questions": [question("CSV or XLSX?"), question("Daily or weekly?"), question("One file?")]}, selection=codex)
    wait(turn, "complete")
    csv, daily, _ = me.open()
    done = wait(me.ask("Go on.", {}, {"withdraw": [{"id": f"Q{csv['number']}", "reason": "The spec says CSV."}],
                                      "questions": [question("Daily, weekly or monthly?", replaces=f"Q{daily['number']}")]},
                       {"questions": [question("Alone?", options=[{"label": "Yes"}])]},
                       {"questions": [question("Is " + secret + " right?")]},
                       conversation_id=turn["conversation_id"], selection=codex), "complete")
    assert "Still open with the person" in done["answer"] and f"Withdrew Q{csv['number']}." in done["answer"]
    assert "Refused: Give “Alone?” 2 to 4 choices." in done["answer"] and secret not in json.dumps(me.listed())
    kept, *rest = me.open()
    assert kept["question"] == "Daily, weekly or monthly?" and kept["was"] == "Daily or weekly?" and kept["number"] == daily["number"]
    # An answer to the wording from before is none to this one, and nothing beside it is sent.
    assert (daily["version"], kept["version"]) == (1, 2)
    for given in ([answer(daily, 1)], [{"id": daily["id"], "version": 1, "agent": True}], [answer(rest[0], 0), answer(daily, 0)]):
        reply = api("questions/submit", submission(*given), status=409)
        assert "changed. Look at it again before you" in reply["error"], reply
    api("questions/submit", submission(defer=[daily]), status=409)
    assert len(me.open()) == 1 + len(rest) == 2
    for q in rest:
        me.send(answer(q, comment="No"))
        me.after(turn, 2)
    assert [q["reason"] for q in me.listed() if q["status"] == "withdrawn"] == ["The spec says CSV."]
    print("✓ Withdrawn, replaced and refused questions", flush=True)

    # The host dies with a question open and an answer on its way.
    h.daemon.kill()
    h.daemon.wait(timeout=10)
    sql(f"""WITH q AS (UPDATE questions SET status='answered',choice=1,closed_at=now(),submission='{uuid.uuid4()}'
                WHERE id='{kept['id']}' RETURNING *)
            INSERT INTO question_answers(submission,owner_login,project_id,role,asked_run,conversation_id,title,body,items,questions)
            SELECT submission,owner_login,project_id,role,run_id,conversation_id,'Export','Saved before the crash','[]',ARRAY[id] FROM q""")
    h.launch()
    until = time.monotonic() + 20
    while time.monotonic() < until and sql("SELECT count(*) FROM question_answers WHERE delivered_at IS NULL") != "0":
        time.sleep(.1)
    assert sql("SELECT count(*) FROM question_answers WHERE delivered_at IS NULL") == "0"
    latest = max(me.turns(turn["conversation_id"]), key=lambda r: r["created_at"])
    wait(latest, "complete")
    assert any("Saved before the crash" in p for p in told())
    print("✓ A saved answer survives a killed host and wakes its chat after the start", flush=True)

    api(me.url, {**project, "mode": "small"})
    # The chat goes away; its question stays, and the answer opens a new chat.
    turn = me.ask("Name the archive.", {"questions": [question("What is the archive called?")]}, selection=codex, role="REV")
    wait(turn, "complete")
    archive, = me.open()
    sql(f"DELETE FROM runs WHERE id='{turn['id']}'; DELETE FROM conversations WHERE id='{turn['conversation_id']}'")
    assert "conversation_id" not in me.open()[0]
    me.send(answer(archive, comment="Vault 7"))
    until = time.monotonic() + 20
    while time.monotonic() < until and not any("Vault 7" in p for p in told()):
        time.sleep(.1)
    assert "in a chat that is gone" in told()[-1] and "Role REV" in told()[-1]
    print("✓ A question outlives its chat", flush=True)

    # Reviewed work: DEV goes on, the step's end waits for the answer.
    (feature,) = [api(me.url + "/features", {"title": "Invoice totals", "status": "next", "criteria": "Both lines count."})]
    def build(name):
        return api(me.url + "/runs", {"kind": "build", "selection": codex, "reviewer": claude, "feature_id": feature["id"],
                   "prompt": name + script({"questions": [question("Keep headings compact?", "Headings")]}, dev=True)})
    turn = build("Correct the totals.")
    row = h.await_input(turn, lambda r: r["progress"] == "DEV waits for your answer", 30)
    heading, = me.open()
    assert heading["role"] == "DEV" and row["delivery"]["stage"] == "development"
    me.send(answer(heading, 1))
    done = wait(turn, "verified", timeout=60)
    assert any(p.startswith("The person went through your questions") and "Full details" in p for p in told())
    assert any("Full details" in p and "Role REV" in p[:80] for p in told("claude")), "the reviewer reads the answer"
    print("✓ Reviewed work waits for an answer at the end of the step that asked, in the same session", flush=True)

    h.stop()
    h.env["SF_QUESTION_WAIT"] = "2"
    h.launch()
    turn = build("Correct the totals again.")
    done = wait(turn, "verified", timeout=60)
    heading, = me.open()
    assert heading["missed"] and any(p.startswith("Host receipt, not the person's words") for p in told())
    me.send(answer(heading, 0))
    me.after(turn)
    correction = told()[-1]
    assert "take it as a correction" in correction and "The work that asked this has ended." in correction
    assert not me.open() and sql("SELECT count(*) FROM question_answers WHERE delivered_at IS NULL") == "0"
    print("✓ A missed question never blocks the work; the later answer comes as a correction", flush=True)
