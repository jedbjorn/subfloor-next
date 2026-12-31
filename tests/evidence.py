"""Evidence of a feature on integration.py's disposable server: what is deleted
and what is not. The clock moves in the database; nothing waits for days."""
import hashlib
import json
import os
import subprocess
import uuid
from pathlib import Path
import test_files

DEV = {"provider": "codex", "workload": "big", "model": "standard"}
REV = {"provider": "claude", "workload": "medium", "model": "sonnet"}
SECRET = "sk-test-evidence-7f3b9a2c"
NAMES = ["clip.webm", "notes.md", "proof.png", "slides.html"]


class World:
    def __init__(self, h, project):
        self.h, self.api, self.sql = h, h.request, h.sql
        self.pid = project["id"]
        self.project = project
        self.url = f"projects/{self.pid}"
        self.cards = {}

    def card(self, title, status="next"):
        self.cards[title] = self.api(self.url + "/features", {"title": title, "status": status})["id"]
        return self.cards[title]

    def plan(self, title):
        return next(f for f in self.api(self.url + "/plan")["features"] if f["id"] == self.cards[title])

    def status(self, title, status):
        self.api(self.url + "/features", {**self.plan(title), "status": status})

    def build(self, title=None, prompt="Fix arithmetic", kind="build", expect="verified"):
        run = self.api(self.url + "/runs", {"kind": kind, "prompt": prompt,
                                            "feature_id": title and self.cards[title]})
        return self.h.wait_for(run, expect, timeout=90)

    def ask(self, prompt, title=None, role="DEV"):
        run = self.api(self.url + "/runs", {"kind": "ask", "prompt": prompt, "role": role,
                                            "feature_id": title and self.cards[title]})
        return self.h.wait_for(run, "complete", timeout=90)

    def files(self, title=None, kinds="'build','sprint'"):
        """What the host holds of the work on a card, or of work on no card."""
        card = f"='{self.cards[title]}'" if title else " IS NULL"
        return json.loads(self.sql(f"""SELECT coalesce(jsonb_agg(jsonb_build_object(
                'id',o.id,'name',o.name,'evidence',o.evidence,'held',o.expires_at='infinity',
                'there',o.bytes IS NOT NULL,'moved',o.moved_to,'kept',o.kept_at IS NOT NULL,
                'days',CASE WHEN o.expires_at<'infinity' THEN extract(epoch FROM o.expires_at-now())/86400 END)
                ORDER BY o.name,o.id),'[]')
            FROM outputs o JOIN runs r ON r.id=o.run_id WHERE r.kind IN ({kinds}) AND r.feature_id{card}"""))

    def held(self, title, count=4):
        files = self.files(title)
        assert len(files) == count and all(f["evidence"] and f["held"] and f["there"] for f in files), (title, files)

    def counting(self, title, days=7, count=4):
        files = self.files(title)
        assert len(files) == count and all(f["evidence"] and f["there"] and abs(f["days"] - days) < .05
                                           for f in files), (title, days, files)

    def countdown(self, title):
        return int(self.sql(f"SELECT count(*) FROM evidence_countdowns WHERE feature_id='{self.cards[title]}'"))

    def later(self, days=0, hours=0):
        """The clock moves: every date is that much closer."""
        step = f"interval '{days} days {hours} hours'"
        self.sql(f"UPDATE outputs SET expires_at=expires_at-{step} WHERE kept_at IS NULL AND expires_at<'infinity';"
                 f"UPDATE evidence_countdowns SET started_at=started_at-{step}")

    def swept(self):
        """Wait for the server's own sweep to have taken everything overdue."""
        self.until("SELECT (SELECT count(*) FROM outputs WHERE kept_at IS NULL AND expires_at<=now() "
                   "AND bytes IS NOT NULL)+(SELECT count(*) FROM evidence_countdowns WHERE NOT swept "
                   "AND started_at+interval '7 days'<=now())", "0")

    def until(self, query, want):
        end = self.h.time.monotonic() + 60
        while (got := self.sql(query)) != want:
            assert self.h.time.monotonic() < end, (query, got)
            self.h.time.sleep(.3)

    def number(self, title):
        return self.plan(title)["number"]

    def measure(self, title=None, write=None, call=None, chat=None, role="DEV", expect="complete", **order):
        """An Ask whose agent leaves these files and asks these things."""
        order = {"write": write or {}, "call": call or [], **order}
        body = {"kind": "ask", "prompt": "Measure\nBENCH " + json.dumps(order), "role": role}
        body.update({"conversation_id": chat} if chat else {"feature_id": title and self.cards[title]})
        row = self.ended(self.api(self.url + "/runs", body))
        assert row["status"] == expect, row
        said = None
        if "\nBENCH " in (row["answer"] or ""):
            said = json.JSONDecoder().raw_decode(row["answer"].split("\nBENCH ", 1)[1])[0]
        return row, said

    def ended(self, run):
        end = self.h.time.monotonic() + 90
        while True:
            row = next(r for r in self.api(f"state?conversation={run['conversation_id']}")["runs"]
                       if r["id"] == run["id"])
            if row["status"] not in ("queued", "running"):
                return row
            assert self.h.time.monotonic() < end, row
            self.h.time.sleep(.2)

    def benchmarks(self):
        """Every name with its current result and how many runs it has."""
        return json.loads(self.sql(f"""SELECT coalesce(jsonb_object_agg(c.name, jsonb_build_object(
                'number',c.number,'body',c.body,'feature',n.number,'role',c.role,'commit',c.commit_id,
                'by',c.added_by,'on',to_char(c.measured_at AT TIME ZONE 'UTC','YYYY-MM-DD'),
                'runs',(SELECT count(*) FROM benchmark_runs r WHERE r.benchmark_id=c.benchmark_id))),'{{}}')
            FROM benchmark_current c LEFT JOIN feature_numbers n ON n.feature_id=c.feature_id
            WHERE c.project_id='{self.pid}'"""))

    def view(self, title, **kwargs):
        return self.api(f"{self.url}/features/{self.cards[title]}/evidence", **kwargs)

    def move(self, title, **kwargs):
        return self.api(f"{self.url}/features/{self.cards[title]}/evidence/move", {}, **kwargs)

    def due(self, **kwargs):
        return [i for i in self.api("attention", **kwargs)["items"] if i["area"] == "evidence"]

    def raw(self, item, **kwargs):
        return self.api("outputs/" + item["id"], raw=True, **kwargs)[1]

    def digests(self, title):
        return {f["name"]: hashlib.sha256(self.raw(f)).hexdigest() for f in self.files(title)}


