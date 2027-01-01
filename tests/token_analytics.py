"""Global settings → Token analytics on a disposable server:
integration.py --token-analytics. SF_SCREENSHOTS keeps its pictures.

Two projects and a DevOps chat, three harnesses, turns, a sprint's steps, a
compaction, a closing note, a helper and research over 100 days. Every total
below is counted by hand from the rows seeded here."""
from datetime import datetime, timedelta
from zoneinfo import ZoneInfo
import json
import os
import subprocess
import uuid

# Days start in the reader's time zone. Half an hour off UTC shows a slip.
ZONE = "Asia/Kolkata"


def at(days, hour, minute=0):
    day = datetime.now(ZoneInfo(ZONE)).replace(hour=hour, minute=minute, second=0, microsecond=0)
    return (day - timedelta(days=days)).isoformat()


def quote(value):
    if value is None:
        return "NULL"
    return "'" + str(value).replace("'", "''") + "'"


def insert(h, table, triggers=True, **row):
    stmt = f"INSERT INTO {table}({','.join(row)}) VALUES({','.join(map(quote, row.values()))})"
    h.sql(stmt if triggers else "SET session_replication_role=replica; " + stmt)


def chat(h, project, role, title, lane=1, owner="local"):
    cid = str(uuid.uuid4())
    insert(h, "conversations", id=cid, project_id=project, owner_login=owner, role=role, title=title, lane=lane)
    return cid


def run(h, conversation, provider, model, start, end, **more):
    rid = str(uuid.uuid4())
    row = dict(id=rid, conversation_id=conversation, kind="ask", prompt="PRIVATE PROMPT", status="complete",
               created_at=start, started_at=start, finished_at=end, dev="", verify="", provider=provider,
               model=model, lane=1)
    row.update(more)
    insert(h, "runs", triggers=False, **row)
    return rid


def usage(h, rid, model, recorded, input, cached, written, output, reasoning=None, step="lead", route=None):
    insert(h, "model_usage", run_id=rid, step=step, model=model, recorded_at=recorded, input_tokens=input,
           cached_input_tokens=cached, cache_write_input_tokens=written, output_tokens=output,
           reasoning_output_tokens=reasoning, route=route and json.dumps(route))


