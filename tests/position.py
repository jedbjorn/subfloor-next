"""A new chat starts where the last one stopped, against integration.py's
disposable server and the three stand-ins (tests/fixture_position.py).

Only run via `python3 -B tests/integration.py --position` (or --position-ui).
The cache clock is driven through chat_context.model_activity_at.
"""
import json
from pathlib import Path
import time

HARNESSES = {
    "claude": {"provider": "claude", "workload": "question", "model": "sonnet"},
    "codex": {"provider": "codex", "workload": "question", "model": "first"},
    "opencode": {"provider": "opencode", "workload": "question", "model": "demo/office-8107"},
}
CLAUDE = HARNESSES["claude"]
OPEN = "Before you answer, open what the message needs with project_records"
STOPPED = "Your last chat with this person stopped here ("
LATER = "Your last chat here is still writing down where it stopped."
NOW = "Now written down: where your last chat with this person stopped ("


def noted(note, **more):
    return "NOTE " + json.dumps({"note": note, **more}) + " END"


class Suite:
    def __init__(self, h, project):
        self.h, self.api, self.sql = h, h.request, h.sql
        self.url = f"projects/{project['id']}"

    def ask(self, prompt, selection=CLAUDE, cid=None, role="PLN", kind="ask", status="complete", wait=True, **extra):
        body = {"kind": kind, "prompt": prompt, "selection": selection, "role": role, **extra}
        if cid:
            body["conversation_id"] = cid
        started = self.api(self.url + "/runs", body)
        return self.h.wait_for(started, status, timeout=60) if wait else started

    def press(self, role="PLN", lane=None, **options):
        before = time.monotonic()
        answer = self.api(self.url + "/new-chat", {"role": role, "lane": lane}, **options)
        assert time.monotonic() - before < 1.5, "New chat waited"
        return answer

    def closings(self, cid):
        return json.loads(self.sql(
            f"""SELECT coalesce(json_agg(k ORDER BY k.created_at),'[]') FROM (SELECT cause,status,detail,created_at,
                    extract(epoch FROM started_at-created_at)::float AS waited,
                    cached_input_tokens AS cached FROM chat_closings WHERE conversation_id='{cid}') k"""))

    def closed(self, cid, status="done", count=1, timeout=40):
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            rows = self.closings(cid)
            if len(rows) >= count and rows[-1]["status"] == status:
                assert len(rows) == count, rows
                return rows
            time.sleep(.1)
        raise AssertionError(f"closing turns of {cid}: {self.closings(cid)}")

    def shown(self, cid):
        """What a person sees of the chat."""
        state = self.api("state?conversation=" + cid)
        row = next(c for c in state["conversations"] if c["id"] == cid)
        return ([(r["id"], r["status"], r["answer"]) for r in state["runs"]], row["title"], row["updated_at"])

    def idle(self, cid, minutes):
        self.sql(f"UPDATE chat_context SET model_activity_at=now()-interval '{minutes} minutes' WHERE conversation_id='{cid}'")