def exercise(h, project, fresh):
    w = World(h, project)
    api, sql = w.api, w.sql
    home = Path(os.environ["HOME"])
    assert not (home / "Subfloor evidence").exists()
    # A planner and a reviewer need a team.
    api(w.url, {**project, "mode": "small"})
    api("vault/entries", {"name": "Evidence key", "kind": "custom", "value": SECRET})

    # ---- While the work goes on, everything stays.
    for title in ("Totals", "Export", "Old report", "Printing", "Rounding", "Imported"):
        w.card(title)
    for title in ("Totals", "Export", "Old report", "Printing", "Imported"):
        w.build(title)
        w.held(title)
    w.build()
    w.ask("Hand me the totals as files", "Totals")
    loose, asked = w.files(), w.files("Totals", "'ask'")
    assert [f["name"] for f in loose] == NAMES and not any(f["evidence"] or f["held"] for f in loose), loose
    assert [round(f["days"]) for f in loose] == [3, 7, 3, 7], loose
    assert len(asked) == 30 and not any(f["evidence"] or f["held"] for f in asked), "A chat's files keep their times"
    library = api(w.url + "/outputs?kind=image&limit=50")["items"]
    proof = next(i for i in library if i["id"] == w.files("Totals")[2]["id"])
    assert proof["evidence"] and proof["expires_at"] is None and not proof["can_keep"] and not proof["expired"], proof
    refused = api(f"outputs/{proof['id']}/keep", {"keep": True}, status=409)
    assert "no Keep" in refused["error"], refused
    kept = next(f for f in loose if f["name"] == "notes.md")
    api(f"outputs/{kept['id']}/keep", {"keep": True})
    before = w.digests("Totals")
    w.later(days=30)
    w.swept()
    w.held("Totals")
    assert w.digests("Totals") == before
    assert [f["there"] for f in w.files()] == [False, True, False, False]
    assert not any(f["there"] for f in w.files("Totals", "'ask'"))
    print("✓ A feature's files outlive 72 hours and seven days while its work goes on; "
          "files of no feature and of a chat go as before, and evidence has no Keep", flush=True)

    # ---- They are private.
    mine = w.view("Totals")
    assert [f["name"] for f in mine["files"]] == NAMES and mine["deletes_at"] is None, mine
    assert "folder" not in mine, "Move all is offered once the files have a date"
    w.move("Totals", status=409)
    w.held("Totals")
    theirs = w.view("Totals", remote=h.USER)
    assert theirs["files"] == [] and "folder" not in theirs, theirs
    api("outputs/" + proof["id"], remote=h.USER, status=404)
    w.move("Totals", remote=h.USER, status=403)
    w.view("Totals", remote="stranger@example.test", status=403)
    api(f"projects/{fresh['id']}/features/{w.cards['Totals']}/evidence", status=404)
    assert not (home / "Subfloor evidence").exists()
    print("✓ Another member sees no files of mine and cannot move them", flush=True)

    # ---- The seven days start when the sprint freezes the spec; a frozen spec
    # ---- from an import, or frozen by hand, starts nothing.
    revision = lambda: next(p["plan_revision"] for p in api("state")["projects"] if p["id"] == w.pid)
    run = api(w.url + "/runs", {"kind": "sprint", "feature_id": w.cards["Rounding"], "selection": DEV,
                                "planner": DEV, "reviewer": REV, "prompt": "Fix arithmetic VERIFY_MUTE",
                                "request_id": str(uuid.uuid4()), "expected_plan_revision": revision()})
    done = h.wait_for(run, "verified", timeout=150)
    assert done["delivery"]["stage"] == "concluded", done["delivery"]
    assert w.plan("Rounding")["status"] == "next" and w.countdown("Rounding") == 1
    w.counting("Rounding", count=len(w.files("Rounding")))
    assert w.files("Rounding"), "The sprint handed over files"
    for kind in ("spec", "doc"):
        sql(f"INSERT INTO documents(project_id,feature_id,title,body,kind,frozen) VALUES"
            f"('{w.pid}','{w.cards['Imported']}','Brought from v1','Old scope','{kind}',true)")
    assert w.countdown("Imported") == 0
    w.held("Imported")
    print("✓ Freezing the sprint's spec starts the seven days; an imported frozen spec starts nothing", flush=True)

    # ---- A card shipped before the upgrade, one in work, one already frozen.
    w.status("Printing", "shipped")
    w.counting("Printing")
    rounding = len(w.files("Rounding"))
    w.card("Stale")
    w.build("Stale")
    sql(f"""WITH d AS (INSERT INTO documents(project_id,feature_id,title,body,kind,frozen,updated_at)
                  SELECT '{w.pid}','{w.cards['Stale']}',t,'x',k,true,now()-interval '30 days'
                  FROM (VALUES('Stale spec','spec'),('Stale notes','doc')) v(t,k) RETURNING id,kind)
        INSERT INTO delivery_documents(run_id,spec_id,doc_id)
        SELECT r.id,s.id,n.id FROM runs r,d s,d n
        WHERE r.feature_id='{w.cards['Stale']}' AND s.kind='spec' AND n.kind='doc';
        UPDATE runs SET created_at=now()-interval '31 days' WHERE feature_id='{w.cards['Stale']}'""")
    upgrade(w, h)
    # The update takes no time from a file.
    saved = w.files("Stale")
    assert w.countdown("Stale") == 1 and all(f["there"] and f["evidence"] for f in saved), saved
    assert [round(f["days"]) for f in saved] == [3, 7, 3, 7], saved
    # Seen. They would have their own reminders below.
    sql(f"DELETE FROM outputs WHERE run_id IN (SELECT id FROM runs WHERE feature_id='{w.cards['Stale']}')")
    for title in ("Totals", "Export", "Old report", "Imported"):
        w.held(title)
        assert w.countdown(title) == 0
    assert w.countdown("Rounding") == 1
    frozen = float(sql("SELECT extract(epoch FROM c.started_at-s.updated_at) FROM evidence_countdowns c "
                       "JOIN runs r ON r.feature_id=c.feature_id JOIN delivery_documents d ON d.run_id=r.id "
                       f"JOIN documents s ON s.id=d.spec_id WHERE c.feature_id='{w.cards['Rounding']}'"))
    assert frozen == 0, frozen
    w.counting("Rounding", count=rounding)
    old = w.files("Printing")
    assert not any(f["evidence"] or f["held"] for f in old) and [round(f["days"]) for f in old] == [3, 7, 3, 7], old
    assert next(f for f in w.files() if f["name"] == "notes.md")["kept"]
    assert w.digests("Totals") == before
    print("✓ An upgrade holds the files of open features, counts a frozen one from its freeze and "
          "leaves shipped, kept and other files as they were", flush=True)

    capture(w, h)
    checks(w, h)

    # ---- Shipped or retired starts them too; a reopened card holds them again.
    w.status("Old report", "retired")
    w.counting("Old report")
    w.status("Export", "shipped")
    w.counting("Export")
    w.status("Totals", "shipped")
    w.counting("Totals")
    w.later(days=2)
    w.status("Totals", "in_progress")
    assert w.countdown("Totals") == 0
    w.held("Totals")
    w.status("Totals", "shipped")
    w.counting("Totals")
    # New work on an open card holds its files again; on a closed one the new
    # files have seven days of their own.
    w.build("Rounding")
    assert w.countdown("Rounding") == 0
    w.held("Rounding", count=rounding + 4)
    w.build("Printing")
    files = w.files("Printing")
    new = [f for f in files if f["evidence"]]
    assert len(files) == 8 and len(new) == 4 and all(abs(f["days"] - 7) < .05 for f in new), files
    print("✓ Shipping and retiring start the seven days, reopening and new work hold the files", flush=True)

    # ---- Move all puts them in the server owner's folder.
    export = w.view("Export")
    assert export["folder"] == f"~/Subfloor evidence/{project['name']}/{w.number('Export')} Export", export
    folder = home / export["folder"].removeprefix("~/")
    # A sprint that waits, at a usage limit or for its person, has not ended: it still reads its own.
    run = f"WHERE feature_id='{w.cards['Export']}' AND kind='build'"
    for stage in ("limited", "escalated"):
        sql(f"""UPDATE runs SET status='blocked',job_follow_up=false,delivery='{{"stage":"{stage}","rounds":[]}}' {run}""")
        waits = w.move("Export")
        assert not waits["moved"] and len(waits["failed"]) == 4, (stage, waits)
        w.counting("Export", days=5)
    sql(f"UPDATE runs SET status='verified',job_follow_up=true,delivery=NULL {run}")
    assert not folder.exists()
    folder.mkdir(parents=True)
    (folder / "notes.md").write_text("mine, from before")
    sql(f"""UPDATE outputs SET name=repeat('é',120)||'.webm' WHERE name='clip.webm' AND run_id IN
        (SELECT id FROM runs {run})""")
    long = "é" * 47 + ".webm"
    want = w.digests("Export")
    moved = w.move("Export")
    assert not moved["failed"] and len(moved["moved"]) == 4 and moved["folder"] == export["folder"], moved
    assert (folder / "notes.md").read_text() == "mine, from before", "Nothing is overwritten"
    got = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in folder.iterdir() if p.name != "notes.md"}
    renamed = {"notes.md": "notes-2.md", "é" * 120 + ".webm": long}
    assert got == {renamed.get(name, name): digest for name, digest in want.items()}, got
    assert all((folder / name).stat().st_mode & 0o777 == 0o600 for name in got)
    for f in w.files("Export"):
        assert not f["there"] and f["moved"] == f"{export['folder']}/" + renamed.get(f["name"], f["name"]), f
        api("outputs/" + f["id"], status=410)
    shown = w.view("Export")
    assert [bool(f["moved_to"]) for f in shown["files"]] == [True] * 4 and shown["deletes_at"] is None, shown
    w.move("Export", status=409)
    print("✓ Move all writes the files beside what is there, readable by the owner alone, "
          "and releases them from the server", flush=True)

    # ---- Reminders three days and one day before.
    assert w.due() == []
    w.later(days=4, hours=1)
    due = w.due()
    by_title = {i["evidence"]["title"]: i for i in due}
    assert set(by_title) == {"Totals", "Old report", "Printing"}, due
    item = by_title["Totals"]
    assert item["level"] == "amber" and item["project"] == w.pid, item
    assert (item["evidence"]["files"], item["evidence"]["feature"]) == (4, w.cards["Totals"]), item
    assert item["evidence"]["bytes"] == sum(len(w.raw(f)) for f in w.files("Totals"))
    assert w.due(remote=h.USER) == []
    w.later(days=2)
    assert {i["level"] for i in w.due()} == {"red"}, w.due()
    print("✓ A reminder shows three days before and turns red a day before, to the owner of the files only",
          flush=True)

    # ---- Seven days are over.
    w.later(days=1)
    w.swept()
    assert w.due() == []
    for title in ("Totals", "Old report"):
        files = w.files(title)
        assert len(files) == 4 and not any(f["there"] for f in files), (title, files)
        api("outputs/" + files[0]["id"], status=410)
        assert w.view(title)["files"] == []
    assert not any(f["there"] for f in w.files("Printing") if f["evidence"])
    w.held("Imported")
    w.held("Rounding", count=rounding + 4)
    assert next(f for f in w.files() if f["name"] == "notes.md")["there"]
    assert got == {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in folder.iterdir()
                   if p.name != "notes.md"}, "Moved files are not the server's to delete"
    # Reopening brings nothing back and holds nothing that is gone.
    w.status("Totals", "next")
    assert not any(f["there"] or f["held"] for f in w.files("Totals"))
    assert w.benchmarks()["search"]["body"], "A result outlives its feature's files"
    print("✓ After seven days the media is deleted and the current results stay", flush=True)

    lifetime(w, h)
    search(w, h)
    imported(w, h, fresh)


