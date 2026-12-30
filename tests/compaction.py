"""Chat compaction against integration.py's disposable server and fake harnesses.

Only run via `python3 -B tests/integration.py --compaction` (or --compaction-ui).
The cache clock is driven through chat_context.model_activity_at.
"""
import json
import os
from pathlib import Path
import time

CLAUDE = {"provider": "claude", "workload": "question", "model": "sonnet", "effort": "medium"}
OPUS = {"provider": "claude", "workload": "question", "model": "opus", "effort": "medium"}
CODEX = {"provider": "codex", "workload": "question", "model": "first", "effort": "high"}
REGROUND = "Your context was compacted since your last reply."


class Suite:
    def __init__(self, h, project):
        self.h, self.api, self.sql = h, h.request, h.sql
        self.url = f"projects/{project['id']}"
        self.claude_home = Path(os.environ["CLAUDE_CONFIG_DIR"])
        self.codex_home = Path(h.env["CODEX_HOME"])

    def ask(self, prompt, selection, cid=None, kind="ask", status="complete"):
        body = {"kind": kind, "prompt": prompt, "selection": selection}
        if cid:
            body["conversation_id"] = cid
        return self.h.wait_for(self.api(self.url + "/runs", body), status)

    def context(self, cid):
        return self.api(f"conversations/{cid}/context")

    def compact(self, cid, status=200):
        return self.api(f"conversations/{cid}/compact", {}, status=status)

    def rows(self, cid):
        return [json.loads(r) for r in self.sql(
            f"""SELECT row_to_json(k) FROM (SELECT cause,status,tokens_before,tokens_after,detail,run_id,
                    input_tokens,output_tokens FROM chat_compactions WHERE conversation_id='{cid}'
                    ORDER BY created_at) k""").splitlines() if r]

    def settled(self, cid, count, timeout=30):
        """Wait until the chat has `count` compactions and none pending."""
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            rows = self.rows(cid)
            if len(rows) >= count and not any(r["status"] in ("queued", "running") for r in rows):
                return rows
            time.sleep(.2)
        raise AssertionError(f"compactions of {cid}: {self.rows(cid)}")

    def quiet(self, cid, seconds=7):
        """Two scheduler sweeps pass without a compaction for this chat."""
        time.sleep(seconds)
        assert self.rows(cid) == [], self.rows(cid)

    def idle(self, cid, minutes):
        self.sql(f"UPDATE chat_context SET model_activity_at=now()-interval '{minutes} minutes' WHERE conversation_id='{cid}'")
        self.h.request("status")

    def notes(self, home, name):
        path = home / name
        return path.read_text().splitlines() if path.exists() else []


