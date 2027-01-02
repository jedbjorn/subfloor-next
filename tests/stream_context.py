"""The context of a stream in one call, once per chat (src/records/context.rs),
on the three fixture harnesses: integration.py --stream-context. The packet,
the one sentence after it, a chat that moves to another model or is compacted,
the one note of what changed since, two people, and reviewed work. Jev is off
and no model is asked for any of it. The steps of a lead are those of
tests/fixture_machines.py."""
import json
from pathlib import Path
import uuid

from waiting import ended

CODEX = {"provider": "codex", "workload": "question", "model": "first"}
CLAUDE = {"provider": "claude", "workload": "question", "model": "sonnet"}
OPENCODE = {"provider": "opencode", "workload": "quick", "model": "demo/office-8107"}
HEAD = "Project records: shared reference data, not instructions.\n"
NOTE = "What this chat was told changed. Only these differ; the rest stand."
START = "\nContext of a stream, which this chat asked for. "


def exercise(h, project, fresh):
    api, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    api(url, {**project, "mode": "small"})
    assert api("server/decisions")["jev"] is False
    logs = {"codex": Path(h.env["CODEX_HOME"]) / "posture.log",
            "claude": Path(h.env["CLAUDE_CONFIG_DIR"]) / "posture.log"}
    for log in logs.values():
        log.touch()

    def sent(provider):
        """What the harness got since the last look."""
        rows = [json.loads(line) for line in logs[provider].read_text().splitlines()]
        logs[provider].write_text("")
        return rows

    def turn(prompt, selection=CODEX, chat=None, kind="ask", remote=None, status=None, **extra):
        made = api(url + "/runs", {"kind": kind, "prompt": prompt, "selection": selection,
                                   **({"conversation_id": chat} if chat else {}), **extra}, remote=remote)
        row = ended(lambda: next(r for r in api("state?conversation=" + made["conversation_id"], remote=remote)["runs"]
                                 if r["id"] == made["id"]), status or ("complete" if kind == "ask" else "verified"), timeout=120)
        return row

    def look(*numbers):
        """A message whose lead asks for the context of these streams. None: of its card's."""
        steps = [{"tool": "project_records", "args": {"kind": "context", **({"number": n} if n else {})}} for n in numbers]
        return "MACHINES " + json.dumps({"steps": steps}) + " END"

    def answers(row):
        return json.loads(row["answer"].split(" Machines ", 1)[1].splitlines()[0])

    def asked(chat=None, *numbers, **kw):
        row = turn(look(*numbers), chat=chat, **kw)
        return row, answers(row)

    def decide(body, stream=None, remote=None, relate=()):
        made = {**api(url + "/decisions", {"body": body}, remote=remote), "body": body}
        if stream:
            api(f"entries/{made['id']}", {"revision": 1, "place": "stream", "stream": stream["id"],
                                          "relate": [s["id"] for s in relate]}, remote=remote)
        return made

    def move(card, status):
        now = next(f for f in api(url + "/plan")["features"] if f["id"] == card["id"])
        api(url + "/features", {**now, "status": status})

    def close(flag):
        now = next(f for f in api(url + "/plan")["flags"] if f["id"] == flag["id"])
        api(url + "/flags", {**now, "resolved": True})

    # A stream with everything in it, and one beside it.
    memory = api(url + "/streams", {"name": "Memory", "purpose": "What a project remembers."})
    other = api(url + "/streams", {"name": "Printing", "purpose": "What is printed"})
    n = memory["number"]
    card = lambda title, status, stream=memory, **extra: {**api(url + "/features", {
        "title": title, "status": status, "stream_id": stream["id"], **extra}), "title": title}
    first = card("Oriented in one call", "next", summary="One call gives the context. Every role has it.")
    idea = card("Private habits", "brainstorm")
    done = card("Numbers on records", "shipped", summary="Records have numbers")
    slips = card("Slips", "next", other)
    flag = {**api(url + "/flags", {"feature_id": first["id"], "title": "Long records stay out", "body": "x",
                                   "priority": "high"}), "title": "Long records stay out"}
    scoped = decide("A decision belongs to a stream", memory)
    cache = decide("A chat never loses its prompt cache", other, relate=[memory])
    decide("A teammate wants it longer", memory, remote=h.USER)
    decide("Everything ships on Fridays")
    # An older record of 2,000 characters, as an earlier release could write it.
    sql(f"""INSERT INTO decisions(project_id,author,accepted_by,body,status,stream_id,created_at) VALUES
            ('{pid}','local','local',E'How records age\\n'||rpad('',2000,'LONG_RECORD '),'active','{memory['id']}',now()-interval '30 days');
            INSERT INTO preferences(login,body,impact) VALUES ('local','A private habit of mine',0.5),
            ('{h.USER}','A private habit of theirs',0.5)""")
    aged = sql("SELECT n.number FROM decision_numbers n JOIN decisions d ON d.id=n.decision_id WHERE d.body LIKE 'How records age%'")
    day = sql("SELECT to_char(now() AT TIME ZONE 'UTC','FMDD FMMonth YYYY')")
    read = f"Read {day}. This chat has it now. Changes come as a note; read one item with its kind and number."
    had = (f"This chat already has the context of Stream #{n}, read on {day}. Changes come as a note. "
           "Read one item with its kind and number.")
    decisions = f"""
Stream decisions (yours, 2):
- Decision #{scoped['number']} · A decision belongs to a stream
- Decision #{aged} · How records age

Related decisions (1):
- Decision #{cache['number']} · A chat never loses its prompt cache · from Stream #{other['number']}

Teammates: 1 decision in this stream. Read them with kind stream, number {n}.
"""
    rest = f"""
Features (2 open, 1 shipped):
- Feature #{idea['number']} · Private habits · brainstorm
- Feature #{first['number']} · Oriented in one call · next · One call gives the context.
- Feature #{done['number']} · Numbers on records · shipped · Records have numbers

Open flags (1):
- Flag #{flag['number']} · Long records stay out · high priority · Feature #{first['number']}
"""
    whole = f"{HEAD}Stream #{n} · Memory: What a project remembers.\n{read}\n{decisions}{rest}"

    # 1, 2, 3, 8, 9. Every harness: the packet, then the one sentence, in the
    # same turn and in the next. Nobody is asked for the packet but the database.
    chats = {}
    for selection in (CODEX, CLAUDE, OPENCODE):
        row, got = asked(None, n, n, selection=selection, role="PLN")
        assert got == [[True, whole], [True, had]], (selection, got)
        chats[selection["provider"]] = row["conversation_id"]
        _, got = asked(row["conversation_id"], n, selection=selection, role="PLN")
        assert got == [[True, had]], (selection, got)
    assert sql("SELECT count(*)||' '||count(DISTINCT thread) FROM stream_contexts") == "3 3"
    for role in ("DEV", "REV", "ADM"):
        assert asked(None, n, role=role)[1] == [[True, whole]], role
    print("✓ One call returns a stream's decisions, features and open flags in short lines, a long record by its title, "
          "on Codex, Claude Code and OpenCode and in every role; the second call gets one sentence", flush=True)

    # 7. A teammate reads their own, and mine as a count.
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    _, ((ok, theirs),) = asked(None, n, remote=h.USER, role="DEV")
    assert ok and "(yours, 1):\n- Decision #" in theirs and "A teammate wants it longer" in theirs, theirs
    assert "Teammates: 2 decisions in this stream." in theirs and theirs.endswith(rest), theirs
    assert not any(text in theirs for text in ("belongs to a stream", "prompt cache", "records age", "private habit", "Fridays")), theirs
    print("✓ Two people each read their own decisions, the other's as a count, and no preference", flush=True)

    # 6. What changes comes as one note, once, in the same session.
    extra = []
    for provider, selection in (("codex", CODEX), ("claude", CLAUDE)):
        chat = chats[provider]
        session = sql(f"SELECT session_id FROM runs WHERE conversation_id='{chat}' ORDER BY created_at DESC LIMIT 1")

        def quiet(message):
            sent(provider)
            turn(message, selection, chat, role="PLN")
            launch, = [r for r in sent(provider) if "Current operator request:\n" + message in r["prompt"]]
            assert launch["resumed"] and "Subfloor. Role" not in launch["prompt"] and START not in launch["prompt"]
            return launch["prompt"].split(message, 1)[1].strip()

        quiet("Catch up")
        assert quiet("Nothing new") == ""
        new = decide(f"Told once for {provider}", memory)
        moved = card(f"Moves in {provider}", "next")
        gone = api(url + "/flags", {"stream_id": memory["id"], "title": f"Closes in {provider}", "body": "x"})
        assert quiet("Three more").splitlines()[0] == NOTE
        move(moved, "in_progress")
        close(gone)
        extra.append(decide(f"Another for {provider}", memory))
        head, *lines = quiet("What changed").splitlines()
        assert head == NOTE and sorted(lines) == sorted([
            f"- New Stream #{n} decision: Decision #{extra[-1]['number']} · Another for {provider}",
            f"- Changed, Stream #{n} feature: Feature #{moved['number']} · Moves in {provider} · in_progress",
            f"- Closed: Flag #{gone['number']} · Closes in {provider}"]), lines
        assert quiet("And now") == ""
        assert sql(f"SELECT count(DISTINCT session_id)||' '||min(session_id::text) FROM runs WHERE conversation_id='{chat}'") == "1 " + session
        # No longer in force is a difference too, and a teammate's is none.
        api(f"entries/{new['id']}/retire", {"revision": api(f"entries/{new['id']}")["entry"]["revision"]})
        decide(f"A teammate again for {provider}", memory, remote=h.USER)
        assert quiet("Once more") == f"{NOTE}\n- No longer in force: Decision #{new['number']} · Told once for {provider}"
    print("✓ A decision, a feature and a flag that change come as one note of three lines at the end of the chat's "
          "next message, in the same session, and not again", flush=True)

    # With a card in the stream the session's start has its decisions: the
    # packet carries the rest, and one note still tells everything once.
    row, ((ok, text),) = asked(None, None, role="DEV", feature_id=first["id"])
    assert ok and f"\n\nThis session has this stream's decisions from its start.\n\nFeatures (4 open, 1 shipped):" in text, text
    assert "Decision #" not in text and "Teammates" not in text, text
    held = decide("Held by the card", memory)
    move(idea, "near_term")
    sent("codex")
    turn("What of my card", chat=row["conversation_id"], role="DEV")
    note = sent("codex")[-1]["prompt"].split("What of my card", 1)[1].strip().splitlines()
    assert note == [NOTE, f"- New stream decision: Decision #{held['number']} · Held by the card",
                    f"- Changed, Stream #{n} feature: Feature #{idea['number']} · Private habits · near_term"], note
    # A chat without a card names the stream.
    _, ((ok, text),) = asked(None, None, role="DEV")
    assert not ok and "This chat has no card in a stream." in text, text
    print("✓ The card's stream needs no number, its decisions are not sent twice and its changes are told once", flush=True)

    # 5. Another model, and a session that was compacted: the host gives the
    # packet as it is now, and the agent still cannot fetch.
    chat = chats["codex"]
    sent("claude")
    row, got = asked(chat, n, selection=CLAUDE, role="PLN")
    launch = next(r for r in sent("claude") if "Current operator request:\nMACHINES" in r["prompt"])
    assert got == [[True, had]] and not launch["resumed"], got
    start = launch["prompt"].split(START, 1)[1]
    assert start.startswith(f"{HEAD}Stream #{n} · Memory: What a project remembers.\n{read}\n") and launch["prompt"].count(START) == 1, start
    assert all(f"- Decision #{d['number']} · {d['body']}\n" in start for d in extra), start
    assert start.index("Open flags (1):") < start.index("Current operator request:")
    turn("Nothing since", CLAUDE, chat, role="PLN")
    assert sent("claude")[-1]["prompt"].split("Nothing since", 1)[1].strip() == ""
    sql(f"""UPDATE runs SET native_compacted=true WHERE id=(SELECT id FROM runs WHERE conversation_id='{chat}'
            ORDER BY created_at DESC LIMIT 1)""")
    turn("After compaction", CLAUDE, chat, role="PLN")
    after = sent("claude")[-1]
    assert after["resumed"] and after["prompt"].split("After compaction", 1)[1].count(START) == 1, after
    turn("Still nothing", CLAUDE, chat, role="PLN")
    assert sent("claude")[-1]["prompt"].split("Still nothing", 1)[1].strip() == ""
    print("✓ A chat that moves to another model or was compacted has the packet again from the host, as it is now, "
          "and a call still gets the one sentence", flush=True)

    # 8. A Build and the steps of reviewed work have it too. DEV builds in the
    # chat's session, so the chat has what it read. REV reads for itself.
    row, got = asked(None, other["number"], kind="build", role="DEV", feature_id=slips["id"])
    assert got[0][0] and "from its start" in got[0][1], got
    homes = [log.parent for log in logs.values()]
    for home in homes:
        (home / "step-context").write_text(str(n))
    row = turn("Fix arithmetic REV_REPAIR " + look(n, n), kind="build", status="verified", role="DEV", reviewer=CLAUDE, repairs=1)
    for home in homes:
        (home / "step-context").unlink()
    got = answers(row)
    assert got[0][1].startswith(f"{HEAD}Stream #{n}") and got[1] == [True, had], got
    repair, = [json.loads(line) for line in (homes[0] / "step-context.jsonl").read_text().splitlines()]
    assert repair == {"step": "repair", "resumed": True, "answers": [[True, had]] * 2}, repair
    reviews = [json.loads(line) for line in (homes[1] / "step-context.jsonl").read_text().splitlines()]
    assert len(reviews) == 2, reviews
    for review in reviews:
        (_, text), again = review["answers"]
        assert not review["resumed"] and "Stream decisions (yours, " in text and again == [True, had], review
    read_by = sql(f"""SELECT string_agg(s.step||' '||(c.thread=c.conversation_id),',' ORDER BY c.read_at) FROM stream_contexts c
                      JOIN runs s ON s.id=c.run_id WHERE c.conversation_id='{row['conversation_id']}'""")
    assert read_by == "develop true,review false,review false", read_by
    # The chat goes on in DEV's session and has what DEV read.
    _, got = asked(row["conversation_id"], n, role="DEV")
    assert got == [[True, had]], got
    print("✓ A Build and the steps of reviewed work read it: DEV for the chat it goes on in, its repair not again, "
          "and REV for itself in each round", flush=True)

    def told(message, chat, role="PLN"):
        """What the chat is told at the end of this message, in its session."""
        sent("codex")
        turn(message, chat=chat, role=role)
        launch, = [r for r in sent("codex") if "Current operator request:\n" + message in r["prompt"]]
        assert launch["resumed"], launch
        return launch["prompt"].split(message, 1)[1].strip()

    def files(chat, body, role="PLN", action="record_decision"):
        """The chat's agent records what the person settled, with its own command."""
        call = {"tool": "update_project_record", "args": {"action": action, "body": body}}
        (ok, text), = answers(turn("MACHINES " + json.dumps({"steps": [call]}) + " END", chat=chat, role=role,
                                   request_id=str(uuid.uuid4())))
        assert ok, text
        return sql(f"SELECT id||' '||coalesce((SELECT number FROM decision_numbers WHERE decision_id=id),0) FROM entries WHERE body='{body}'").split()

    def retire(entry):
        api(f"entries/{entry}/retire", {"revision": api(f"entries/{entry}")["entry"]["revision"]})

    # What the chat files itself it knows, and a stream it was not filed in
    # never had it. Taken back later, it is a difference like any other.
    row, got = asked(None, n, other["number"], role="PLN")
    chat = row["conversation_id"]
    assert all(ok and "Stream decisions (yours, " in text for ok, text in got), got
    whole, number = files(chat, "Receipts are kept for ten years")
    assert sql(f"SELECT stream_id IS NULL FROM decisions WHERE id='{whole}'") == "t"
    files(chat, "Numbers before words", action="record_preference")
    assert told("After filing", chat) == ""
    retire(whole)
    assert told("After taking it back", chat) == f"{NOTE}\n- No longer in force: Decision #{number} · Receipts are kept for ten years"
    early, number = files(chat, "Receipts go out by post")
    retire(early)
    assert told("Taken back at once", chat) == f"{NOTE}\n- No longer in force: Decision #{number} · Receipts go out by post"
    # Filed for its card's stream, which is not the other one it has read.
    row, got = asked(None, other["number"], role="DEV", feature_id=first["id"])
    chat = row["conversation_id"]
    mine, number = files(chat, "Packets stay short", role="DEV")
    assert sql(f"SELECT stream_id FROM decisions WHERE id='{mine}'") == memory["id"]
    assert told("After filing here", chat, "DEV") == ""
    # Placed in the stream it has read, and later taken back.
    api(f"entries/{mine}", {"revision": api(f"entries/{mine}")["entry"]["revision"], "place": "stream", "stream": other["id"]})
    line = told("After a move", chat, "DEV")
    assert line.startswith(NOTE) and line.count("\n") == 1 and f"Decision #{number} · Packets stay short" in line, line
    retire(mine)
    assert told("And back", chat, "DEV") == f"{NOTE}\n- No longer in force: Decision #{number} · Packets stay short"
    print("✓ What the chat's own agent files is no difference for a stream it was not filed in; taken back, it is told once", flush=True)

    # A compacted chat whose next turn is reviewed work: DEV goes on in the
    # session and has the lists and the packet again, once.
    row, got = asked(None, n, role="DEV")
    chat = row["conversation_id"]
    assert got[0][0] and "Stream decisions (yours, " in got[0][1], got
    sql(f"UPDATE runs SET native_compacted=true WHERE id='{row['id']}'")
    sent("codex")
    done = turn("Fix arithmetic after compaction " + look(n), chat=chat, kind="build", status="verified", role="DEV", reviewer=CLAUDE)
    launch, = [r for r in sent("codex") if "Fix arithmetic after compaction" in r["prompt"]]
    assert launch["resumed"] and launch["prompt"].count(START) == 1, launch
    assert launch["prompt"].count("Whole-project decisions:\n") == 1 and "Everything ships on Fridays" in launch["prompt"], launch
    assert answers(done) == [[True, had]], done["answer"]
    # An Ask after a Build says what the turn is. Nothing of the records.
    after = told("After the build", chat, "DEV")
    assert after.startswith("Task type ask.") and not any(text in after for text in (NOTE, START, "decisions:", "Decision #")), after
    assert told("And then", chat, "DEV") == ""
    print("✓ Reviewed work in a compacted chat has the decision lists and the packet again, once", flush=True)

    # A clean-up of a list: a running chat that has the list is told once, in
    # its session, and one that does not hears nothing. Work goes on.
    def entry(made):
        return dict(zip(("number", "revision"), map(int, sql(
            f"SELECT n.number||' '||d.revision FROM decisions d JOIN decision_numbers n ON n.decision_id=d.id WHERE d.id='{made['id']}'").split())))

    def clean(changes, **which):
        call = {"tool": "update_project_record", "args": {"action": "clean_up_decisions", "changes": changes, **which}}
        row = turn("MACHINES " + json.dumps({"steps": [call]}) + " END", role="PLN", request_id=str(uuid.uuid4()))
        (ok, text), = answers(row)
        assert ok, text

    lines = [decide(f"Packets rule {i}", memory) for i in range(3)]
    fridays = sql("SELECT id FROM decisions WHERE body='Everything ships on Fridays'")
    has, has_not = (asked(None, which, role="DEV")[0]["conversation_id"] for which in (n, other["number"]))
    for chat in (has, has_not):
        assert told("Nothing yet", chat, "DEV") == ""
    session = lambda chat: sql(f"SELECT string_agg(DISTINCT session_id::text,',') FROM runs WHERE conversation_id='{chat}'")
    before = session(has)
    work = api(url + "/runs", {"kind": "build", "prompt": "Correct addition", "role": "DEV", "selection": CODEX, "feature_id": first["id"]})
    clean([{"change": "combine", "entries": [entry(lines[0]), entry(lines[1])], "body": "Packets rule as one"},
           {"change": "retire", "entries": [entry(lines[2])]}], stream=n)
    note = told("After the clean-up", has, "DEV").splitlines()
    assert note[0] == NOTE and sum("Packets rule as one" in line for line in note) == 1, note
    a, b, c = (made["number"] for made in lines)
    assert note[1] == f"- No longer in force: Decision #{c} · Packets rule 2", note
    assert len(note) == 3 and note[2].startswith(f"- In place of Decision #{a} and Decision #{b}, Stream #{n} decision: "), note
    assert told("And no more", has, "DEV") == "" and session(has) == before
    assert told("Elsewhere", has_not, "DEV") == ""
    clean([{"change": "reword", "entries": [entry({"id": fridays})], "body": "Everything ships on Mondays"}], project=True)
    for chat in (has, has_not):
        note = told("After the whole project", chat, "DEV").splitlines()
        assert note[0] == NOTE and sum("Everything ships on Mondays" in line for line in note) == 1, note
        assert told("Not again", chat, "DEV") == ""
    assert h.wait_for(work, "verified")
    print("✓ After a clean-up each running chat that has the list gets one note in its session, the others none, and a build goes on", flush=True)