def upgrade(w, h):
    """The same files under the earlier schema, then this server starts on them."""
    migrations = Path(os.environ.get("SF_TEST_MIGRATIONS", "migrations"))
    earlier = (migrations / "0083_limits.sql").read_text()
    earlier = earlier[earlier.index("CREATE OR REPLACE FUNCTION output_info"):]
    earlier = earlier[:earlier.index("$$;") + 3]
    h.stop()
    w.sql("""
        BEGIN;
        DROP TRIGGER evidence_frozen ON delivery_documents;
        DROP TRIGGER evidence_card ON features;
        DROP TRIGGER evidence_work ON runs;
        DROP TRIGGER evidence_file ON outputs;
        DROP FUNCTION evidence_frozen(),evidence_card(),evidence_work(),evidence_file(),
            evidence_start(uuid),evidence_hold(uuid);
        -- What the earlier server set: 72 hours for pictures and video, seven days for the rest.
        UPDATE outputs SET expires_at=now()+CASE WHEN kind IN ('image','video') THEN interval '72 hours'
            ELSE interval '7 days' END WHERE expires_at='infinity' OR evidence;
        ALTER TABLE outputs DROP COLUMN evidence, DROP COLUMN moved_to;
        DROP FUNCTION evidence_sweep(),benchmark_prune(uuid),benchmark_held(uuid),evidence_pending(uuid);
        DROP VIEW benchmark_current;
        DROP TABLE evidence_countdowns, benchmark_runs, benchmarks, benchmark_read, benchmark_notes;
    """ + earlier + "DELETE FROM _sqlx_migrations WHERE version=138; COMMIT;")
    h.launch()
    assert w.sql("SELECT count(*) FROM _sqlx_migrations WHERE version=138") == "1"