def check(h, project, fresh, root):
    s = Suite(h, project)
    api, sql, url, pid = s.api, s.sql, s.url, project["id"]
    # Two planners at once: a new chat can start beside a busy one.
    api(url, {**project, "mode": "large"})
    feature = api(url + "/features", {"title": "Round totals", "status": "next",
                                      "summary": "ROUND_SUMMARY per line", "criteria": "Cents add up"})
    doc = api(url + "/docs", {"title": "Rounding rules", "body": "SPEC_BODY half up", "kind": "spec",
                              "feature_id": feature["id"]})
    flag = api(url + "/flags", {"feature_id": feature["id"], "title": "Negative cents"})
    sql(f"UPDATE flags SET priority='high' WHERE id='{flag['id']}'")
    f, d, g = feature["number"], doc["number"], flag["number"]
    note = f"In hand: Feature #{f}, Spec #{d}.\nWas settling how a line rounds. Next: Flag #{g}."

    # 1. The same on every harness: the chat closes out in its own session,
    #    nothing of that shows, and "continue" opens the records in hand.
    for name, selection in HARNESSES.items():
        sql(f"UPDATE features SET title='Round totals',status='next' WHERE id='{feature['id']}'")
        old = s.ask("Settle the rounding. " + noted(note), selection)
        cid = old["conversation_id"]
        before, runs = s.shown(cid), sql("SELECT count(*) FROM runs")
        assert s.press() == {"ok": True}
        row, = s.closed(cid)
        assert (row["cause"], row["cached"]) == ("new", 9000) and row["waited"] < 1.5, row
        assert s.shown(cid) == before and sql("SELECT count(*) FROM runs") == runs, "the closing turn shows"
        # Its title and state are read when the new chat starts.
        sql(f"UPDATE features SET title='Round every total',status='in_progress' WHERE id='{feature['id']}'")
        new = s.ask("continue", selection)
        assert new["context_stats"]["position"] == "note" and not new["context_stats"]["resumed"], new["context_stats"]
        assert new["answer"].startswith("Opened "), new["answer"]
        for text in ("Round every total", "ROUND_SUMMARY", "SPEC_BODY half up", "Negative cents"):
            assert text in new["answer"], (name, text, new["answer"])
        # The chat itself goes on in its own native session.
        kept = s.ask("require resume. repeat context", selection, cid)
        assert kept["context_stats"]["resumed"] and "Where you are (" not in kept["answer"], kept["answer"]
        # Rewritten, never appended to; asked for by the first message alone.
        s.ask("require resume. " + noted(f"In hand: Spec #{d}. Next: the rounding table."), selection, cid)
        text = s.ask("repeat context", selection)["answer"]
        assert STOPPED in text and "Next: the rounding table." in text and "Was settling" not in text, text
        assert f"Spec #{d} · Rounding rules" in text and OPEN in text, text
        assert text.index(STOPPED) < text.index("What those records are now:") < text.index(OPEN) \
            < text.index("Current operator request:"), text
        assert sql(f"SELECT count(*) FROM current_states WHERE conversation_id='{cid}'") == "1"
        s.closed(cid, count=2)
        print(f"✓ {name}: hidden closing turn, and \"continue\" in a new chat opens the right records", flush=True)

    # 2. A chat that could edit closes out read-only, with every tool refused
    #    (the stand-ins check both).
    for name, selection in HARNESSES.items():
        built = s.ask("Fix the sum. " + noted("In hand: Quick fix #1."), selection, role="DEV", kind="build",
                      status="verified")
        s.press("DEV")
        s.closed(built["conversation_id"])
    print("✓ A chat with edit tools closes out on a read-only host on all three harnesses", flush=True)

    # 3. The live facts, each with its kind and number.
    asked = s.ask("CHECK_IN_QUESTION Which currency comes first?", role="ADM")
    held = s.ask("Long running", role="DEV", kind="build", wait=False)
    h.await_input(held, lambda r: r["status"] == "running")
    text = s.ask("repeat context")["answer"]
    start = text.split("Where you are (", 1)[1].split("Current operator request:", 1)[0]
    for line in ("Work under way:\n- Quick fix #", "Last finished:\n- Quick fix #", "Other roles and stopped work wait for the person:\n- Q1 from ADM in chat",
                 "Which currency comes first?", f"Flags that wait for the person or are high priority:\n- Flag #{g} · Negative cents",
                 f"Features in progress:\n- Feature #{f} · Round every total"):
        assert line in start, (line, start)
    assert start.count("\n") < 40 and len(start) < 6000, len(start)
    api(f"runs/{held['id']}/cancel", {})
    h.wait_for(held, "cancelled")
    # The role that asked has its own questions with every message, and once.
    text = s.ask("repeat context", role="ADM")["answer"]
    assert text.count("- Q1") == 1 and "Still open with the person" in text, text
    print("✓ Live facts: work under way and finished, open questions, urgent flags and features", flush=True)

    # 4. PLN 2 never closes out PLN 1. A selected busy agent queues
    #    the new message and delivers its own late note exactly once.
    second = s.ask("Other planner. " + noted("Spec #99. Other seat only."), lane=2)
    s.press(lane=2)
    s.closed(second["conversation_id"])
    older = s.ask("repeat context", lane=1)
    assert "Other seat only." not in older["answer"]
    for name, selection in HARNESSES.items():
        busy = s.ask(("hold for steering " if name != "opencode" else "PERM_SH sleep 5 PERM_SH_END ")
                     + noted(note, wait=11), selection, wait=False, lane=1)
        h.await_input(busy, lambda r: r["status"] == "running")
        s.press(lane=1)
        began = time.monotonic()
        first = s.ask("LATE_TOOL", selection, wait=False, lane=1)
        h.await_input(first, lambda r: r["status"] == "queued" and r["progress"] == "Waiting for PLN 1")
        done = h.wait_for(first, "complete", timeout=60)
        assert done["context_stats"]["position"] == "waiting", done["context_stats"]
        assert "Late note by tool." in done["answer"], done["answer"]
        h.wait_for(busy, "complete")
        s.closed(busy["conversation_id"])
        after = s.ask("require resume. repeat context", selection, first["conversation_id"])
        assert NOW not in after["answer"], "told twice"
        assert time.monotonic() - began < 60
    busy = s.ask("hold for steering " + noted(note, wait=11), lane=1, wait=False)
    h.await_input(busy, lambda r: r["status"] == "running")
    s.press()
    began = time.monotonic()
    first = s.ask("repeat context", lane=1)
    assert time.monotonic() - began < 30 and LATER in first["answer"] and STOPPED not in first["answer"], first["answer"]
    h.wait_for(busy, "complete")
    s.closed(busy["conversation_id"])
    second = s.ask("require resume. repeat context", cid=first["conversation_id"])
    assert NOW in second["answer"] and f"Feature #{f} · Round every total" in second["answer"], second["answer"]
    third = s.ask("require resume. repeat context", cid=first["conversation_id"])
    assert NOW not in third["answer"]
    print("✓ A busy chat closes out when it is done; the note arrives late, once, by tool answer or message", flush=True)

    # 5. A slow note never holds the first message for long.
    slow = s.ask(noted(note, wait=14))
    began = time.monotonic()
    first = s.ask("repeat context")
    assert 7 < time.monotonic() - began < 13 and LATER in first["answer"], time.monotonic() - began
    s.closed(slow["conversation_id"])
    assert NOW in s.ask("require resume. repeat context", cid=first["conversation_id"])["answer"]
    print("✓ The first message waits for a slow note 8 seconds at most", flush=True)

    # 6. The provider's limit: live facts only, nothing shows, nothing is
    #    tried again for the same turn.
    for name, selection in HARNESSES.items():
        spent = s.ask(noted(note, fail=True), selection)
        cid = spent["conversation_id"]
        before = s.shown(cid)
        s.press()
        s.closed(cid, "failed")
        began = time.monotonic()
        first = s.ask("repeat context", selection)
        assert first["context_stats"]["position"] == "facts" and time.monotonic() - began < 6, first["context_stats"]
        assert STOPPED not in first["answer"] and LATER not in first["answer"] and "Features in progress:" in first["answer"]
        assert s.shown(cid) == before and len(s.closings(cid)) == 1
        s.ask("require resume. Go on", selection, cid)
    print("✓ At the provider's limit a new chat starts with the live facts alone", flush=True)

    # 7. A quiet chat writes its note just before its cache expires; New chat
    #    finds it there. An expired chat is left alone.
    for name, warm in (("claude", 48), ("codex", 23)):
        selection = HARNESSES[name]
        # Only the last chat of each role is scanned. Set up both negative
        # cases before making the third eligible in that same scan.
        early = s.ask("CONTEXT=30000 " + noted(note), selection, role="ADM")
        cold = s.ask("CONTEXT=30000 " + noted(note), selection, role="REV")
        quiet = s.ask("CONTEXT=30000 " + noted(note), selection)
        cid = quiet["conversation_id"]
        s.idle(early["conversation_id"], warm - 3)
        s.idle(cold["conversation_id"], 61)
        s.idle(cid, warm)
        row, = s.closed(cid)
        assert row["cause"] == "idle", row
        assert s.closings(early["conversation_id"]) == []
        assert s.closings(cold["conversation_id"]) == []
        s.press()
        first = s.ask("repeat context", selection)
        assert STOPPED in first["answer"] and len(s.closings(cid)) == 1, s.closings(cid)
    print("✓ A quiet chat writes its note 3 minutes before its idle compaction would run, never after expiry", flush=True)

    # 8. A restart in the middle runs it again.
    cut = s.ask(noted(note, wait=4))
    s.press()
    until = time.monotonic() + 20
    while s.closings(cut["conversation_id"])[-1]["status"] != "running":
        assert time.monotonic() < until
        time.sleep(.1)
    h.stop()
    h.launch()
    s.closed(cut["conversation_id"])
    print("✓ A restart during the closing turn runs it again", flush=True)

    # 9. The note is one person's, for one role.
    assert "Was settling" not in s.ask("repeat context", role="DEV")["answer"]
    assert api(url + "/new-chat", {"role": "PLN"}, remote=h.USER) == {"ok": True}
    assert api(url + "/new-chat", {"role": "OPS"}, status=400)["error"] == "Unknown role."
    api(f"projects/{fresh['id']}/new-chat", {"role": "PLN"}, remote=h.USER, status=404)
    assert sql(f"SELECT count(*) FROM chat_closings k JOIN conversations c ON c.id=k.conversation_id "
               f"WHERE c.owner_login='{h.USER}'") == "0"
    profile = Path(api("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()
    started = api(url + "/runs", {"kind": "ask", "prompt": "repeat context", "role": "PLN"}, remote=h.USER)
    until = time.monotonic() + 40
    while True:
        row, = api("state?conversation=" + started["conversation_id"], remote=h.USER)["runs"]
        if row["status"] not in ("queued", "running"):
            break
        assert time.monotonic() < until
        time.sleep(.2)
    assert row["status"] == "complete" and STOPPED not in row["answer"], row
    assert "Quick fix #" not in row["answer"].split("Current operator request:")[0], row["answer"]
    print("✓ Another role, and another person, never see the note", flush=True)
