"""Evidence of a feature on integration.py's disposable server: what is deleted
and what is not. The clock moves in the database; nothing waits for days."""
import hashlib
import json
import os
import subprocess
import uuid
from pathlib import Path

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
        until = self.h.time.monotonic() + 45
        while self.sql("SELECT count(*) FROM outputs WHERE kept_at IS NULL AND expires_at<=now() "
                       "AND bytes IS NOT NULL") != "0":
            assert self.h.time.monotonic() < until, "Nothing was deleted"
            self.h.time.sleep(.5)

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
    assert mine["folder"] == f"~/Subfloor evidence/{project['name']}/{w.plan('Totals')['number']} Totals", mine
    theirs = w.view("Totals", remote=h.USER)
    assert theirs["files"] == [] and theirs["measurements"] == [] and "folder" not in theirs, theirs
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
    upgrade(w, h)
    for title in ("Totals", "Export", "Old report", "Imported"):
        w.held(title)
        assert w.countdown(title) == 0
    assert w.countdown("Rounding") == 1
    frozen = float(sql("SELECT extract(epoch FROM c.started_at-s.updated_at) FROM evidence_countdowns c "
                       "JOIN runs r ON r.feature_id=c.feature_id JOIN delivery_documents d ON d.run_id=r.id "
                       "JOIN documents s ON s.id=d.spec_id"))
    assert frozen == 0, frozen
    w.counting("Rounding", count=rounding)
    old = w.files("Printing")
    assert not any(f["evidence"] or f["held"] for f in old) and [round(f["days"]) for f in old] == [3, 7, 3, 7], old
    assert next(f for f in w.files() if f["name"] == "notes.md")["kept"]
    assert w.digests("Totals") == before
    print("✓ An upgrade holds the files of open features, counts a frozen one from its freeze and "
          "leaves shipped, kept and other files as they were", flush=True)

    # ---- Measurements: agents write and find them, people read them.
    number = w.plan("Totals")["number"]
    row = w.ask(f"RECORDS_MEASURE feature={number}", "Totals")
    assert row["answer"].endswith("Measured."), row["answer"]
    assert [(r["kind"], r["action"], r["title"]) for r in row["records"]] == [("measurement", "created", "Wrong sums")]
    assert row["records"][0]["id"] == w.cards["Totals"]
    got, = w.view("Totals")["measurements"]
    assert (got["title"], got["commit"], got["machine"], got["repeat"], got["measured_on"], got["via"]) == \
        ("Wrong sums", "0123abc", "the test server", "python3 -B calculator.py", "2026-01-02", "DEV"), got
    assert got["added_by"].startswith(h.OWNER), got
    assert w.view("Totals", remote=h.USER)["measurements"][0]["title"] == "Wrong sums"
    search = w.url + "/measurements?q="
    assert api(search + "0123ABC") == api(search + "wrong") == {"features": [w.cards["Totals"]]}
    assert api(search + "nothing-like-it") == {"features": []}
    w.held("Totals")
    print("✓ An agent records a feature's key numbers once; people read and search them at the spec", flush=True)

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

    # ---- The key numbers of earlier work come in from a file, also for shipped
    # ---- and retired features, without touching any countdown.
    state = lambda: sql("SELECT string_agg(id||' '||expires_at,',' ORDER BY id) FROM outputs"
                        " WHERE bytes IS NOT NULL")
    clocks = lambda: sql("SELECT coalesce(string_agg(feature_id||' '||started_at,',' ORDER BY feature_id),'')"
                         " FROM evidence_countdowns")
    before_import = state(), clocks()
    totals, report, imported = (w.plan(t)["number"] for t in ("Totals", "Old report", "Imported"))
    spec = int(sql("SELECT n.number FROM document_numbers n JOIN delivery_documents d ON d.spec_id=n.document_id"))
    good = {"feature": totals, "title": "Launch time", "body": "Cold start 4.1 s, then 1.3 s.",
            "commit": "89abcde", "machine": "the desk", "repeat": "start it twice", "measured": "2025-11-30",
            "source": "old evidence folder"}
    entries = [good,
               {"feature": report, "title": "Report pages", "body": "12 pages, now 3.", "measured": "2025-10-01"},
               {"feature": imported, "title": "Import time", "body": "40 s for 10,000 rows.", "measured": "2025-09-09"},
               {"feature": 9999, "title": "Nowhere", "body": "1", "measured": "2025-09-09"},
               {**good, "title": "Too long", "body": "x" * 4097},
               {**good, "title": "Undated", "measured": None},
               {**good, "title": "Ahead", "measured": "2999-01-01"},
               {**good, "title": "Leak", "body": f"token {SECRET}"},
               {**good, "title": "Picture", "media": "shot.png"},
               {"feature": w.plan("Rounding")["number"], "spec": spec, "title": "Sums", "body": "2 of 2 right.",
                "measured": "2025-12-01"}]
    path = home / "numbers.json"
    path.write_text(json.dumps(entries))

    def load():
        out = subprocess.run(["scripts/subfloor", "cli", "measurements", w.pid, str(path)], env=h.env,
                             capture_output=True, text=True, timeout=120)
        assert out.returncode != 0 and "run the file again" in out.stderr, out
        assert SECRET not in out.stdout + out.stderr
        return out.stdout

    first = load()
    lines = first.splitlines()
    assert [line.split(": ", 1)[1].split()[0] for line in lines[:-1]] == \
        ["added"] * 3 + ["refused."] * 6 + ["added"], first
    for line, reason in ((3, "No feature 9999"), (4, "4096"), (5, "measured"), (6, "future"),
                         (7, "secret"), (8, "Not a measurement")):
        assert reason in lines[line], (reason, lines[line])
    assert lines[-1] == "4 added, 0 already there, 6 refused.", first
    again = load()
    assert again.splitlines()[-1] == "0 added, 4 already there, 6 refused.", again
    assert sql("SELECT count(*) FROM measurements") == "5"
    assert (state(), clocks()) == before_import, "An import moves no date"
    added = next(m for m in w.view("Totals")["measurements"] if m["title"] == "Launch time")
    assert (added["measured_on"], added["via"], added["source"]) == ("2025-11-30", "import", "old evidence folder")
    assert added["added_at"][:10] != added["measured_on"], added
    assert w.view("Rounding")["measurements"][0]["spec"]["number"] == spec
    api(w.url + "/measurements", {"measurements": [good]}, remote=h.USER, status=403)
    assert api(search + "cold%20start", remote=h.USER) == {"features": [w.cards["Totals"]]}
    print("✓ A file of measurements goes in once, to shipped and retired features too; a refused entry says why "
          "and no countdown moves", flush=True)

    # ---- Move all puts them in the server owner's folder.
    export = w.view("Export")
    folder = home / export["folder"].removeprefix("~/")
    folder.mkdir(parents=True)
    (folder / "notes.md").write_text("mine, from before")
    want = w.digests("Export")
    moved = w.move("Export")
    assert not moved["failed"] and len(moved["moved"]) == 4 and moved["folder"] == export["folder"], moved
    assert (folder / "notes.md").read_text() == "mine, from before", "Nothing is overwritten"
    got = {p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in folder.iterdir() if p.name != "notes.md"}
    assert got == {("notes-2.md" if name == "notes.md" else name): digest for name, digest in want.items()}, got
    assert all((folder / name).stat().st_mode & 0o777 == 0o600 for name in got)
    for f in w.files("Export"):
        assert not f["there"] and f["moved"] == f"{export['folder']}/" + ("notes-2.md" if f["name"] == "notes.md"
                                                                       else f["name"]), f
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
    assert [m["title"] for m in w.view("Totals")["measurements"]] == ["Launch time", "Wrong sums"]
    assert api(search + "wrong%20sums") == {"features": [w.cards["Totals"]]}
    row = w.ask("RECORDS_FIND_NUMBERS")
    assert row["answer"].endswith("Found the numbers."), row["answer"]
    # Reopening brings nothing back and holds nothing that is gone.
    w.status("Totals", "next")
    assert not any(f["there"] or f["held"] for f in w.files("Totals"))
    print("✓ After seven days the media is deleted; the measurements stay, readable and searchable "
          "by a person and an agent", flush=True)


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
        DROP TABLE evidence_countdowns, measurements;
        DELETE FROM run_record_writes WHERE kind='measurement';
        ALTER TABLE run_record_writes DROP CONSTRAINT run_record_writes_kind_check,
            ADD CONSTRAINT run_record_writes_kind_check
            CHECK (kind IN ('flag','feature','document','decision','rule'));
    """ + earlier + "DELETE FROM _sqlx_migrations WHERE version=138; COMMIT;")
    h.launch()
    assert w.sql("SELECT count(*) FROM _sqlx_migrations WHERE version=138") == "1"