def capture(w, h):
    """Results written to the benchmarks folder are read when the turn ends."""
    sql = w.sql
    totals = w.number("Totals")
    first = "# Search 20,000 families\n\n## p95\n410 ms\n"
    row, said = w.measure("Totals", {f"feature-{totals}/search.md": first})
    assert said["folder"] == "/tmp/.subfloor-benchmarks", "Not where the server keeps its state: " + said["folder"]
    got = w.benchmarks()["search"]
    assert (got["body"], got["feature"], got["role"], got["runs"], got["by"]) == (first, totals, "DEV", 1, "local"), got
    # The same file again is not a new run, a changed one is.
    chat = row["conversation_id"]
    w.measure(chat=chat)
    assert w.benchmarks()["search"]["runs"] == 1
    second = first.replace("410", "320")
    w.measure(chat=chat, write={f"Feature_{totals}/search.md": second})
    got = w.benchmarks()["search"]
    assert (got["body"], got["runs"]) == (second, 2), got
    print("✓ A file in the benchmarks folder is recorded once; written again it is the current result "
          "and the earlier run stays while the work goes on", flush=True)

    # A build in its own worktree: folders as people type them, and none of it in Git.
    w.card("Worktree")
    built = w.number("Worktree")
    order = {"write": {f"F{built}/export-time.md": "# Export time\n\n2.4 s\n",
                       f"{built}-evidence/rows.md": "# Rows\n\n10,000\n", "no-folder.md": "# No folder\n\n1\n"}}
    run = w.api(w.url + "/runs", {"kind": "build", "prompt": "Fix arithmetic\nBENCH " + json.dumps(order),
                                  "feature_id": w.cards["Worktree"]})
    row = h.wait_for(run, "verified", timeout=90)
    got = w.benchmarks()
    assert {n: got[n]["feature"] for n in ("export-time", "rows", "no-folder")} == \
        dict.fromkeys(("export-time", "rows", "no-folder"), built), got
    assert got["export-time"]["commit"], got
    tree = sql(f"SELECT worktree FROM runs WHERE id='{row['id']}'")
    status = subprocess.check_output(["git", "-C", tree, "status", "--porcelain", "--untracked-files=all"], text=True)
    assert "benchmarks" not in status and "benchmarks" not in row["diff"], (status, row["diff"])
    print("✓ A build's results are read from its worktree, tolerant of how the folder is typed, "
          "and nothing of the folder reaches Git", flush=True)

    # A wrong path is not lost: the next turn hears what is wrong.
    kept = len(w.benchmarks())
    order = {"feature-999/nowhere.md": "# Nowhere\n", "loose.md": "# Loose\n",
             f"feature-{totals}/spec-999/spec.md": "# Spec\n", f"feature-{totals}/data.json": "{}",
             f"feature-{totals}/leak.md": f"# Leak\n\ntoken {SECRET}\n",
             f"feature-{totals}/long.md": "# Long\n" + "x" * 16384}
    row, said = w.measure(write=order)
    assert said["notes"] == [] and len(w.benchmarks()) == kept, (said, w.benchmarks())
    assert (h.state / "asides" / row["conversation_id"] / "benchmarks/loose.md").exists()
    row, said = w.measure(chat=row["conversation_id"])
    notes = "\n".join(said["notes"])
    for words in ("feature-999/nowhere.md, there is no feature 999", "loose.md, its path names no feature",
                  f"feature {totals} has no spec 999", "it is not a Markdown file", "it holds a secret",
                  "over 16 KB", "/feature-<number>/[spec-<number>/]<name>.md"):
        assert words in notes, (words, notes)
    assert SECRET not in notes and len(said["notes"]) == 6, notes
    row, said = w.measure(chat=row["conversation_id"], write={f"feature-{totals}/loose.md": "# Loose\n"})
    assert said["notes"] == [] and w.benchmarks()["loose"]["feature"] == totals, (said, w.benchmarks())
    print("✓ A file in the wrong place stays, the next turn says why in one line, and nothing is guessed",
          flush=True)

    # A turn that fails or is stopped measured what it measured.
    w.measure("Totals", {f"feature-{totals}/at-limit.md": "# At the limit\n"}, fail=True, expect="failed")
    w.until("SELECT count(*) FROM benchmarks WHERE name='at-limit'", "1")
    order = {"write": {f"feature-{totals}/stopped.md": "# Stopped\n"}}
    run = w.api(w.url + "/runs", {"kind": "ask", "role": "DEV", "feature_id": w.cards["Totals"],
                                  "prompt": "Measure\nBENCH " + json.dumps(order) + "\nHOLD: stopped"})
    end = h.time.monotonic() + 60
    while not list(h.state.rglob("stopped.md")):
        assert h.time.monotonic() < end, "The held turn wrote nothing"
        h.time.sleep(.2)
    w.api(f"runs/{run['id']}/cancel", {})
    w.until("SELECT count(*) FROM benchmarks WHERE name='stopped'", "1")
    assert w.ended(run)["status"] == "cancelled"
    print("✓ A turn that failed or was cancelled is read too", flush=True)

    # Told once in a session: a follow-up is only what was typed, until a
    # compaction may have dropped it or the chat moves to a worktree.
    w.card("Told")
    row, said = w.measure("Told")
    assert said["told"] and said["folder"] == "/tmp/.subfloor-benchmarks", said
    chat = row["conversation_id"]
    assert not w.measure(chat=chat)[1]["told"]
    assert not w.measure(chat=chat, say="native compact")[1]["told"]
    assert w.measure(chat=chat)[1]["told"], "A compaction may have dropped it"
    assert not w.measure(chat=chat)[1]["told"]
    order = {"write": {f"feature-{w.number('Told')}/after-ask.md": first}}
    run = w.api(w.url + "/runs", {"kind": "build", "prompt": "Fix arithmetic\nBENCH " + json.dumps(order),
                                  "conversation_id": chat})
    built = h.wait_for(run, "verified", timeout=90)
    said = json.JSONDecoder().raw_decode(built["answer"].split("\nBENCH ", 1)[1])[0]
    assert built["context_stats"]["resumed"] and said["told"] and said["folder"] == "benchmarks", said
    assert w.benchmarks()["after-ask"]["body"] == first
    row, said = w.measure(chat=chat)
    assert said["folder"] == "benchmarks" and said["told"] != row["context_stats"]["resumed"], (said, row)
    print("✓ The folder is told to a new session, again after a compaction and in a new working folder, "
          "and not with a follow-up", flush=True)