def seed(h, project, fresh):
    a, b = project["id"], fresh["id"]
    A = "projects/" + a
    h.request(A, {**h.request("state?project=" + a)["projects"][0], "mode": "small"})

    # Today: two DEV seats of Calculator, one chat another member's.
    fix = chat(h, a, "DEV", "Fix addition")
    fixed = run(h, fix, "codex", "gpt-5.2", at(0, 10), at(0, 11), session_id=str(uuid.uuid4()))
    # Codex counts its cache reads inside the input: 2,000 fresh, 3,000 read.
    usage(h, fixed, "gpt-5.2", at(0, 11), 5000, 3000, 0, 1000, 400)
    docs = chat(h, a, "DEV", "A MEMBER'S PRIVATE TITLE", lane=2, owner=h.USER)
    wrote = run(h, docs, "claude", "claude-opus-5", at(0, 10), at(0, 12), lane=2, session_id=str(uuid.uuid4()))
    usage(h, wrote, "claude-opus-5", at(0, 12), 1000, 7000, 500, 1500)
    insert(h, "chat_compactions", conversation_id=fix, cause="manual", status="done", provider="codex",
           model="codex-latest", run_id=fixed, input_tokens=1000, cached_input_tokens=800, output_tokens=200,
           started_at=at(0, 11), finished_at=at(0, 11, 30))
    h.sql("UPDATE runs SET mixed_helpers=" + quote(json.dumps({"choices": [{"workload": "quick"}], "calls": [
        {"workload": "quick", "status": "complete", "provider": "codex", "model": "gpt-5.2-mini",
         "input_tokens": 50, "output_tokens": 50}]})) + f" WHERE id='{fixed}'")

    # Yesterday: the other project's plan and its closing note, and research
    # asked outside any chat.
    plan = chat(h, b, "PLN", "Plan the release")
    planned = run(h, plan, "claude", "claude-opus-5", at(1, 9), at(1, 9, 30))
    usage(h, planned, "claude-opus-5", at(1, 9, 30), 100, 200, 300, 400)
    insert(h, "chat_closings", conversation_id=plan, cause="new", status="done", run_id=planned,
           input_tokens=10, output_tokens=10, started_at=at(1, 9, 30), finished_at=at(1, 10))
    insert(h, "research_runs", login="local", seq=1, project_id=a, request_key="analytics-1",
           question="PRIVATE QUESTION", mode="native", backend="native", status="complete",
           lead=json.dumps({"provider": "claude", "model": "opus", "resolved": "claude-opus-5"}), input_tokens=700,
           output_tokens=300, started_at=at(1, 13), finished_at=at(1, 14))

    # Two days ago, just after midnight: still the day before in UTC.
    ship = chat(h, b, "DEV", "Ship it")
    shipped = run(h, ship, "opencode", "zai/glm-6", at(2, 0, 30), at(2, 1, 30))
    usage(h, shipped, "zai/glm-6", at(2, 1, 30), 2000, 1000, None, 1000)

    # Three days ago: a sprint, whose steps hold the time and whose launch run
    # holds the counts.
    sprint = chat(h, a, "DEV", "Sprint work")
    envelope = run(h, sprint, "codex", "gpt-5.2", at(3, 9), at(3, 18), kind="sprint", status="verified",
                   verify="true", delivery="{}", lane=None)
    for step, seat, lane, start, end in (("develop", "DEV", 2, at(3, 14), at(3, 15)),
                                         ("review", "REV", 1, at(3, 15), at(3, 15, 30))):
        run(h, None, "codex", "gpt-5.2", start, end, kind="step", parent_run=envelope, step=step,
            seat=seat, lane=lane, verify="true")
    usage(h, envelope, "gpt-5.2", at(3, 15), 3000, 2000, 0, 500)
    usage(h, envelope, "claude-opus-5", at(3, 15, 30), 100, 100, 100, 200, step="review",
          route={"provider": "claude", "model": "claude-opus-5"})

    # Older: inside a month, three months and six.
    ops = chat(h, None, "OPS", "Server check", lane=None)
    for conversation, days, input, output in ((ops, 10, 4000, 4000),
                                              (chat(h, a, "REV", "Old review"), 45, 1000, 1000),
                                              (chat(h, a, "DEV", "Older work"), 100, 300, 200)):
        rid = run(h, conversation, "codex", "gpt-5.2", at(days, 10), at(days, 11))
        usage(h, rid, "gpt-5.2", at(days, 11), input, 0, 0, output)

    # Delivery: one shipped feature here today with its doc and a frozen spec,
    # one there ten days ago without a doc.
    for pid, title, days in ((a, "Addition works", 0), (b, "First release", 10)):
        insert(h, "features", project_id=pid, title=title, status="shipped", updated_at=at(days, 0, 1))
    feature = h.sql(f"SELECT id FROM features WHERE project_id='{a}'")
    for title, kind, frozen in (("Addition spec", "spec", True), ("Addition guide", "doc", False)):
        insert(h, "documents", project_id=a, feature_id=feature, title=title, body="Body", kind=kind,
               frozen=frozen, updated_at=at(0, 0, 1))


def figures(data):
    """The API's totals, summed as the page sums them."""
    keys = ("input", "output", "cache_read", "cache_write", "reasoning")
    return tuple(sum(s[k] or 0 for s in data["sessions"]) for k in keys)


def moved_seats(h, project, api):
    """A chat on DEV 2 yesterday and DEV 1 today: what followed yesterday's
    turn stays on DEV 2."""
    moved = chat(h, project, "DEV", "Moved seats")
    before = run(h, moved, "claude", "claude-opus-5", at(1, 15), at(1, 16), lane=2)
    usage(h, before, "claude-opus-5", at(1, 16), 1, 0, 0, 1)
    after = run(h, moved, "claude", "claude-opus-5", at(0, 8), at(0, 9))
    usage(h, after, "claude-opus-5", at(0, 9), 1, 0, 0, 1)
    for table, cause in (("chat_compactions", dict(cause="manual", provider="claude")),
                         ("chat_closings", dict(cause="new"))):
        insert(h, table, conversation_id=moved, status="done", run_id=before, input_tokens=10, output_tokens=10,
               started_at=at(1, 16), finished_at=at(1, 17), **cause)
    insert(h, "research_runs", login="local", seq=2, project_id=project, conversation_id=moved,
           parent_run_id=before, request_key="analytics-2", question="PRIVATE QUESTION", mode="native",
           backend="native", status="complete", lead=json.dumps({"provider": "claude", "model": "claude-opus-5"}),
           input_tokens=100, output_tokens=100, started_at=at(1, 16), finished_at=at(1, 17))
    found = [(s["shell"], s["input"], s["output"]) for s in api()["sessions"] if s["title"] == "Moved seats"]
    assert found == [("DEV 1", 1, 1), ("DEV 2", 121, 121)], found


