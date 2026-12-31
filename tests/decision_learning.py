"""Filing decisions and preferences against a disposable host, fake Codex and
a loopback Jev: each is the person's own and in force at once, whatever Jev
does. No provider account or real key is used."""
import json
import re
import secrets
import subprocess
import time
import uuid
from pathlib import Path

from attach import put
from jev_upstream import Jev
from vault_upstream import closed_origin, route


def check(h, project, fresh, *, review=False, advice=False, joined=False):
    key = "ts" + "-" + "test" + secrets.token_hex(12)
    fake = Jev(key)
    route(h.env, closed_origin())
    h.env["SF_VAULT_UPSTREAM_TYPESAFE"] = fake.origin
    if review or joined:
        home = Path(h.env["CODEX_HOME"])
        (home / "fixture-models.json").write_text(json.dumps([
            {"model": "gpt-6.2-sol", "displayName": "Sol", "description": "Fixture Sol", "isDefault": True,
             "supportedReasoningEfforts": [{"reasoningEffort": e} for e in ("low", "medium", "high")]}]))
    h.stop()
    h.launch()
    try:
        submit = submitter(h, project["id"])
        if advice:
            import review_advice
            review_advice.exercise(h, project, fake, key, submit)
        elif review:
            import decision_review
            decision_review.exercise(h, project, fresh, fake, key, submit)
        elif joined:
            import joined_pass
            joined_pass.exercise(h, project, fresh, fake, key, submit)
        else:
            exercise(h, project, fresh, fake, key, submit)
        assert not fake.problems, fake.problems
        h.stop()
        assert key not in (h.state.parent / "daemon.log").read_text(errors="replace")
    finally:
        fake.close()


def submitter(h, pid):
    api = h.request
    url = f"projects/{pid}"
    home = Path(h.env["CODEX_HOME"])
    chat = []

    def submit(message, *args, remote=None, folder=home, new=False, **request):
        """One turn in the same chat: the person's message, and what the lead submits."""
        (folder / "submit.json").write_text(json.dumps(args))
        begun = time.monotonic()
        started = api(url + "/runs", {"kind": "ask", "prompt": message + "\n\nDECIDE_SUBMIT", "request_id": str(uuid.uuid4()),
                                      **({"conversation_id": chat[-1]} if chat and not new and not remote else {}), **request},
                      remote=remote)
        until = time.monotonic() + 60
        while time.monotonic() < until:
            row = next(r for r in api("state?conversation=" + started["conversation_id"], remote=remote)["runs"]
                       if r["id"] == started["id"])
            if row["status"] not in ("queued", "running"):
                break
            time.sleep(.1)
        assert row["status"] == "complete", row
        if not remote:
            chat.append(row["conversation_id"])
        row["answers"] = json.loads(row["answer"].rsplit("\n", 1)[1])
        row.setdefault("records", [])
        row["took"] = time.monotonic() - begun
        return row

    return submit