def checks(w, h):
    """A check and a Live drive leave results in the copy they run in."""
    w.card("Measured")
    number = w.number("Measured")
    write = lambda name: (f"mkdir -p benchmarks/feature-{number}\n"
                          f"printf '# {name}\\n\\n12 ms\\n' > benchmarks/feature-{number}/{name}.md")
    endpoint = w.url + "/environments"
    machine = next(p for p in w.api("state")["projects"] if p["id"] == w.pid)["machine_id"]

    def configure(**extra):
        local = next(e for e in w.api(endpoint)["environments"] if e["id"] == machine)
        w.api(endpoint, {"action": "configure", "id": machine, "revision": local["settings_revision"],
                         "activate": True, "packs": [], **extra})

    configure(verify=h.CHECK + "\n" + write("check-time"), live_drive="echo HTTP 200\n" + write("drive-time"))
    run = w.api(w.url + "/runs", {"kind": "build", "prompt": "Exercise the calculator", "live_drive": True,
                                  "feature_id": w.cards["Measured"],
                                  "selection": {"provider": "claude", "workload": "medium", "model": "sonnet"},
                                  "reviewer": {"provider": "codex", "workload": "big", "model": "standard"}})
    h.wait_for(run, "verified", timeout=150)
    got = w.benchmarks()
    assert got["check-time"]["feature"] == got["drive-time"]["feature"] == number, got
    # Also with the project's test files there.
    test_files.put(h, w.pid, "input.txt", b"made-up input")
    read = 'test -r "$SF_TEST_FILES/input.txt"\n'
    # Keep the first evidence write in flight across the runner's 500ms
    # cancellation poll, before the result's foreign key can lock the run.
    h.sql("""CREATE FUNCTION delay_stopped_benchmark() RETURNS trigger LANGUAGE plpgsql AS $$
                BEGIN PERFORM pg_sleep(1.5); RETURN NEW; END $$;
             CREATE TRIGGER delay_stopped_benchmark BEFORE INSERT ON benchmarks
                FOR EACH ROW WHEN (NEW.name='stopped-check') EXECUTE FUNCTION delay_stopped_benchmark()""")
    try:
        for name, extra in (
                ("stopped-check", {"verify": read + write("stopped-check") + "\nsleep 60", "live_drive": ""}),
                ("stopped-drive", {"verify": h.CHECK, "live_drive": read + write("stopped-drive") + "\nsleep 60"})):
            configure(**extra)
            run = w.api(w.url + "/runs", {"kind": "build", "prompt": "Exercise the calculator",
                                          "live_drive": bool(extra["live_drive"]), "feature_id": w.cards["Measured"],
                                          "selection": {"provider": "claude", "workload": "medium", "model": "sonnet"},
                                          "reviewer": {"provider": "codex", "workload": "big", "model": "standard"}})
            body = f"# {name}\n\n12 ms"
            end = h.time.monotonic() + 90
            while not any(path.read_text().strip() == body for path in h.state.rglob(name + ".md")):
                assert h.time.monotonic() < end, "It wrote nothing: " + name
                h.time.sleep(.2)
            w.api(f"runs/{run['id']}/cancel", {})
            w.until(f"SELECT count(*) FROM benchmarks WHERE name='{name}'", "1")
            assert h.sql(f"SELECT r.body FROM benchmarks b JOIN benchmark_runs r ON r.benchmark_id=b.id "
                         f"WHERE b.name='{name}' AND r.run_id='{run['id']}'") == body
            assert w.ended(run)["status"] == "cancelled"
    finally:
        h.sql("DROP TRIGGER delay_stopped_benchmark ON benchmarks; DROP FUNCTION delay_stopped_benchmark()")
    configure(verify=h.CHECK, live_drive="")
    w.api(f"{w.url}/test-files?path=input.txt", {}, method="DELETE")
    print("✓ What a check and a Live drive measured is read from the copy they ran in, also when "
          "they are stopped", flush=True)


