"""A newer v1 export on a project already at work, on synthetic data only."""
import json
import os
from pathlib import Path
import re
import sqlite3
import subprocess

from legacy import upload
from legacy_export import fixture, invoke

ROOT = Path(__file__).resolve().parents[1]
NOTE = "Restore the bench snapshot before a run."
# Made up, and split so nothing here reads as a real key.
SECRET = "db_" + "password=" + "Sample" + "Value12345x"


def export(directory, name, *edits):
    """The fixture project's export after `edits` were made in v1."""
    directory.mkdir(exist_ok=True)
    backup, output = directory / f"{name}.db", directory / f"{name}.json"
    fixture(backup)
    with sqlite3.connect(backup) as db:
        for edit in edits:
            db.execute(*edit) if isinstance(edit, tuple) else db.executescript(edit)
    # A label or another backup name does not make it another project.
    result = invoke(backup, "--output", output, "--source-name", name)
    assert result.returncode == 0, result.stderr
    return output.read_bytes()


def check(host, root):
    call, sql = host.request, host.sql
    files = root.parent / "topup"
    first = export(files, "first")
    skills = ("INSERT INTO skills(skill_id,name,description,content,common) VALUES"
              "(3,'test_bench','Reset the bench.',?,0),(4,'review_change','Clashes.','Ours.',0),"
              "(5,'deploy','Has a secret.',?,0),(6,'long_one',NULL,?,0)",
              (NOTE, "Use " + SECRET, "Step.\n" * 3000))
    edits = [
        "UPDATE flags SET description='Repair the fixture index. Longer text from v1.' WHERE flag_id=1",
        "UPDATE flags SET description='Changed in v1 too.' WHERE flag_id=2",
        ("INSERT INTO flags(flag_id,display_name,description,priority,feature_id) VALUES(5,'Pasted log',?,'High',1)",
         ("log line\n" * 3000,)),
        """INSERT INTO shell_decisions(decision_id,decision,rationale,priority,parent_decision_id,feature_id) VALUES
            (5,'Keep the index on disk and compress it.','Smaller.','M',2,1),(6,'Name streams plainly.',NULL,'m',NULL,NULL);
           UPDATE shell_decisions SET decision='Use consistent labels everywhere.' WHERE decision_id=3;
           UPDATE documents SET body='# Keyboard workflow' || char(10) || char(10) || 'More.' WHERE document_id=5;
           UPDATE documents SET body='# Changed in v1' WHERE document_id=6;
           INSERT INTO projects(project_id,shortname,title,purpose) VALUES(4,'own','Our stream','From v1.');
           INSERT INTO roadmap(feature_id,title,roadmap_status,summary,project_id) VALUES(5,'Offline mode','next','New in v1.',4);
           INSERT INTO feature_blockers(feature_id,blocked_by) VALUES(5,1),(4,3);
           UPDATE spec_tasks SET status='done' WHERE task_id=4;
           INSERT INTO spec_tasks(task_id,feature_id,document_id,seq,title,status) VALUES(5,1,2,4,'Follow-up','pending')""",
        skills,
    ]
    newer = export(files, "newer", *edits)

    def project(name):
        return call("projects", {"path": str(root.parent / name), "create": True})["id"]

    def bring(pid, content, status=200):
        base = f"projects/{pid}/legacy/"
        token = upload(host, base + "preview", content)["token"]
        return upload(host, base + "import", content, status, token)

    def outcome(report):
        found = {}
        for item in report["items"]:
            if item.get("outcome"):
                found.setdefault(item["outcome"], set()).add((item["kind"], item["source_id"]))
        return found

    # ---- An import from before digests, with 0103 run on it
    pid = project("topped")
    url, base = f"projects/{pid}", f"projects/{pid}/legacy/"
    receipt = bring(pid, first)
    at = {(i["kind"], i["source_id"]): i["id"] for i in receipt["items"]}
    priority = lambda n: sql(f"SELECT priority FROM flags WHERE id='{at['flag', n]}'")
    assert (priority(1), priority(2)) == ("high", "low"), "a new import sets the priority itself"
    sql(f"UPDATE flags SET priority='medium' WHERE project_id='{pid}'")
    sql(f"UPDATE legacy_items SET digest=NULL WHERE import_id='{receipt['id']}'")
    migration = Path("migrations/0103_v1_top_up.sql").read_text()
    # The server's connections run in UTC, which the stamp's JSON depends on.
    restore = "SET TimeZone='UTC'; " + migration[migration.index("UPDATE flags"):]
    sql(restore)
    assert (priority(1), priority(2)) == ("medium", "medium"), "an import that matches its stamp is left alone"

    def state():
        return {d["id"]: d for d in call("state?project=" + pid)["decisions"]}

    def flag(n):
        return next(f for f in call(url + "/plan")["flags"] if f["id"] == at["flag", n])

    def doc(n, kind="document"):
        return call(url + "/docs/" + at[kind, n])

    call(f"decisions/{at['decision', 2]}/accept", {})
    sql(f"UPDATE decisions SET status='obsolete' WHERE id='{at['decision', 3]}'")
    sql(restore)
    assert (priority(1), priority(2)) == ("high", "low")
    touched = flag(2)
    call(url + "/flags", {**touched, "body": "Edited here.", "priority": "medium"})
    sql(restore)
    assert priority(2) == "medium", "a flag someone changed keeps their priority"
    call(url + "/docs", {**doc(6), "body": "# Edited here"})
    checklist = doc(1, "task")
    call(url + "/docs", {**checklist, "body": checklist["body"].replace("- [ ] Index", "- [x] Index")})
    # The project is at work, shared, and has records of its own.
    call(url + "/streams", {"name": "Our stream", "purpose": "Ours"})
    own = call(url + "/docs", {"title": "Our notes", "body": "Ours", "kind": "doc"})["id"]
    sql(f"INSERT INTO conversations(project_id,owner_login,title,role) VALUES('{pid}','local','Build it','DEV')")
    call(url + "/members", {"login": host.USER, "role": "admin"})
    invitation = call("state", remote=host.USER)["invitations"][0]
    call("invitations/" + invitation["id"], {"action": "join"}, remote=host.USER)
    call(base + "preview", {}, remote=host.USER, status=403)
    before = sql(f"SELECT md5(string_agg(t::text,'' ORDER BY t.id)) FROM flags t WHERE project_id='{pid}'")

    # ---- Preview: counts, and nothing saved
    foreign = export(files, "first-other",
                     "UPDATE roadmap SET title='Other ' || feature_id",
                     "UPDATE documents SET title='Other ' || document_id",
                     "UPDATE flags SET created_date='2024-02-02'",
                     "UPDATE projects SET title='Other ' || project_id",
                     "UPDATE spec_tasks SET title='Other ' || task_id",
                     "UPDATE shell_decisions SET decision='Other ' || decision_id")
    assert "another v1 project" in upload(host, base + "preview", foreign, 409)["error"]
    upload(host, base + "preview?activate=true", newer, 400)
    preview = upload(host, base + "preview", newer)
    changes = outcome(preview)
    assert changes == {
        "new": {("decision", 5), ("decision", 6), ("flag", 5), ("stream", 4), ("feature", 5), ("task", 5),
                ("skill", 3), ("skill", 4), ("skill", 6)},
        "updated": {("flag", 1), ("document", 5), ("feature", 4)},
        "kept": {("flag", 2), ("document", 6), ("decision", 2), ("decision", 3), ("task", 4)},
    }, changes
    counts = {k: v for k, v in preview["topup"].items() if k not in ("undo", "at")}
    assert counts == {"new": 9, "updated": 3, "kept": 5, "unchanged": 92 - 8, "missing": 0}, counts
    assert len(preview["items"]) == 17 and all(i["id"] is None for i in preview["items"])
    assert preview["flagged"] == ["skill 5 body: password or token assignment"]
    assert preview["flagged_skills"] == [{"source_id": 5, "title": "deploy", "kinds": ["password or token assignment"]}]
    assert "SampleValue" not in json.dumps(preview)
    assert before == sql(f"SELECT md5(string_agg(t::text,'' ORDER BY t.id)) FROM flags t WHERE project_id='{pid}'")
    assert sql(f"SELECT count(*) FROM project_skills WHERE project_id='{pid}'") == "0"

    # ---- The owner's CLI: a preview by default, then the previewed token
    path = files / "newer.json"

    def cli(*args, code=0):
        done = subprocess.run(["scripts/subfloor", "cli", "import-v1", pid, *map(str, args)],
                              env=host.env, capture_output=True, text=True, timeout=60)
        assert done.returncode == code, (done.stdout, done.stderr)
        for text in ("Longer text", "log line", "Offline", "compress", NOTE, "SampleValue", "test_bench"):
            assert text not in done.stdout + done.stderr, text
        return done.stdout + done.stderr

    shown = cli(path)
    assert "Preview of newer v1 records: 9 new, 3 updated, 5 kept as they are in Next, 84 unchanged." in shown, shown
    assert "New: 2 decisions (v1 #5, #6)" in shown and "Changed in both, kept: 1 flag (v1 #2)" in shown, shown
    assert "1 skill left out" in shown and "skill 5 body: password or token assignment" in shown
    token = re.search(r"--confirm ([0-9a-f]{64})", shown).group(1)
    assert "changed. Preview again" in cli(path, "--confirm", "0" * 64, code=1)
    assert "changed. Preview again" in cli(files / "first-other.json", "--confirm", token, code=1)
    # Without the owner's token, as in an agent's shell, there is no way in.
    masked = files / "masked"
    masked.mkdir(mode=0o700)
    refused = subprocess.run([host.env.get("SF_CLI", "target/debug/sf"), "import-v1", pid, str(path)], capture_output=True, text=True,
                             env={**os.environ, "SF_PORT": str(host.port), "SF_STATE": str(masked)}, timeout=60)
    assert refused.returncode == 1 and "403" in refused.stderr, refused.stderr
    # Work goes on between the two steps. What changed meanwhile is kept.
    call(url + "/docs", {**doc(5), "body": "# Edited just now"})
    done = cli(path, "--confirm", token)
    assert "Newer v1 records are in: 9 new, 2 updated, 6 kept" in done and "Undo is no longer available" in done, done

    # ---- What is there now
    saved = call(base + "report")["receipt"]
    now = {(i["kind"], i["source_id"]): i for i in saved["items"]}
    assert all(now[key]["id"] == at[key] for key in at), "every earlier record keeps its place"
    assert flag(1)["body"].endswith("Longer text from v1.") and flag(1)["priority"] == "high" and flag(1)["revision"] == 2
    assert flag(2)["body"] == "Edited here." and doc(5)["body"] == "# Edited just now" and doc(6)["body"] == "# Edited here"
    decisions = state()
    assert decisions[at["decision", 2]]["status"] == "active"
    assert at["decision", 3] not in decisions
    assert sql(f"SELECT status FROM decisions WHERE id='{at['decision', 3]}'") == "obsolete"
    newest = decisions[now["decision", 5]["id"]]
    assert newest["status"] == decisions[now["decision", 6]["id"]]["status"] == "proposed" and newest["imported"]
    assert newest["supersedes"] == at["decision", 2]
    plan = call(url + "/plan")
    assert sorted(s["name"] for s in plan["streams"]) == ["Archived experiments", "Interface", "Our stream", "Our stream (v1 #4)"]
    features = {f["id"]: f for f in plan["features"]}
    assert features[now["feature", 5]["id"]]["blockers"] == [at["feature", 1]]
    assert features[at["feature", 4]]["blockers"] == [at["feature", 3]]
    assert len([d for d in plan["docs"] if d["title"] == "V1 flag #5 · Pasted log"]) == 1
    tasks = doc(1, "task")["body"]
    assert "- [x] Index implementation" in tasks and tasks.count("Follow-up · pending (v1 task #5") == 1
    assert "Verification · pending" in tasks and "Verification · done" not in tasks
    assert call(url + "/docs/" + own)["body"] == "Ours"
    skills = {s["name"]: s for s in call(url + "/skills")["skills"] if not s["builtin"]}
    assert set(skills) == {"test-bench", "review-change-v1-4", "long-one"} and not any(s["enabled"] for s in skills.values())
    assert skills["test-bench"]["body"] == NOTE and skills["long-one"]["description"] == "From v1"
    assert len(skills["long-one"]["body"].encode()) <= 8192 and "V1 skill #6 · long_one" in skills["long-one"]["body"]
    call(f"decisions/{newest['id']}/accept", {})
    assert at["decision", 2] not in state()
    linked = next(f for f in call(url + "/plan")["features"] if f["id"] == at["feature", 1])
    assert linked["decisions"] == [newest["id"]]
    print("✓ Top-up at work: new, updated and kept records, edits between the steps, checklist, replacement ruling, CLI, secret left out", flush=True)

    # ---- The same file again, and the same records in another file
    counted = lambda: [sql(f"SELECT count(*)||':'||coalesce(md5(string_agg(t::text,'' ORDER BY t::text)),'') FROM {table} t WHERE project_id='{pid}'")
                       for table in ("streams", "features", "documents", "decisions", "flags", "project_skills", "legacy_imports")]
    before = counted()
    again = upload(host, base + "preview", newer)
    assert again["state"] == "imported" and again["id"] == receipt["id"]
    assert upload(host, base + "import", newer, token=token)["id"] == receipt["id"]
    upload(host, base + "import", newer, 409, "0" * 64)
    same = upload(host, base + "preview", newer + b" ")
    assert same["topup"]["new"] == same["topup"]["updated"] == same["topup"]["kept"] == 0 and not same["items"]
    assert counted() == before

    # ---- A third export: digests now tell v1's changes from edits here
    call(url + "/skills", {**{k: skills["test-bench"][k] for k in ("id", "revision", "name", "description", "body", "trigger", "users")}, "enabled": True})
    third = export(files, "third", *edits,
                   "UPDATE flags SET description='Third text.' WHERE flag_id IN (1,2)",
                   ("UPDATE flags SET description=? WHERE flag_id=5", ("log line\n" * 3000 + "The end.",)),
                   "UPDATE skills SET content='Shorter.' WHERE skill_id IN (3,4)",
                   "UPDATE skills SET content='Ask for the key.' WHERE skill_id=5",
                   "UPDATE documents SET title='Search plan' WHERE document_id=2",
                   "UPDATE shell_decisions SET is_deleted=1 WHERE decision_id=6")
    changes = outcome(bring(pid, third))
    assert changes == {"new": {("skill", 5)}, "updated": {("flag", 1), ("flag", 5), ("skill", 4), ("document", 2)},
                       "kept": {("flag", 2), ("skill", 3)}}, changes
    assert call(base + "report")["receipt"]["topup"]["missing"] == 1
    assert now["decision", 6]["id"] in state(), "a record v1 deleted stays"
    logs = [d for d in call(url + "/plan")["docs"] if d["title"] == "V1 flag #5 · Pasted log"]
    assert len(logs) == 1 and logs[0]["revision"] == 2 and "The end." in call(url + "/docs/" + logs[0]["id"])["body"]
    assert sql(f"SELECT count(*) FROM document_revisions WHERE document_id='{logs[0]['id']}'") == "1"
    skills = {s["name"]: s for s in call(url + "/skills")["skills"] if not s["builtin"]}
    assert skills["test-bench"]["enabled"] and skills["test-bench"]["body"] == NOTE
    assert skills["review-change-v1-4"]["body"] == "Shorter." and not skills["deploy"]["enabled"]
    print("✓ Repeated files change nothing; a later export updates only what nobody touched and deletes nothing", flush=True)

    # ---- An untouched project: undo takes the top-up along
    pid = project("pristine")
    base = f"projects/{pid}/legacy/"
    bring(pid, first)
    preview = upload(host, base + "preview", newer)
    assert preview["topup"]["undo"] and preview["topup"]["kept"] == 0 and preview["topup"]["updated"] == 8, preview["topup"]
    receipt = upload(host, base + "import", newer, token=preview["token"])
    assert receipt["can_undo"] and call(base + "report")["receipt"] == receipt
    whole = call(f"projects/{pid}/docs/" + next(i["id"] for i in receipt["items"] if i["kind"] == "task"))["body"]
    fresh = project("fresh-newer")
    copy = bring(fresh, newer)
    assert whole == call(f"projects/{fresh}/docs/" + next(i["id"] for i in copy["items"] if i["kind"] == "task"))["body"]
    assert copy["counts"]["skills"] == 3 and copy["can_undo"]
    # An import from before skills had roles: the column arrives after it.
    sql("ALTER TABLE project_skills DROP COLUMN roles")
    sql((ROOT / "migrations/0104_skill_roles.sql").read_text())
    for target in (pid, fresh):
        receipt = call(f"projects/{target}/legacy/report")["receipt"]
        assert call(f"projects/{target}/legacy/undo", {"id": receipt["id"]})["state"] == "undone"
        assert not any(call(f"projects/{target}/plan").values())
        assert sql(f"SELECT count(*) FROM project_skills WHERE project_id='{target}'") == "0"
    assert bring(pid, first)["state"] == "imported"
    print("✓ Undo of an untouched import removes its top-up and skills too", flush=True)