def member_home(h):
    profile = Path(h.request("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()
    return profile / ".codex"


def exercise(h, project, fresh, fake, key, submit):
    api = h.request
    pid = project["id"]
    url = f"projects/{pid}"
    home = Path(h.env["CODEX_HOME"])

    def state(remote=None, project=pid):
        return api("state?project=" + project, remote=remote)

    def shown(remote=None):
        return {d["body"]: d for d in state(remote)["decisions"]}

    def preferences(project=pid, remote=None):
        return {p["body"]: p for p in state(remote, project)["personal_preferences"]}

    def context(project=pid, remote=None, **kw):
        turn = api(f"projects/{project}/runs", {"kind": "ask", "prompt": "repeat context", **kw}, remote=remote)
        if remote is None:
            return h.wait_for(turn, "complete")["answer"]
        until = time.monotonic() + 60
        while time.monotonic() < until:
            row = next(r for r in api("state?conversation=" + turn["conversation_id"], remote=remote)["runs"]
                       if r["id"] == turn["id"])
            if row["status"] == "complete":
                return row["answer"]
            time.sleep(.1)
        raise AssertionError(turn)

    def file(said, *filings, **request):
        return submit(said, *filings, new=True, **request)

    def entry(record, remote=None, status=200):
        return api(f"entries/{record['id']}", remote=remote, status=status)

    def stored():
        return h.sql("SELECT (SELECT count(*) FROM decisions)+(SELECT count(*) FROM preferences)")

    page = {"at": "TypeSafe", "url": "https://console.typesafe.ai/keys"}
    assert api("server/decisions") == {"jev": False, "limit": 20, "key": "missing", "key_page": page}
    api("server/decisions", {"jev": True}, remote=h.USER, status=403)
    api("server/decisions", remote=h.USER, status=403)
    # The one limit is a setting of the server: 5 to 50, by its owner only.
    for outside in (4, 51):
        api("server/decisions", {"limit": outside}, status=400)
    api("server/decisions", {"limit": 30}, remote=h.USER, status=403)
    assert api("server/decisions", {"limit": 30})["limit"] == 30
    assert api("server/decisions", {"limit": 20}) == {"jev": False, "limit": 20, "key": "missing", "key_page": page}

    stream = api(url + "/streams", {"name": "Billing", "purpose": "Invoices and payments"})
    feature = api(url + "/features", {"title": "Payment portal", "status": "next", "stream_id": stream["id"]})
    another = api(url + "/features", {"title": "Reports", "status": "next"})

    # Whatever Jev does, a filing is in force when the tool answers: Jev off,
    # Jev that would take 30 seconds, and Jev that scores everything 0.05.
    # The line shares no word with what the person said.
    def with_jev(n):
        if n == 1:
            assert api("server/decisions", {"jev": True})["key"] == "missing"
            api("vault/entries", {"name": "TypeSafe", "kind": "typesafe", "value": key})
            assert api("server/decisions")["key"] == "present"
            fake.delay = 30
        if n == 2:
            fake.delay = 0
            fake.sure(lasting=.05, faithful=.05, p=.05)

    cases = (("Bills should go out with one common money unit.", "Show every invoice total in euros.", "Answer briefly."),
             ("Guests must never get mail from us.", "Send no notifications to visitors.", "Lead with a table."),
             ("Old paperwork has to stay findable.", "Keep archived invoices searchable.", "Use metric units."))
    for n, (said, rule, habit) in enumerate(cases):
        with_jev(n)
        assert not set(said.lower().rstrip(".").split()) & set(rule.lower().rstrip(".").split())
        row = file(said, {"body": rule}, {"action": "record_preference", "body": habit, "global": n == 1})
        assert row["took"] < 10 and all(ok for ok, _ in row["answers"]), row
        assert row["answers"][0][1].endswith(" recorded, in force: " + rule), row["answers"]
        assert ("all their projects" if n == 1 else "this project") in row["answers"][1][1], row["answers"]
        decision, preference = row["records"]
        assert (decision["kind"], decision["action"], decision["title"]) == ("decision", "noted", "Decision recorded")
        assert (preference["kind"], preference["action"], preference["title"]) == (
            "preference", "noted", "Global preference recorded" if n == 1 else "Project preference recorded")
        mine = shown()[rule]
        assert (mine["status"], mine["mine"], mine["by_hand"], mine["mark"]) == ("active", True, False, None), mine
        assert preferences()[habit]["global"] == (n == 1)
        # In a new chat's prompt, with the person's messages of that turn as evidence.
        told = context()
        assert rule in told and habit in told
        for record in (decision, preference):
            assert entry(record)["evidence"] == [said + "\n\nDECIDE_SUBMIT"], entry(record)
        assert not fake.seen, fake.seen
    assert api("server/decisions")["key"] == "present"
    # A project preference is listed in its project, a global one in each,
    # and so in a new chat's prompt. A decision stays in its project.
    assert set(preferences(fresh["id"])) == {cases[1][2]}
    assert set(preferences()) == {habit for _, _, habit in cases}
    here, there = context(), context(fresh["id"])
    assert f"Project preferences:\n- {cases[2][2]}\n- {cases[0][2]}\nGlobal preferences:\n- {cases[1][2]}\n" in here, here
    assert f"Global preferences:\n- {cases[1][2]}\n" in there and "Project preferences" not in there, there
    assert not any(text in there for row in cases for text in (row[1], row[0])) and cases[0][2] not in there, there
    print("✓ A decision and a preference are in force at once with Jev off, timing out and scoring 0.05, "
          "with the turn's messages as evidence and nothing sent to Jev.", flush=True)

    # A chat on a card files for the stream of that card, and the card stays
    # on the decision as where it was made. With project it is for the whole
    # project. A chat without a card files without a stream, to be asked.
    scoped, wide = "The portal must work without network access.", "Every screen works offline."
    row = file("Offline matters here and everywhere.", {"body": scoped}, {"body": wide, "project": True},
               feature_id=feature["id"])
    assert len(row["records"]) == 2, row
    assert (shown()[scoped]["stream"]["id"], shown()[scoped]["made_on"]["id"]) == (stream["id"], feature["id"])
    assert (shown()[wide]["stream"], shown()[wide]["made_on"]["id"]) == (None, feature["id"])
    assert shown()[cases[0][1]]["stream"] is None
    unplaced = lambda body: h.sql("SELECT j.unplaced FROM entry_jobs j JOIN decisions d ON d.id=j.entry_id "
                                  f"WHERE d.body='{body}' AND j.finished_at IS NULL")
    assert (unplaced(scoped), unplaced(wide), unplaced(cases[0][1])) == ("f", "f", "t")
    # No line is on a card: a card can be saved with the decisions it has.
    assert not shown()[scoped]["features"]
    card = next(f for f in api(url + "/plan")["features"] if f["id"] == feature["id"])
    assert card["decisions"] == []
    # A decision holds for its stream: work on any feature of the stream is
    # given it under the stream's decisions, with the feature it was made on.
    # Work elsewhere is not. Its feature moved away: it stays where it was.
    sibling = api(url + "/features", {"title": "Refunds", "status": "next", "stream_id": stream["id"]})
    made = f"Decision #{shown()[scoped]['number']} · {scoped} · from Feature #{feature['number']} · Payment portal\n"
    for card in (feature, sibling):
        told = context(feature_id=card["id"])
        own, _, rest = told.partition(f"Stream decisions, Stream #{stream['number']} · Billing:\n")[2].partition(
            "Whole-project decisions:\n")
        assert own == "- " + made and f"· {wide} · from Feature #{feature['number']} · Payment portal\n" in rest, told
    for told in (context(feature_id=another["id"]), context()):
        assert scoped not in told and wide in told and "Stream decisions" not in told, told
    assert scoped not in context(fresh["id"]) and wide not in context(fresh["id"])
    elsewhere = api(url + "/streams", {"name": "Archive", "purpose": "What is kept"})
    card = next(f for f in api(url + "/plan")["features"] if f["id"] == feature["id"])
    api(url + "/features", {**card, "stream_id": elsewhere["id"]})
    assert shown()[scoped]["stream"]["id"] == stream["id"]
    assert made in context(feature_id=sibling["id"]) and scoped not in context(feature_id=feature["id"])
    card = next(f for f in api(url + "/plan")["features"] if f["id"] == feature["id"])
    api(url + "/features", {**card, "stream_id": stream["id"]})

    # A field it has no use for is refused by name. The same line again is the same decision.
    old = "Totals carry two decimals."
    row = file("Two decimals on totals.", {"body": old, "words": "Not what was said"}, {"body": old}, {"body": old})
    assert row["answers"][0] == [False, "Nothing saved: record_decision does not take words. It takes body, project."]
    assert re.fullmatch(r"Decision #\d+ recorded, in force: " + re.escape(old), row["answers"][1][1]), row["answers"]
    assert row["answers"][2] == [True, row["answers"][1][1].replace("recorded,", "is recorded already,")], row["answers"]
    assert len(row["records"]) == 1 and shown()[old]["status"] == "active", row
    assert entry(row["records"][0])["evidence"] == ["Two decimals on totals.\n\nDECIDE_SUBMIT"]

    # Refused, and nothing saved: more than 280 characters, an
    # unknown field, an action that no longer exists, a vault value in the line.
    held = "hold" + secrets.token_hex(10)
    api("vault/entries", {"name": "Held", "kind": "custom", "value": held})
    before = stored()
    row = file("Go on.", {"body": "é" * 281}, {"body": "Trust me", "score": 1},
               {"action": "accept_decision", "number": 1}, {"body": "The key is " + held}, {"body": " "})
    assert not any(ok for ok, _ in row["answers"]) and not row["records"] and stored() == before, row["answers"]
    assert row["answers"][0][1] == "Not recorded. Send it as one line of at most 280 characters. It has 281.", row["answers"]
    # Where the person said nothing, nothing is recorded: a turn of files alone.
    (home / "submit.json").write_text(json.dumps([{"body": "Nobody said this."}]))
    sent = put(h, f"projects/{pid}/files?name=DECIDE_SUBMIT.txt", b"a file and no words")
    silent = h.wait_for(api(url + "/runs", {"kind": "ask", "prompt": "", "files": [sent["id"]]}), "complete")
    (ok, why), = json.loads(silent["answer"].rsplit("\n", 1)[1])
    assert not ok and why == "Only what the person said in this chat can be recorded." and stored() == before, why
    assert not silent.get("records") and "Nobody said this." not in shown() and not fake.seen
    print("✓ Stream, whole project and no stream. The same line again is recorded once. A line that is not one, "
          "a secret and a turn without the person's words save nothing.", flush=True)

    # A member's filing is theirs and in force. Teammates read the line and
    # never the evidence; a preference is its owner's alone. Only the owner
    # edits or retires.
    remote = member_home(h)
    word, body, taste = "private-words-of-member", "Keep customer exports encrypted.", "Reply in Dutch."
    row = submit(word, {"body": body}, {"action": "record_preference", "body": taste}, remote=h.USER, folder=remote)
    theirs, private = row["records"]
    assert all(ok for ok, _ in row["answers"]) and theirs["title"] == "Decision recorded"
    seen = shown()[body]
    assert (seen["status"], seen["mine"], seen["author"]) == ("active", False, h.USER), seen
    assert shown(h.USER)[body]["mine"] and not shown(h.USER)[rule]["mine"]
    assert word not in json.dumps(state()) and "sources" not in seen
    assert entry(theirs, h.USER)["evidence"] == [word + "\n\nDECIDE_SUBMIT"]
    assert "evidence" not in entry(theirs) and entry(theirs)["entry"]["body"] == body
    entry(private, status=404)
    assert taste not in json.dumps(state()) and set(preferences(remote=h.USER)) == {taste}
    revision = entry(theirs)["entry"]["revision"]
    api(f"entries/{theirs['id']}", {"revision": revision, "body": "Not mine to change."}, status=403)
    api(f"entries/{theirs['id']}/retire", {"revision": revision}, status=403)
    api(f"entries/{private['id']}/retire", {"revision": 1}, status=404)
    # Readable, not told: each member's new chat holds that member's entries
    # and none of the other's.
    mine, theirs_told = context(), context(remote=h.USER)
    assert body not in mine and taste not in mine and rule in mine, mine
    assert body in theirs_told and taste in theirs_told, theirs_told
    assert not any(text in theirs_told for row in cases for text in row[1:]) and wide not in theirs_told, theirs_told

    # What approval and feedback were is gone.
    for path, sent in ((f"decisions/{theirs['id']}/defer", {}), (f"decisions/{theirs['id']}/feedback", {"positive": True}),
                       (f"decisions/{theirs['id']}/accept", {}), (f"preferences/{private['id']}/feedback", {"positive": True})):
        api(path, sent, status=404)
        api(path, sent, remote=h.USER, status=404)
    assert not api("check-in").get("decisions") and "deferred" not in seen and "positive" not in seen
    print("✓ A member's filing is in force and theirs, read by teammates without its evidence. "
          "The approval and feedback routes answer not found.", flush=True)

    # Kind and place change in place, in force at once. A decision cannot be global.
    moving, = file("Tables, please.", {"body": "Answer in tables."})["records"]

    def change(record, **fields):
        now = entry(record)
        return api(f"entries/{now.get('now', now['entry'])['id']}",
                   {"revision": now.get("now", now["entry"])["revision"], **fields})["entry"]

    api(f"entries/{moving['id']}", {"revision": 1, "place": "global"}, status=400)
    api(f"entries/{moving['id']}", {"revision": 7, "place": "stream", "stream": stream["id"]}, status=409)
    placed = change(moving, place="stream", stream=stream["id"])
    assert (placed["id"], placed["stream"]["id"], placed["by_hand"]) == (moving["id"], stream["id"], True), placed
    # One stream to another, and a stream to the whole project.
    other = api(url + "/streams", {"name": "Reports", "purpose": "What is printed and exported"})
    moved = change(moving, place="stream", stream=other["id"])
    assert (moved["id"], moved["stream"]["id"], moved["status"]) == (moving["id"], other["id"], "active"), moved
    whole = change(moving, place="project")
    assert (whole["id"], whole["stream"], whole["status"]) == (moving["id"], None, "active"), whole
    assert "Answer in tables." in shown() and "Answer in tables." in context()
    preference = change(moving, kind="preference")
    assert (preference["kind"], preference["project_id"], preference["status"]) == ("preference", pid, "active")
    assert "Answer in tables." in preferences() and "Answer in tables." not in shown()
    assert "Answer in tables." in context() and "Answer in tables." not in context(fresh["id"])
    everywhere = change(preference, place="global")
    assert everywhere["id"] == preference["id"] and everywhere["global"]
    assert "Answer in tables." in preferences(fresh["id"])
    assert "Answer in tables." in context() and "- Answer in tables.\n" in context(fresh["id"])
    was = entry(moving)
    assert (was["entry"]["status"], was["entry"]["retired_why"], was["now"]["id"]) == ("superseded", "edited", preference["id"])
    back = change(preference, kind="decision", project=pid)
    assert (back["kind"], back["status"], back["stream"]) == ("decision", "active", None), back
    assert "Answer in tables." in shown() and "Answer in tables." in context()
    # A decision to a global preference in one step, and back.
    direct = change(back, kind="preference", place="global")
    assert (direct["kind"], direct["global"], direct["status"]) == ("preference", True, "active"), direct
    assert "Answer in tables." in preferences(fresh["id"]) and "Answer in tables." not in shown()
    back = change(direct, kind="decision", project=pid)
    assert (back["kind"], back["status"], back["stream"]) == ("decision", "active", None), back
    assert "Answer in tables." in shown() and "Answer in tables." in context()
    assert h.sql(f"SELECT count(*) FROM entry_jobs WHERE entry_id='{back['id']}' AND finished_at IS NULL") == "1"
    refused = subprocess.run(
        ["psql", "-X", "-v", "ON_ERROR_STOP=1", "-Atc",
         f"INSERT INTO decisions(project_id,author,body,status) VALUES(NULL,'{h.OWNER}','A global decision','active')"],
        env={**h.env, "PGHOST": str(h.state / "pg"), "PGDATABASE": "postgres"}, text=True, capture_output=True)
    assert refused.returncode and "null value" in refused.stderr, refused
    # Retire: out of force at once, and still readable.
    gone = api(f"entries/{back['id']}/retire", {"revision": back["revision"]})["entry"]
    assert (gone["status"], gone["retired_why"]) == ("obsolete", "retired")
    assert "Answer in tables." not in shown() and "Answer in tables." not in context()
    assert any(d["id"] == back["id"] for d in api(url + "/entries/retired")["decisions"])
    api(url + "/entries/retired", remote=h.USER)
    assert not any(d["id"] == back["id"] for d in api(url + "/entries/retired", remote=h.USER)["decisions"])
    # The log holds what happened as codes and numbers, for its owner.
    log = api("entries/log?project=" + pid)
    assert {"moved", "retired"} <= {r["event"] for r in log["rows"]} and "Answer in tables" not in json.dumps(log)
    # A screen asks for the counts alone: the same numbers, without the rows.
    assert api("entries/log?counts=true&project=" + pid) == {"counts": log["counts"], "long_waiting": log["long_waiting"]}
    assert not any(r["entry_id"] == back["id"] for r in api("entries/log?project=" + pid, remote=h.USER)["rows"])
    api("server/decisions/log", remote=h.USER, status=403)
    assert all(set(t) == {"event", "action", "reason", "count"} for t in api("server/decisions/log")["totals"])
    print("✓ Kind and place change in place: one stream to another, a stream to the whole project, a decision to a "
          "global preference in one step and back. The database refuses a global decision. Retire and the log.", flush=True)

    # The screens: the three lines under one reply, an entry read as for one case,
    # a teammate's decision and what of the teammate must never show.
    mine, pref = "Never notify guests by text message.", "Use short summaries."
    row = file("Guests get no texts. Keep answers short.", {"body": mine}, {"action": "record_preference", "body": pref},
               {"action": "record_preference", "body": "Write dates as day, month, year.", "global": True},
               {"body": "Skip the changelog entry."})
    # An agent does not repeat the receipts, which hold the text; the stand-in did, for this test.
    h.sql(f"UPDATE runs SET answer='Both are recorded.' WHERE id='{row['id']}'")
    data = {"project": pid, "conversation": row["conversation_id"], "member": theirs["id"], "user": h.USER,
            "private": [word, taste], "billing": stream["id"], "reports": other["id"], "feature": feature["id"],
            "scoped": shown()[scoped]["id"]}
    data["mine"], data["pref"], data["everywhere"], data["once"] = (r["id"] for r in row["records"])
    h.sql(f"UPDATE decisions SET read_as='one_case',revision=revision+1 WHERE id='{data['once']}'")
    # What the engine's action Related leaves, as the store writes it: the mark and its receipt.
    # The worker that calls it is another unit; Undo here is the real one.
    h.sql(f"""INSERT INTO decision_related(decision_id,stream_id,score,set_by) VALUES('{data['scoped']}','{other['id']}',.8,'engine');
              UPDATE decisions SET revision=revision+1 WHERE id='{data['scoped']}';
              INSERT INTO entry_receipts(owner,project_id,conversation_id,action,entry_id,detail)
              VALUES('local','{pid}','{row['conversation_id']}','related','{data['scoped']}','{{"streams":["{other['id']}"]}}')""")
    # A long record that waits for its pass, and one a pass left as it is.
    data["waits"], data["rests"] = (api(url + "/decisions", {"body": f"# {title}\n\n" + "It rules several matters. " * 20})["id"]
                                    for title in ("Exports", "Retention"))
    h.sql(f"UPDATE decisions SET distil='rests',distil_from=NULL,distil_why='separate' WHERE id='{data['rests']}'")
    subprocess.run(["node", "tests/decision_learning.mjs", str(h.port), json.dumps(data)], check=True, timeout=160)

    # Jev failing or refusing the key changes nothing: it is not asked.
    current = shown()
    for fake.status, fake.delay in ((500, 0), (200, 30), (401, 0)):
        row = file("One more thing about currency.", {"body": f"Pounds are shown beside euros, case {fake.status}{fake.delay}."})
        assert row["took"] < 10 and len(row["records"]) == 1 and current.items() <= shown().items()
    assert not fake.seen and api("server/decisions")["key"] == "present"
    print("✓ A failing Jev, a slow one and a rejected key leave filing as it is.", flush=True)