def continuity(h, project, api):
    cid = chat(h, project, "DEV", "Follow-ups")
    for cause in ("idle", "automatic"):
        compact = str(uuid.uuid4())
        insert(h, "chat_compactions", id=compact, conversation_id=cid, cause=cause, status="done",
               provider="codex", started_at=at(0, 7), finished_at=at(0, 7, 1))
        run(h, cid, "codex", "gpt-5.2", at(0, 8), at(0, 9), session_reason="compaction",
            session_parts="{}", session_compaction=compact)
    causes = {"compaction_idle": 1, "compaction_automatic": 1}
    assert api()["continuity"] == [
        dict(day=at(0, 0)[:10], harness="codex", follow_ups=0, continued=0, share=None, reasons=causes)]
    for reason in ("continued", "session_gone", "new", "model_switch",
                   "limit_continue", "limit_fallback", "unavailable"):
        run(h, cid, "codex", "gpt-5.2", at(0, 8), at(0, 9), session_reason=reason, session_parts="{}")
    run(h, cid, "claude", "sonnet", at(1, 23), at(1, 23, 1), session_reason="membership", session_parts="{}")
    rows = api()["continuity"]
    assert rows == [
        dict(day=at(0, 0)[:10], harness="codex", follow_ups=2, continued=1, share=.5,
             reasons={**causes, "session_gone": 1}),
        dict(day=at(1, 0)[:10], harness="claude", follow_ups=1, continued=0, share=0,
             reasons={"membership": 1})], rows
    assert api("&harness=codex&project=" + project)["continuity"] == rows[:1]
    assert api("&days=1&model=sonnet")["continuity"] == []
    h.sql(f"""DO $$ BEGIN
        UPDATE runs SET session_reason='other' WHERE conversation_id='{cid}';
        RAISE EXCEPTION 'unlisted reason allowed';
        EXCEPTION WHEN check_violation THEN NULL; END $$""")
    print("✓ Continuity by local day and harness excludes switches and counts compactions by cause", flush=True)