def check(h, project, fresh, root):
    s = Suite(h, project)

    # 1. The launch carries the limit: Claude's 500k once a 1M window is
    #    known for the model, nothing on a smaller window, Codex 500k always.
    first = s.ask("CONTEXT=60000 WINDOW=1000000", CLAUDE)
    cid = first["conversation_id"]
    assert s.notes(s.claude_home, "fixture-autocompact")[-1] == "none"
    status = s.context(cid)
    assert (status["context_tokens"], status["context_window"], status["limit"]) == (60000, 1000000, 500000), status
    assert status["cached_tokens"] == 54000 and status["cache_write_tokens"] == 3000
    assert first["context_stats"]["context_tokens"] == 60000
    s.ask("require resume. CONTEXT=61000", CLAUDE, cid)
    assert s.notes(s.claude_home, "fixture-autocompact")[-1] == "500000"
    small_window = s.ask("CONTEXT=60000 WINDOW=200000", OPUS)
    s.ask("require resume. CONTEXT=61000", OPUS, small_window["conversation_id"])
    assert s.notes(s.claude_home, "fixture-autocompact")[-1] == "none"
    assert s.context(small_window["conversation_id"])["limit"] == 200000
    codex_first = s.ask("CONTEXT=40000", CODEX)
    assert s.notes(s.codex_home, "fixture-autocompact")[-1] == "500000"
    assert s.context(codex_first["conversation_id"])["limit"] == 272000
    # The window is remembered across a restart.
    h.stop()
    h.launch()
    s.ask("require resume. CONTEXT=62000", CLAUDE, cid)
    assert s.notes(s.claude_home, "fixture-autocompact")[-1] == "500000"
    print("✓ Launch limits: Claude 500k on a 1M window, none on 200k, Codex 500k; windows survive a restart", flush=True)

    # 2. Crossing the limit compacts. A harness compaction inside a turn is
    #    recorded from the turn; a turn that ends over the limit is compacted
    #    between turns, and the next turn re-grounds on the same session.
    harness = s.ask("require resume. CONTEXT=510000 AUTOCOMPACT=40000", CLAUDE, cid)
    rows = s.settled(cid, 1)
    assert [(r["cause"], r["status"], r["tokens_before"], r["tokens_after"], r["run_id"]) for r in rows] == \
        [("automatic", "done", 510000, 40000, harness["id"])], rows
    assert s.context(cid)["context_tokens"] == 40000
    over = s.ask("require resume. CONTEXT=520000", CLAUDE, cid)
    rows = s.settled(cid, 2)
    assert rows[1]["cause"] == "automatic" and rows[1]["status"] == "done", rows
    assert (rows[1]["tokens_before"], rows[1]["tokens_after"], rows[1]["run_id"]) == (520000, 12000, over["id"])
    assert rows[1]["input_tokens"] == 3751 and rows[1]["output_tokens"] == 1743
    args = json.loads(s.notes(s.claude_home, "fixture-compact-args")[-1])["args"]
    assert args[:2] == ["--print", "/compact"] and "--disable-slash-commands" not in args
    for flag in ("--restricted", "--safe-mode", "--strict-mcp-config", "--no-chrome"):
        assert flag in args, args
    assert args[args.index("--tools") + 1] == "" and args[args.index("--max-turns") + 1] == "1"
    assert args[args.index("--autocompact") + 1] == "500000" and args[-2] == "--resume"
    assert s.sql(f"SELECT native_compacted FROM runs WHERE id='{over['id']}'") == "t"
    after = s.ask("require resume. repeat context", CLAUDE, cid)
    assert after["context_stats"]["resumed"] and after["context_stats"]["regrounded"], after["context_stats"]
    assert REGROUND in after["answer"] and "project_records" in after["answer"]
    assert s.sql(f"""SELECT session_reason||':'||k.cause FROM runs r JOIN chat_compactions k
                     ON k.id=r.session_compaction WHERE r.id='{after["id"]}'""") == "compaction:automatic"
    assert "Subfloor. Role" not in after["answer"]
    assert s.sql(f"SELECT count(DISTINCT session_id) FROM runs WHERE conversation_id='{cid}'") == "1"
    plain = s.ask("require resume. repeat context", CLAUDE, cid)
    assert REGROUND not in plain["answer"] and not plain["context_stats"]["regrounded"]
    # Codex: the same between turns.
    codex_cid = codex_first["conversation_id"]
    s.ask("require resume. CONTEXT=300000 WINDOW=1000000", CODEX, codex_cid)
    assert s.context(codex_cid)["limit"] == 500000
    s.quiet(codex_cid)
    s.ask("require resume. CONTEXT=510000 WINDOW=1000000", CODEX, codex_cid)
    rows = s.settled(codex_cid, 1)
    assert [(r["cause"], r["status"], r["tokens_before"], r["tokens_after"]) for r in rows] == \
        [("automatic", "done", 510000, 31000)], rows
    compacted = json.loads(s.notes(s.codex_home, "fixture-compact-args")[-1])
    assert compacted["params"]["config"]["model_auto_compact_token_limit"] == 500000
    assert "model_context_window" not in compacted["params"]["config"]
    assert compacted["params"]["sandbox"] == "read-only"
    codex_after = s.ask("require resume. repeat context", CODEX, codex_cid)
    assert REGROUND in codex_after["answer"] and codex_after["context_stats"]["resumed"]
    # A Codex compaction inside a turn.
    s.ask("require resume. CONTEXT=255000 AUTOCOMPACT=30000", CODEX, codex_cid)
    rows = s.settled(codex_cid, 2)
    assert (rows[1]["cause"], rows[1]["tokens_before"], rows[1]["tokens_after"]) == ("automatic", 255000, 30000), rows
    print("✓ Limits compact: harness compactions recorded, the backstop compacts both harnesses, re-ground once", flush=True)

    # 3. Manual Compact on both harnesses; refused while a turn runs, under
    #    100k, and when the harness turns it down.
    manual = s.ask("CONTEXT=180000 WINDOW=1000000", CLAUDE)
    mcid = manual["conversation_id"]
    assert s.context(mcid)["compact"] == {"supported": True, "available": True, "busy": False, "pending": None}
    s.compact(mcid)
    assert s.compact(mcid, status=409)["error"] in ("A compaction is already on its way.", "This chat has no saved session to compact yet.")
    rows = s.settled(mcid, 1)
    assert [(r["cause"], r["status"], r["tokens_before"], r["tokens_after"]) for r in rows] == \
        [("manual", "done", 180000, 12000)], rows
    status = s.context(mcid)
    assert status["context_tokens"] == 12000 and status["compactions"][0]["cause"] == "manual"
    assert status["burn"] > 0
    held = h.request(s.url + "/runs", {"kind": "ask", "prompt": "require resume. hold for steering",
                                       "selection": CLAUDE, "conversation_id": mcid})
    h.await_input(held, lambda r: r["status"] == "running")
    assert s.compact(mcid, status=409)["error"] == "Compact when this turn finishes."
    assert s.context(mcid)["compact"]["busy"]
    h.wait_for(held, "complete")
    s.ask("require resume. CONTEXT=150000", CLAUDE, mcid)
    (s.claude_home / "fixture-compact-refuse").touch()
    s.compact(mcid)
    rows = s.settled(mcid, 2)
    assert (rows[1]["status"], rows[1]["detail"]) == ("failed", "Not enough messages to compact."), rows
    (s.claude_home / "fixture-compact-refuse").unlink()
    codex_manual = s.ask("CONTEXT=150000", CODEX)
    s.compact(codex_manual["conversation_id"])
    rows = s.settled(codex_manual["conversation_id"], 1)
    assert [(r["cause"], r["status"], r["tokens_before"], r["tokens_after"]) for r in rows] == \
        [("manual", "done", 150000, 31000)], rows
    small = s.ask("CONTEXT=50000 WINDOW=1000000", CLAUDE)
    scid = small["conversation_id"]
    assert s.compact(scid, status=409)["error"] == "Compact helps once a chat passes 100k tokens."
    # Nothing happens on its own under 100k, at any idle age.
    s.idle(scid, 52)
    s.quiet(scid)
    print("✓ Manual Compact on Claude and Codex; refused during a turn, under 100k and by the harness", flush=True)

    # 4. Idle compaction inside the cache life of a large chat; never after
    #    expiry, never for a chat under 125k.
    warm = s.ask("CONTEXT=130000 WINDOW=1000000", CLAUDE)
    wcid = warm["conversation_id"]
    status = s.context(wcid)
    assert (status["cache_minutes"], status["idle_minutes"], status["large"], status["floor"]) == (60, 50, 125000, 100000)
    s.idle(wcid, 49)
    s.quiet(wcid, 6)
    s.idle(wcid, 52)
    rows = s.settled(wcid, 1)
    assert [(r["cause"], r["status"], r["tokens_before"]) for r in rows] == [("idle", "done", 130000)], rows
    # Once only for the same quiet spell: the compaction itself counts as activity.
    time.sleep(6)
    assert len(s.rows(wcid)) == 1
    expired = s.ask("CONTEXT=200000 WINDOW=1000000", CLAUDE)
    s.idle(expired["conversation_id"], 61)
    s.quiet(expired["conversation_id"])
    medium = s.ask("CONTEXT=120000 WINDOW=1000000", CLAUDE)
    s.idle(medium["conversation_id"], 52)
    s.quiet(medium["conversation_id"])
    cool = s.ask("CONTEXT=120000", CODEX)
    s.idle(cool["conversation_id"], 26)
    s.quiet(cool["conversation_id"])
    codex_idle = s.ask("CONTEXT=130000", CODEX)
    s.idle(codex_idle["conversation_id"], 26)
    rows = s.settled(codex_idle["conversation_id"], 1)
    assert (rows[0]["cause"], rows[0]["status"]) == ("idle", "done"), rows
    codex_cold = s.ask("CONTEXT=180000", CODEX)
    s.idle(codex_cold["conversation_id"], 46)
    s.quiet(codex_cold["conversation_id"])
    # The cold chat's status carries what the notice needs.
    status = s.context(expired["conversation_id"])
    assert status["context_tokens"] == 200000 and status["model_activity_at"] and status["compact"]["available"]
    print("✓ Idle compaction at 50/25 min for large chats; none after the 60/45 min cache life or under 125k", flush=True)

    # 5. A model switch replays history within the fixed 256 KiB budget.
    switch = s.ask("Original requirement: round tax per line. CONTEXT=30000", CLAUDE)
    swcid = switch["conversation_id"]
    s.ask("require resume. Second point: show totals in cents", CLAUDE, swcid)
    moved = s.ask("require fresh. repeat context", CODEX, swcid)
    stats = moved["context_stats"]
    assert stats["switched"] and stats["budget"] == 262144 and stats["bytes"] <= 262144, stats
    for text in ("Model switch from claude", "round tax per line", "show totals in cents"):
        assert text in moved["answer"], text
    assert REGROUND not in moved["answer"]
    status = s.context(swcid)
    assert status["provider"] == "codex" and status["limit"] == min(status["context_window"] or 500000, 500000)
    print("✓ Model switch replays earlier exchanges within 256 KiB", flush=True)

    # 6. A Build moves to the chat's worktree without losing the session.
    session = s.ask("require fresh", CLAUDE)
    bcid = session["conversation_id"]
    asked = s.ask("require resume. repeat context", CLAUDE, bcid)
    built = s.ask("Fix the sum", CLAUDE, bcid, kind="build", status="verified")
    again = s.ask("require resume. Fix the sum again", CLAUDE, bcid, kind="build", status="verified")
    assert asked["context_stats"]["resumed"] and built["context_stats"]["resumed"]
    assert built["context_stats"]["turns"] == 2 and built["context_stats"]["bytes"] == 0
    assert again["context_stats"]["resumed"] and not again["context_stats"]["regrounded"]
    assert REGROUND not in asked["answer"]
    print("✓ Ask and Build share one native session", flush=True)

    # 7. A restart during a compaction: reported as stopped, and the next turn
    #    re-grounds on the same session.
    restart = s.ask("CONTEXT=190000 WINDOW=1000000", CLAUDE)
    rcid = restart["conversation_id"]
    (s.claude_home / "fixture-compact-hold").touch()
    s.compact(rcid)
    until = time.monotonic() + 20
    while s.sql(f"SELECT status FROM chat_compactions WHERE conversation_id='{rcid}'") != "running":
        assert time.monotonic() < until
        time.sleep(.2)
    h.stop()
    (s.claude_home / "fixture-compact-hold").unlink()
    h.launch()
    rows = s.settled(rcid, 1)
    assert rows[0]["status"] == "failed" and rows[0]["detail"].startswith("The server stopped"), rows
    assert s.sql(f"SELECT native_compacted FROM runs WHERE id='{restart['id']}'") == "t"
    resumed = s.ask("require resume. repeat context", CLAUDE, rcid)
    assert REGROUND in resumed["answer"] and resumed["context_stats"]["resumed"]
    print("✓ A restart mid-compaction is reported and the chat continues", flush=True)

    # 8. The stored history setting and the old API field are ignored.
    s.sql("UPDATE operators SET history_kib=64")
    h.request("preferences", {"history_kib": 512})
    assert "history_kib" not in h.request("state")["preferences"]
    replay = s.ask("require fresh. repeat context", OPUS, swcid)
    assert replay["context_stats"]["budget"] == 262144
    print("✓ Stored and posted history budgets are ignored without an error", flush=True)

    # 9. Every Claude compaction launch (manual, backstop, idle) runs without
    #    --disable-slash-commands, so its prompt must be only the host's literal
    #    /compact: no other free text in the arguments and nothing on stdin.
    import re
    uuid_re = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
    values = {"/compact", "stream-json", "", "dontAsk", "none", "1", "500000",
              '{"disableAllHooks":true,"autoMemoryEnabled":false}'}
    launches = [json.loads(line) for line in s.notes(s.claude_home, "fixture-compact-args")]
    causes = {r for r in s.sql("SELECT DISTINCT cause FROM chat_compactions WHERE provider='claude'").splitlines()}
    assert {"manual", "automatic", "idle"} <= causes, causes
    # Backstop, manual, refused and idle; the restart test may stop its launch first.
    assert len(launches) >= 4, len(launches)
    for launch in launches:
        args = launch["args"]
        assert launch["stdin"] == "" and args[:2] == ["--print", "/compact"] and args.count("/compact") == 1, launch
        assert "--disable-slash-commands" not in args and args[-2] == "--resume" and uuid_re.fullmatch(args[-1])
        free = [a for a in args[:-1] if not a.startswith("--") and a not in values]
        assert not free, free
        assert all(not a.startswith("--") or a.startswith("--model=") or "=" not in a for a in args), args
    print("✓ Claude compactions send only the literal /compact, nothing on stdin", flush=True)

    # 10. Migration order: a server that already applied a later migration
    #     (0081, exposure) before 0080 still applies 0080.
    h.stop()
    s.sql("""ALTER TABLE runs DROP CONSTRAINT runs_session_compaction_fkey;
             DROP TABLE chat_compactions, chat_context, context_windows;
             ALTER TABLE model_usage DROP COLUMN cache_write_input_tokens;
             DELETE FROM _sqlx_migrations WHERE version=80""")
    assert s.sql("SELECT count(*) FROM _sqlx_migrations WHERE version>80") != "0"
    h.launch()
    assert s.sql("SELECT count(*) FROM _sqlx_migrations WHERE version=80") == "1"
    s.ask("CONTEXT=60000", CLAUDE)
    print("✓ 0080 applies after a later migration", flush=True)