def lifetime(w, h):
    """Earlier runs go with their work; the current result stays; a dropped
    feature's results fall back to what other work measured."""
    w.card("Latency")
    w.card("Faster")
    a, b = w.number("Latency"), w.number("Faster")
    path = lambda n: f"feature-{n}/latency.md"
    row, _ = w.measure("Latency", {path(a): "# Latency\n900 ms\n"})
    w.measure(chat=row["conversation_id"], write={path(a): "# Latency\n600 ms\n"})
    runs = lambda: (w.benchmarks()["latency"]["runs"], w.benchmarks()["latency"]["body"].split()[-2])
    w.status("Latency", "shipped")
    w.later(days=6)
    w.status("Latency", "next")
    w.later(days=8)
    w.swept()
    assert runs() == (2, "600"), runs()
    w.status("Latency", "shipped")
    w.later(days=6, hours=23)
    assert runs() == (2, "600"), runs()
    w.later(hours=2)
    w.swept()
    assert runs() == (1, "600"), runs()
    # Later work holds what it replaced, to fall back to.
    w.measure("Faster", {path(b): "# Latency\n300 ms\n", f"feature-{b}/only-here.md": "# Only here\n"})
    assert runs() == (2, "300"), runs()
    w.status("Faster", "retired")
    w.later(days=6)
    assert runs() == (2, "300") and "only-here" in w.benchmarks(), w.benchmarks()
    w.later(days=1, hours=1)
    w.swept()
    assert runs() == (1, "600"), runs()
    assert w.benchmarks()["latency"]["feature"] == a and "only-here" not in w.benchmarks()
    for title in ("Done", "First open", "Second open"):
        w.card(title)
    results = lambda title, ms: w.measure(title, {f"feature-{w.number(title)}/startup.md": f"# Startup\n{ms} ms\n"})
    startup = lambda: (w.benchmarks()["startup"]["runs"], w.benchmarks()["startup"]["body"].split()[-2])
    results("Done", 100)
    w.status("Done", "shipped")
    w.later(days=7, hours=1)
    w.swept()
    results("First open", 200)
    results("Second open", 300)
    assert startup() == (3, "300"), startup()
    for title in ("First open", "Second open"):
        w.status(title, "retired")
    w.later(days=7, hours=1)
    w.swept()
    assert startup() == (1, "100"), startup()
    # A card still open after its seven days is not done: what was done stays.
    w.card("Third open")
    results("Third open", 400)
    w.sql(f"SELECT evidence_start('{w.cards['Third open']}')")
    w.later(days=7, hours=1)
    w.swept()
    assert startup() == (2, "400"), startup()
    w.status("Third open", "retired")
    w.later(days=7, hours=1)
    w.swept()
    assert startup() == (1, "100"), startup()
    print("✓ Earlier runs go seven days after their work ends, a reopened card keeps them, and dropped "
          "work, also two at once, falls back to the result of work that is done", flush=True)