def exercise(h, project, fresh):
    api = lambda query="", **kw: h.request("server/analytics?tz=" + ZONE + query, **kw)
    fixture = dict(project=project["id"], other=fresh["id"], user=h.USER, host=h.HOST,
                   portFile=str(h.state / "proxy-port"))

    def browse(phase):
        subprocess.run(["node", "tests/browser.mjs", str(h.port), "--token-analytics",
                        json.dumps({**fixture, "phase": phase})], check=True,
                       env={**os.environ, "TZ": ZONE})

    # ---- Nothing recorded yet.
    empty = api()
    assert empty["sessions"] == [] and empty["favorites"] == [] and empty["panels"] == {}, empty
    assert empty["project_count"] == 2 and not empty["older"] and empty["models"] == []
    browse("empty")

    seed(h, project, fresh)
    a, b = project["id"], fresh["id"]

    # ---- The owner's alone.
    h.request("server/analytics", remote=h.USER, status=403)
    h.request("server/analytics?tz=Nowhere/Nothing", status=400)

    # Chromium can report the legacy name; it must keep the same midnight boundary.
    recent = api("&days=3")
    assert any(s["title"] == "Ship it" for s in recent["sessions"])
    assert h.request("server/analytics?tz=Asia/Calcutta&days=3") == recent

    # ---- A week, counted by hand: input, output, cache read, cache write, reasoning.
    week = api()
    assert figures(week) == (7160, 5160, 14100, 900, 400), figures(week)
    assert week["older"] and week["project_count"] == 2
    assert week["harnesses"] == ["claude", "codex", "opencode"], week["harnesses"]
    assert week["models"] == ["claude-opus-5", "gpt-5.2", "gpt-5.2-mini", "zai/glm-6"], week["models"]
    assert [p["name"] for p in week["projects"]] == ["Calculator", "DevOps", "fresh"], week["projects"]
    cards = [(s["project_name"], s["shell"], s["harness"], s["title"], sum(
        s[k] or 0 for k in ("input", "output", "cache_read", "cache_write"))) for s in week["sessions"]]
    assert sorted(cards, key=str) == sorted([
        # Its turn, the compaction and the helper it asked.
        ("Calculator", "DEV 1", "codex", "Fix addition", 7300),
        # Another person's chat: its counts, not its title.
        ("Calculator", "DEV 2", "claude", None, 10000),
        ("fresh", "PLN", "claude", "Plan the release", 1020),
        ("Calculator", None, "claude", None, 1000),
        ("fresh", "DEV", "opencode", "Ship it", 4000),
        ("Calculator", "DEV 2", "codex", "Sprint work", 3500),
        ("Calculator", "REV", "claude", "Sprint work", 500),
    ], key=str), cards
    assert "PRIVATE" not in json.dumps(week)
    assert next(s for s in week["sessions"] if s["title"] is None and s["shell"] == "DEV 2")["session"] is None
    fix = next(s for s in week["sessions"] if s["title"] == "Fix addition")
    assert fix["models"] == "gpt-5.2, gpt-5.2-mini" and fix["session"] and len(fix["spans"]) == 2, fix
    # A sprint's time is its steps', not the whole day it was open.
    step = next(s for s in week["sessions"] if s["title"] == "Sprint work" and s["shell"] == "DEV 2")
    assert [(end - start) / 3.6e6 for start, end in step["spans"]] == [1.0], step
    assert week["favorites"] == [{"role": "DEV", "model": "gpt-5.2", "sessions": 2},
                                 {"role": "PLN", "model": "claude-opus-5", "sessions": 1},
                                 {"role": "REV", "model": "claude-opus-5", "sessions": 1}], week["favorites"]
    panels = week["panels"]
    # Docs outstanding is what is shipped without a doc, however long ago.
    assert {k: v["total"] for k, v in panels.items()} == {"features": 1, "specs": 1, "docs": 1}, panels
    assert panels["features"]["items"] == [{"number": 1, "project": "Calculator", "title": "Addition works"}]
    assert panels["specs"]["items"][0]["title"] == "Addition spec"

    # ---- Each filter.
    other = api("&project=" + b)
    assert figures(other) == (2110, 1410, 1200, 300, 0), figures(other)
    assert other["harnesses"] == ["claude", "opencode"] and other["models"] == ["claude-opus-5", "zai/glm-6"]
    assert other["panels"]["docs"]["total"] == 1 and "features" not in other["panels"]
    assert figures(api("&harness=claude")) == (1910, 2410, 7300, 900, 0)
    # With the compaction and the research that were asked for by an alias.
    assert figures(api("&model=gpt-5.2")) == (3200, 1700, 5800, 0, 400)
    assert figures(api("&model=claude-opus-5")) == (1910, 2410, 7300, 900, 0)
    assert figures(api("&harness=codex&model=gpt-5.2-mini")) == (50, 50, 0, 0, 0)
    assert figures(api("&project=devops&days=30")) == (4000, 4000, 0, 0, 0)

    # ---- Each period.
    for days, input, output in ((14, 11160, 9160), (30, 11160, 9160), (90, 12160, 10160), (180, 12460, 10360)):
        found = api(f"&days={days}")
        assert figures(found)[:2] == (input, output), (days, figures(found))
        assert found["older"] == (days < 180), days
    month = api("&days=30")["panels"]
    assert month["features"]["total"] == 2 and month["docs"]["total"] == 1, month

    browse("full")
    moved_seats(h, a, api)
    continuity(h, a, api)
    print("✓ Token analytics equals the hand count, for its filters and periods, and only for the owner",
          flush=True)