def search(w, h):
    """About fifty results and several hundred earlier runs, asked in plain words."""
    w.card("Speed")
    feature = w.cards["Speed"]
    w.sql(f"""INSERT INTO benchmarks(project_id,number,name)
        SELECT '{w.pid}',100+i,'case-'||i FROM generate_series(1,48) i;
        INSERT INTO benchmarks(project_id,number,name) VALUES('{w.pid}',200,'API latency'),
            ('{w.pid}',201,'family processing');
        INSERT INTO benchmark_runs(benchmark_id,feature_id,body,role,added_by,measured_at)
        SELECT b.id,'{feature}',format(E'# %s\\n\\n## Result\\n%s ms, run %s\\n',
                CASE b.number WHEN 200 THEN 'API latency' WHEN 201 THEN 'Family processing time'
                    ELSE 'Case '||b.number END,k*10,CASE k WHEN 1 THEN 'latest' ELSE 'earlier' END),
            'DEV','test',now()-make_interval(mins=>k*100+b.number)
        FROM benchmarks b CROSS JOIN generate_series(1,9) k WHERE b.number>=100;""")
    calls = [{"kind": "benchmark", "query": "API"}, {"kind": "benchmark", "query": "family processing time"},
             {"kind": "benchmark", "query": "nothing like that"},
             {"kind": "benchmarks", "number": "x", "page": "y", "surprise": 1}, {"kind": "benchmark"},
             {"kind": "benchmark", "number": 200}, {"query": "family processing"},
             {"kind": "benchmark", "number": 9999, "page": 99}]
    _, said = w.measure(role="PLN", call=[["project_records", c] for c in calls])
    assert all(ok for ok, _, _ in said["results"]), said["results"]
    api, family, nothing, odd, bare, one, everywhere, missing = (text for _, text, _ in said["results"])
    for text, name, result in ((api, "API latency", "10 ms, run latest"),
                               (family, "family processing", "10 ms, run latest")):
        assert f" · {name} · " in text and result in text and "earlier" not in text, text
        assert f"Feature #{w.number('Speed')}" in text and "Case 1" not in text, text
    for text in (nothing, odd, bare, missing):
        assert "All current benchmarks (" in text and "API latency / Result" in text and "run earlier" not in text, text
    assert nothing.startswith("Project records") and "Nothing matches." in nothing, nothing
    assert "Earlier runs (8)" in one and "run earlier" in one, one
    assert "Benchmarks (1 of 1)" in everywhere and "Benchmark #201 · family processing" in everywhere, everywhere
    slowest = max(ms for _, _, ms in said["results"])
    assert slowest < 1500, [ms for _, _, ms in said["results"]]
    print(f"✓ One lookup gives the latest result among 50 names and 450 runs (slowest {slowest} ms); "
          "no match or odd arguments give the short list", flush=True)


def imported(w, h, fresh):
    """Results measured before, from a folder of the same layout."""
    sql = w.sql
    old = Path(os.environ["HOME"]) / "old-results"
    totals, report = w.number("Totals"), w.number("Old report")
    day = 24 * 3600
    now = h.time.time()

    def put(path, text, age):
        (old / path).parent.mkdir(parents=True, exist_ok=True)
        (old / path).write_text(text)
        os.utime(old / path, (now - age * day, now - age * day))

    put(f"feature-{totals}/search.md", "# Search\n900 ms, a year ago\n", 365)
    pages = w.number("Printing")
    put(f"feature-{pages}/report-pages.md", "# Report pages\n12\n", 90)
    put(f"feature-{report}/dropped.md", "# Dropped\n1\n", 1)
    put("loose.md", "# Loose\n", 1)
    put("feature-999/nowhere.md", "# Nowhere\n", 1)
    put(f"feature-{totals}/leak.md", f"token {SECRET}\n", 1)
    put(f"feature-{totals}/picture.png", "png", 1)
    put("README.md", "About these.\n", 1)

    def cli(*args, ok=True):
        out = subprocess.run(["scripts/subfloor", "cli", "benchmarks", *args], env=h.env,
                             capture_output=True, text=True, timeout=120)
        assert (out.returncode == 0) == ok and SECRET not in out.stdout + out.stderr, out
        return out.stdout

    state = lambda: (sql("SELECT coalesce(string_agg(feature_id||' '||started_at,',' ORDER BY feature_id),'')"
                         " FROM evidence_countdowns"), w.benchmarks()["search"])
    before = state()
    first = cli("import", w.pid, str(old))
    lines = {line.split()[1].rstrip(":"): line.split()[0] for line in first.splitlines()[:-1]}
    assert f"feature {report} was dropped" in first and "dropped" not in w.benchmarks(), first
    assert lines == {f"feature-{totals}/search.md": "older", f"feature-{pages}/report-pages.md": "added",
                     f"feature-{report}/dropped.md": "refused",
                     "loose.md": "refused", "feature-999/nowhere.md": "refused",
                     f"feature-{totals}/leak.md": "refused", f"feature-{totals}/picture.png": "refused"}, first
    got = w.benchmarks()["report-pages"]
    assert got["on"] == h.time.strftime("%Y-%m-%d", h.time.gmtime(now - 90 * day)), got
    assert (got["role"], got["by"], got["commit"]) == ("import", "local", None), got
    assert state() == before, "An older result replaces nothing and no countdown moves"
    count = sql("SELECT count(*) FROM benchmark_runs")
    again = cli("import", w.pid, str(old))
    assert "added" not in again and f"there    feature-{pages}/report-pages.md" in again, again
    assert sql("SELECT count(*) FROM benchmark_runs") == count
    w.api(f"{w.url}/benchmarks", {"files": []}, remote=h.USER, status=403)
    print("✓ A folder of earlier results comes in dated by its files, once, never over a newer one, "
          "and none for dropped work", flush=True)
