#!/usr/bin/env python3
"""Synthetic v1 backup/export fixture. No original runtime or data required."""

import hashlib
import os
import json
from pathlib import Path
import sqlite3
import stat
import subprocess
import tempfile
import unittest


EXPORT = Path(__file__).resolve().parents[1] / "scripts" / "subfloor-v1-export"

# Selected core tables from the publicly tracked 43a9c9f3 legacy schema,
# including migrations 0018, 0047, 0064, 0210 and 0268. Runtime tables below
# contain deliberately synthetic sentinels. This fixture is self-contained.
SCHEMA = """
CREATE TABLE schema_migrations(filename TEXT PRIMARY KEY, applied_at TEXT NOT NULL DEFAULT '2025-01-01');
CREATE TABLE projects(project_id INTEGER PRIMARY KEY, shortname TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL, purpose TEXT, standing TEXT, status TEXT NOT NULL DEFAULT 'active',
    is_deleted INTEGER NOT NULL DEFAULT 0, created_at TEXT NOT NULL DEFAULT '2025-01-01');
CREATE TABLE roadmap(feature_id INTEGER PRIMARY KEY, title TEXT NOT NULL, roadmap_status TEXT NOT NULL,
    sort_order INTEGER NOT NULL DEFAULT 0, owning_shell INTEGER, summary TEXT,
    created_at TEXT NOT NULL DEFAULT '2025-01-01', updated_at TEXT NOT NULL DEFAULT '2025-01-01', project_id INTEGER);
CREATE TABLE feature_blockers(feature_id INTEGER NOT NULL, blocked_by INTEGER NOT NULL,
    created_at TEXT NOT NULL DEFAULT '2025-01-01', PRIMARY KEY(feature_id,blocked_by));
CREATE TABLE documents(document_id INTEGER PRIMARY KEY, feature_id INTEGER, kind TEXT NOT NULL DEFAULT 'spec',
    seq INTEGER NOT NULL DEFAULT 1, title TEXT, frozen INTEGER NOT NULL DEFAULT 0, frozen_date TEXT,
    body TEXT, render_path TEXT, created_at TEXT NOT NULL DEFAULT '2025-01-01', updated_at TEXT NOT NULL DEFAULT '2025-01-01',
    retired INTEGER NOT NULL DEFAULT 0, retired_date TEXT, superseded_by INTEGER,
    UNIQUE(feature_id,kind,seq));
CREATE TABLE shell_decisions(decision_id INTEGER PRIMARY KEY, shell_id INTEGER NOT NULL DEFAULT 1,
    decision_date DATE NOT NULL DEFAULT '2025-01-01', priority TEXT NOT NULL DEFAULT 'M',
    decision TEXT NOT NULL, rationale TEXT, parent_decision_id INTEGER, is_deleted INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT '2025-01-01', feature_id INTEGER, document_id INTEGER);
CREATE TABLE flags(flag_id INTEGER PRIMARY KEY, display_name TEXT, priority TEXT NOT NULL DEFAULT 'Medium',
    description TEXT, created_date DATE NOT NULL DEFAULT '2025-01-01', resolved_date DATE, resolved INTEGER NOT NULL DEFAULT 0,
    shell_id INTEGER, feature_id INTEGER, resolution_notes TEXT, parent_flag_id INTEGER, is_deleted INTEGER NOT NULL DEFAULT 0,
    source_kind TEXT, source_key TEXT, source_generation INTEGER, evidence_digest TEXT,
    management_state TEXT NOT NULL DEFAULT 'human', severity TEXT NOT NULL DEFAULT 'tracker',
    blocking_scope TEXT NOT NULL DEFAULT 'feature', blocks_runtime INTEGER NOT NULL DEFAULT 1, source_payload TEXT);
CREATE TABLE spec_tasks(task_id INTEGER PRIMARY KEY, feature_id INTEGER NOT NULL, document_id INTEGER NOT NULL,
    seq INTEGER NOT NULL, title TEXT NOT NULL, description TEXT, status TEXT NOT NULL DEFAULT 'pending', completed_date DATE,
    resolution_notes TEXT, shell_id INTEGER, created_date DATE NOT NULL DEFAULT '2025-01-01', UNIQUE(document_id,seq));
CREATE TABLE skills(skill_id INTEGER PRIMARY KEY,name TEXT NOT NULL UNIQUE,description TEXT,category TEXT,
    content TEXT,command TEXT,common INTEGER NOT NULL DEFAULT 1,is_deleted INTEGER NOT NULL DEFAULT 0);
CREATE TABLE users(user_id INTEGER PRIMARY KEY,username TEXT,password_hash TEXT);
CREATE TABLE shells(shell_id INTEGER PRIMARY KEY,shortname TEXT,system_prompt TEXT);
CREATE TABLE conversations(conversation_id TEXT PRIMARY KEY,harness_session_ref TEXT);
CREATE TABLE shell_messages(message_id INTEGER PRIMARY KEY,body TEXT);
"""

MIGRATIONS = (
    "0012_spec_tasks.sql", "0017_feature_blockers.sql", "0018_roadmap_project.sql",
    "0047_decisions_feature_link.sql", "0064_spec_tasks_cancelled.sql",
    "0210_runtime_advisory_flags.sql", "0268_document_retirement.sql",
    "0280_remove_sprint_followups.sql",
)


def fixture(path):
    """Create a standalone synthetic backup with 77 documents and linked history."""
    with sqlite3.connect(path) as con:
        con.executescript(SCHEMA)
        con.executemany("INSERT INTO schema_migrations(filename) VALUES(?)", ((name,) for name in MIGRATIONS))
        con.executescript("""
            INSERT INTO projects(project_id,shortname,title,purpose,standing,status,is_deleted) VALUES
                (1,'ui','Interface','Make the interface easier to use','Review the legacy keyboard conventions.','active',0),
                (2,'old','Archived experiments','Historical work','Consult before reviving.','inactive',0),
                (3,'gone','Deleted project','EXCLUDED_DELETED_STREAM',NULL,'inactive',1);
            INSERT INTO roadmap(feature_id,title,roadmap_status,sort_order,summary,project_id,owning_shell) VALUES
                (1,'Search and navigation','in_progress',1,'Find and reopen saved records.',1,1),
                (2,'Keyboard shortcuts','next',2,'Add a keyboard workflow.',1,1),
                (3,'Saved views','shipped',3,'Completed earlier.',2,1),
                (4,'Old sidebar','retired',4,'Replaced by navigation.',3,1);
            INSERT INTO feature_blockers(feature_id,blocked_by) VALUES(2,1),(3,2);
            INSERT INTO shell_decisions(decision_id,decision,rationale,priority,parent_decision_id,feature_id,document_id,is_deleted) VALUES
                (1,'Keep the search index in memory.','Early prototype.','M',NULL,1,1,0),
                (2,'Persist the search index.','It survives a restart.','M',1,1,2,0),
                (3,'Use consistent labeling.','Avoid ambiguity.','m',NULL,2,5,0),
                (4,'EXCLUDED_DELETED_DECISION',NULL,'M',NULL,NULL,NULL,1);
            INSERT INTO flags(flag_id,display_name,description,priority,feature_id,resolved,resolved_date,resolution_notes,parent_flag_id,is_deleted) VALUES
                (1,'Index repair','Repair the fixture index after an interrupted write.','High',1,0,NULL,NULL,NULL,0),
                (2,'Validate search results','Test cases are checked.','Low',1,1,'2025-01-03','Completed with a synthetic check.',1,0),
                (3,'EXCLUDED_SYSTEM_FLAG','EXCLUDED_RUNTIME_ADVISORY','Medium',NULL,0,NULL,NULL,NULL,0),
                (4,'EXCLUDED_DELETED_FLAG','EXCLUDED_DELETED_FLAG_BODY','Medium',NULL,0,NULL,NULL,NULL,1);
            UPDATE flags SET management_state='system',severity='advisory',blocking_scope='none',blocks_runtime=0,
                source_kind='synthetic',source_key='EXCLUDED_RUNTIME_SOURCE',source_generation=1,
                evidence_digest='EXCLUDED_EVIDENCE',source_payload='EXCLUDED_RUNTIME_PAYLOAD' WHERE flag_id=3;
            INSERT INTO spec_tasks(task_id,feature_id,document_id,seq,title,description,status,completed_date,resolution_notes) VALUES
                (1,1,2,0,'Preparation','Read the draft.','done','2025-01-04','Ready.'),
                (2,1,2,1,'Index implementation','Build a local index.','in_progress',NULL,NULL),
                (3,1,2,2,'Old prototype','Delete the temporary prototype.','cancelled','2025-01-04','Re-scoped.'),
                (4,1,2,3,'Verification','Check search and restart.','pending',NULL,NULL);
            INSERT INTO skills(skill_id,name,content,command,common) VALUES
                (1,'engine-skill','EXCLUDED_ENGINE_SKILL','EXCLUDED_CMD',1),
                (2,'fork-procedure','EXCLUDED_CUSTOM_SKILL','EXCLUDED_LOCAL_COMMAND',0);
            INSERT INTO users VALUES(1,'EXCLUDED_USERNAME','EXCLUDED_HASH');
            INSERT INTO shells VALUES(1,'EXCLUDED_SHELL_NAME','EXCLUDED_SYSTEM_PROMPT');
            INSERT INTO conversations VALUES('EXCLUDED_SESSION','EXCLUDED_SESSION_REF');
            INSERT INTO shell_messages VALUES(1,'EXCLUDED_MESSAGE');
        """)
        # Distinct draft and frozen versions; all bodies are DB-canonical.
        con.executemany("""
            INSERT INTO documents(document_id,feature_id,kind,seq,title,body,render_path,frozen,frozen_date,retired,retired_date,superseded_by)
            VALUES(?,?,?,?,?,?,?,?,?,?,?,?)
        """, [
            (1, 1, "spec", 1, "Search prototype", "# Prototype\n\nOriginal frozen specification.\n", "EXCLUDED_RENDER_PATH", 1, "2025-01-01", 1, "2025-01-02", 2),
            (2, 1, "spec", 2, "Search draft", "# Search\n\nA DB-only Markdown draft.\n\n- Re-open saved records\n- Keep Unicode café intact\n", None, 0, None, 0, None, None),
            (3, 4, "doc", 1, "Old sidebar doc", "# Removed design\n", None, 0, None, 1, "2025-01-02", None),
            (4, 3, "doc", 1, "Saved views reference", "# Historical reference\n", None, 1, "2025-01-01", 0, None, None),
            (5, 2, "spec", 1, "Shortcuts", "# Keyboard workflow\n", None, 0, None, 0, None, None),
            *[(ident, None, "doc", 1, f"Reference {ident}", f"# Reference {ident}\n\nCanonical Markdown for synthetic project.\n", None, 0, None, 0, None, None) for ident in range(6, 77)],
            (77, None, "doc", 1, None, None, None, 0, None, 0, None, None),
        ])


def scaled_fixture(path, decisions=340, lists=135, flags=200):
    """The base backup plus a pile like a long-lived v1 project: hundreds of
    one-at-a-time decisions, task checklists that bury the documents, many flags."""
    fixture(path)
    with sqlite3.connect(path) as con:
        con.executemany(
            "INSERT INTO shell_decisions(decision_id,decision,rationale,priority,feature_id) VALUES(?,?,?,'M',?)",
            [(n, f"Bulk ruling {n}: keep module {n} small.", f"Reason {n}.", 1 + n % 2)
             for n in range(5, 5 + decisions)])
        con.executemany(
            "INSERT INTO documents(document_id,feature_id,kind,seq,title,body) VALUES(?,?,'doc',?,?,?)",
            [(100 + n, 1, 10 + n, f"Plan {n}", f"# Plan {n}\n") for n in range(lists)])
        con.executemany(
            "INSERT INTO spec_tasks(task_id,feature_id,document_id,seq,title,description,status) VALUES(?,?,?,1,?,?,?)",
            [(100 + n, 1, 100 + n, f"Task {n}", "Do it.", "pending" if n % 3 else "done") for n in range(lists)])
        con.executemany(
            "INSERT INTO flags(flag_id,display_name,description,priority,feature_id,resolved,resolved_date) VALUES(?,?,?,?,?,?,?)",
            [(10 + n, f"Bulk flag {n}", "Check it.", "Low", 1, n % 3 != 0, "2025-01-05" if n % 3 else None)
             for n in range(flags)])


def invoke(backup, *args):
    return subprocess.run([str(EXPORT), str(backup), *map(str, args)], capture_output=True, text=True, timeout=30)


def export_fixture(directory):
    """Create a synthetic backup + real exported knowledge file; return payload."""
    directory = Path(directory)
    directory.mkdir(parents=True, exist_ok=True)
    backup = directory / "legacy-backup.db"
    output = directory / "knowledge.json"
    fixture(backup)
    before = backup.read_bytes()
    result = invoke(backup, "--source-name", "Legacy interface project", "--output", output)
    assert result.returncode == 0, result.stderr
    assert backup.read_bytes() == before
    return json.loads(output.read_bytes())


class ExportTest(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.backup = self.root / "backup.db"
        self.output = self.root / "knowledge.json"
        fixture(self.backup)

    def mutate(self, statement, params=()):
        with sqlite3.connect(self.backup) as con:
            con.execute(statement, params)

    def export(self, *args):
        return invoke(self.backup, "--output", self.output, *args)

    def reject(self, expected=None):
        before = self.backup.read_bytes()
        result = self.export()
        self.assertNotEqual(result.returncode, 0, result.stdout)
        self.assertFalse(self.output.exists())
        self.assertEqual(self.backup.read_bytes(), before)
        self.assertNotIn(str(self.root), result.stderr)
        if expected:
            self.assertIn(expected, result.stderr)

    def test_complete_export_and_no_overwrite(self):
        before = self.backup.read_bytes()
        summary = invoke(self.backup)
        self.assertEqual(summary.returncode, 0, summary.stderr)
        self.assertFalse(self.output.exists())
        self.assertIn("documents: 77", summary.stdout)
        self.assertNotIn("Canonical Markdown", summary.stdout)
        result = self.export("--source-name", "Legacy project")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(self.backup.read_bytes(), before)
        self.assertEqual(stat.S_IMODE(self.output.stat().st_mode), 0o600)
        raw = self.output.read_bytes()
        payload = json.loads(raw)
        self.assertEqual(payload["format"], "subfloor-v1-knowledge")
        self.assertEqual(payload["source"], {"name": "Legacy project", "sha256": hashlib.sha256(before).hexdigest()})
        self.assertEqual(len(payload["documents"]), 77)
        self.assertEqual(payload["documents"][0]["superseded_by"], 2)
        self.assertTrue(payload["documents"][0]["frozen"])
        self.assertTrue(payload["documents"][3]["frozen"])
        self.assertEqual(payload["documents"][1]["body"], "# Search\n\nA DB-only Markdown draft.\n\n- Re-open saved records\n- Keep Unicode café intact\n")
        self.assertEqual(payload["documents"][-1]["body"], "")
        self.assertEqual(payload["documents"][-1]["title"], "Legacy document #77")
        self.assertEqual(payload["streams"][1]["status"], "inactive")
        self.assertEqual(payload["features"][3]["stream_id"], None)
        self.assertEqual(payload["blockers"], [{"feature_id": 2, "blocker_id": 1}, {"feature_id": 3, "blocker_id": 2}])
        self.assertEqual(payload["decisions"][1]["supersedes"], 1)
        self.assertEqual(payload["decisions"][1]["document_id"], 2)
        self.assertEqual(payload["flags"][1]["parent_id"], 1)
        self.assertTrue(payload["flags"][1]["resolved"])
        self.assertEqual([task["status"] for task in payload["tasks"]], ["done", "in_progress", "cancelled", "pending"])
        self.assertEqual(payload["skipped"], {"deleted_streams": 1, "deleted_decisions": 1, "deleted_flags": 1,
            "system_flags": 1, "skills": 2, "links_to_deleted_streams": 1,
            "links_to_deleted_decisions": 0, "links_to_excluded_flags": 0})
        self.assertNotIn(b"EXCLUDED_", raw)
        self.assertNotIn(str(self.root).encode(), raw)
        retry = self.export()
        self.assertNotEqual(retry.returncode, 0)
        self.assertEqual(self.output.read_bytes(), raw)
        self.assertEqual(self.backup.read_bytes(), before)
        self.assertFalse(list(self.root.glob(".subfloor-v1-export-*")))

    def test_no_read_from_sidecars_or_symlinks(self):
        for suffix in ("-wal", "-journal"):
            sidecar = Path(str(self.backup) + suffix)
            sidecar.write_bytes(b"pending pages")
            self.reject("sidecar has data")
            sidecar.unlink()
            sidecar.symlink_to(self.backup)
            self.reject("sidecar has data")
            sidecar.unlink()
        alias = self.root / "alias.db"
        alias.symlink_to(self.backup)
        self.assertNotEqual(invoke(alias, "--output", self.output).returncode, 0)
        self.assertFalse(self.output.exists())
        alias.unlink()
        os.link(self.backup, alias)
        self.assertNotEqual(invoke(alias, "--output", self.output).returncode, 0)
        self.assertFalse(self.output.exists())
        alias.unlink()
        self.output.symlink_to(self.backup)
        before = self.backup.read_bytes()
        self.assertNotEqual(self.export().returncode, 0)
        self.assertEqual(self.backup.read_bytes(), before)

    def test_completed_sqlite_backup_from_wal_source(self):
        # sqlite3.Connection.backup() retains a WAL header on its standalone
        # destination. This is valid when the copied backup has no sidecars.
        copied = self.root / "completed.db"
        with sqlite3.connect(self.backup) as source, sqlite3.connect(copied) as dest:
            source.execute("PRAGMA journal_mode=WAL")
            source.backup(dest)
        self.assertFalse(Path(str(copied) + "-wal").exists())
        before = copied.read_bytes()
        result = invoke(copied, "--output", self.output)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(copied.read_bytes(), before)

    def test_empty_sidecars_left_by_a_read_only_look(self):
        # v1 backups keep a WAL header. Merely opening one read-only (as v1's
        # own backup folders show) leaves an empty -wal and a -shm behind.
        copied = self.root / "inspected.db"
        with sqlite3.connect(self.backup) as source, sqlite3.connect(copied) as dest:
            source.execute("PRAGMA journal_mode=WAL")
            source.backup(dest)
        look = sqlite3.connect(copied.as_uri() + "?mode=ro", uri=True)
        look.execute("SELECT count(*) FROM documents").fetchone()
        look.close()
        wal, shm = Path(str(copied) + "-wal"), Path(str(copied) + "-shm")
        self.assertTrue(wal.exists() and shm.exists())
        self.assertEqual(wal.stat().st_size, 0)
        before = copied.read_bytes()
        result = invoke(copied, "--output", self.output)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertEqual(copied.read_bytes(), before)
        self.assertEqual(len(json.loads(self.output.read_bytes())["documents"]), 77)

    def test_from_v1_folder_takes_an_online_backup(self):
        repo = self.root / "Billing app"
        engine = repo / ".super-coder"
        engine.mkdir(parents=True)
        legacy = engine / "shell_db.db"
        with sqlite3.connect(self.backup) as source, sqlite3.connect(legacy) as dest:
            source.backup(dest)
        state = self.root / "state"
        env = {**os.environ, "XDG_STATE_HOME": str(state)}

        def run(destination, *args):
            return subprocess.run([str(EXPORT), "--from", str(repo), str(destination), *map(str, args)],
                                  capture_output=True, text=True, timeout=30, env=env)

        # A running v1 keeps the database open in WAL mode with pages in -wal.
        live = sqlite3.connect(legacy)
        live.execute("PRAGMA journal_mode=WAL")
        live.execute("UPDATE roadmap SET title='Renamed while running' WHERE feature_id=1")
        live.commit()
        self.assertGreater(Path(str(legacy) + "-wal").stat().st_size, 0)
        copy = self.root / "v1-backup.db"
        result = run(copy, "--output", self.output)
        live.close()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("v1 backup written", result.stdout)
        self.assertEqual(stat.S_IMODE(copy.stat().st_mode), 0o600)
        self.assertEqual(copy.read_bytes()[18:20], b"\x01\x01")  # rollback journal, no sidecars
        payload = json.loads(self.output.read_bytes())
        self.assertEqual(payload["source"]["name"], "Billing app")
        self.assertEqual(payload["source"]["sha256"], hashlib.sha256(copy.read_bytes()).hexdigest())
        self.assertEqual(payload["features"][0]["title"], "Renamed while running")
        self.assertFalse(list(self.root.glob(".subfloor-v1-backup-*")))
        self.assertNotEqual(run(copy).returncode, 0)

        # A bound v1 instance keeps its database in private state.
        instance = "0123456789abcdef0123456789abcdef"
        (engine / "instance.json").write_text(json.dumps({"repo": "x", "instance_id": instance}))
        private = state / "subfloor" / "instances" / instance
        private.mkdir(parents=True)
        with sqlite3.connect(self.backup) as source, sqlite3.connect(private / "shell_db.db") as dest:
            source.backup(dest)
        result = run(self.root / "two.db")
        self.assertIn("two databases", result.stderr)
        (private / "relocation.json").write_text(json.dumps({"instance_id": instance, "status": "private"}))
        result = run(self.root / "private.db")
        self.assertEqual(result.returncode, 0, result.stderr)
        (private / "relocation.json").write_text(json.dumps({"instance_id": instance, "status": "publishing"}))
        self.assertIn("Finish v1 maintenance", run(self.root / "moving.db").stderr)
        (private / "relocation.json").unlink()
        legacy.unlink()
        Path(str(legacy) + "-wal").unlink(missing_ok=True)
        Path(str(legacy) + "-shm").unlink(missing_ok=True)
        self.assertEqual(run(self.root / "bound.db").returncode, 0)
        (private / "shell_db.db").unlink()
        self.assertIn("No v1 database found", run(self.root / "none.db").stderr)
        result = subprocess.run([str(EXPORT), "--from", str(self.root), str(self.root / "x.db")],
                                capture_output=True, text=True, timeout=30, env=env)
        self.assertIn("contains .super-coder", result.stderr)

    def test_missing_table_or_partial_migration(self):
        self.mutate("ALTER TABLE documents DROP COLUMN retired_date")
        self.reject("Incomplete v1 migration")
        self.backup.unlink()
        fixture(self.backup)
        self.mutate("DROP TABLE spec_tasks")
        self.reject("Required v1 table spec_tasks")

    def test_view_cannot_replace_knowledge_table(self):
        self.mutate("ALTER TABLE documents RENAME TO private_documents")
        self.mutate("CREATE VIEW documents AS SELECT * FROM private_documents")
        self.reject("ordinary table")

    def test_nonlegacy_sqlite(self):
        self.backup.unlink()
        with sqlite3.connect(self.backup) as con:
            con.execute("CREATE TABLE unrelated(id INTEGER PRIMARY KEY)")
        self.reject("schema_migrations")

    def test_corrupt_backup_and_invalid_source_label(self):
        # Truncation leaves an unusable image even though the SQLite header
        # survives. A filename-like label must not copy a directory path.
        result = self.export("--source-name", "/private/source")
        self.assertNotEqual(result.returncode, 0)
        self.assertFalse(self.output.exists())
        old = self.backup.read_bytes()
        self.backup.write_bytes(old[:4096])
        self.reject()

    def test_valid_but_empty_knowledge(self):
        with sqlite3.connect(self.backup) as con:
            for table in ("projects", "roadmap", "documents", "feature_blockers", "shell_decisions", "flags", "spec_tasks"):
                con.execute(f"DELETE FROM {table}")
        self.reject("No transferable project knowledge")

    def test_incomplete_ledger(self):
        self.mutate("DELETE FROM schema_migrations WHERE filename='0017_feature_blockers.sql'")
        self.reject("Missing v1 knowledge migrations")

    def test_optional_older_columns(self):
        # Simulate just before migration 0018, after tasks and blockers exist.
        self.mutate("DELETE FROM schema_migrations WHERE filename >= '0018'")
        for table, columns in {
            "roadmap": ["project_id"], "shell_decisions": ["feature_id", "document_id"],
            "documents": ["retired", "retired_date", "superseded_by"],
            "spec_tasks": ["resolution_notes"],
            "flags": ["source_kind", "source_key", "source_generation", "evidence_digest", "management_state", "severity", "blocking_scope", "blocks_runtime", "source_payload"],
        }.items():
            if table == "flags":
                self.mutate("DELETE FROM flags WHERE management_state='system'")
            if table == "spec_tasks":
                self.mutate("DELETE FROM spec_tasks WHERE status='cancelled'")
            for column in columns:
                self.mutate(f"ALTER TABLE {table} DROP COLUMN {column}")
        result = self.export()
        self.assertEqual(result.returncode, 0, result.stderr)
        payload = json.loads(self.output.read_bytes())
        self.assertTrue(all(row["stream_id"] is None for row in payload["features"]))
        self.assertTrue(all(not row["retired"] for row in payload["documents"]))
        self.assertTrue(all(row["document_id"] is None for row in payload["decisions"]))

    def test_bad_links_and_cycles(self):
        cases = (
            ("UPDATE documents SET superseded_by=999 WHERE document_id=1", "Broken documents"),
            ("UPDATE documents SET feature_id=999 WHERE document_id=5", "Broken document feature"),
            ("UPDATE shell_decisions SET feature_id=2 WHERE decision_id=2", "Decision feature and document disagree"),
            ("UPDATE spec_tasks SET feature_id=2 WHERE task_id=4", "Task feature and document disagree"),
            ("INSERT INTO feature_blockers(feature_id,blocked_by) VALUES(1,2)", "Cycle"),
            ("UPDATE shell_decisions SET parent_decision_id=2 WHERE decision_id=1", "Cycle"),
            ("UPDATE flags SET parent_flag_id=2 WHERE flag_id=1", "Cycle"),
        )
        for statement, error in cases:
            with self.subTest(statement=statement):
                self.backup.unlink()
                fixture(self.backup)
                self.mutate(statement)
                self.reject(error)

    def test_deleted_links_counted_and_branch_preserved(self):
        self.mutate("UPDATE shell_decisions SET parent_decision_id=4 WHERE decision_id=3")
        self.mutate("UPDATE flags SET parent_flag_id=3 WHERE flag_id=1")
        self.mutate("INSERT INTO shell_decisions(decision_id,decision,parent_decision_id) VALUES(5,'Alternate later ruling',1)")
        result = self.export()
        self.assertEqual(result.returncode, 0, result.stderr)
        payload = json.loads(self.output.read_bytes())
        self.assertEqual(payload["skipped"]["links_to_deleted_decisions"], 1)
        self.assertEqual(payload["skipped"]["links_to_excluded_flags"], 1)
        self.assertEqual(payload["decisions"][-1]["supersedes"], 1)
        self.assertIsNone(payload["decisions"][2]["supersedes"])

    def test_document_only_decision_and_generic_document_task(self):
        # 0047 permits a decision to link to a document with implicit feature.
        self.mutate("UPDATE shell_decisions SET feature_id=NULL WHERE decision_id=3")
        # The task schema references documents generically and the v1 create
        # handler does not restrict document kind.
        self.mutate("UPDATE documents SET kind='doc' WHERE document_id=2")
        result = self.export()
        self.assertEqual(result.returncode, 0, result.stderr)
        payload = json.loads(self.output.read_bytes())
        self.assertIsNone(payload["decisions"][2]["feature_id"])
        self.assertEqual(payload["decisions"][2]["document_id"], 5)
        self.assertEqual(payload["tasks"][0]["document_id"], 2)

    def test_field_and_payload_limits(self):
        self.mutate("UPDATE documents SET body=? WHERE document_id=6", ("x" * (1024 * 1024 + 1),))
        self.reject("oversized document body")
        self.mutate("UPDATE documents SET body=? WHERE document_id BETWEEN 6 AND 25", ("x" * (1024 * 1024),))
        self.reject("16 MiB")

    def test_long_flag_text_is_exported_whole(self):
        # Real flags hold pasted logs past 16 KiB. Next moves such text to a
        # linked document, so the exporter must not refuse or cut it.
        log = "trace line ü\n" * 2000
        self.mutate("UPDATE flags SET description=?, resolution_notes=? WHERE flag_id=2", (log, log))
        result = self.export()
        self.assertEqual(result.returncode, 0, result.stderr)
        flag = json.loads(self.output.read_bytes())["flags"][1]
        self.assertEqual((flag["body"], flag["resolution_notes"]), (log, log))
        self.output.unlink()
        self.mutate("UPDATE flags SET description=? WHERE flag_id=2", ("x" * (1024 * 1024 + 1),))
        self.reject("oversized flag description")

    def test_too_many_rows_is_not_truncated(self):
        with sqlite3.connect(self.backup) as con:
            con.executemany("INSERT INTO documents(document_id,kind,title,body) VALUES(?,'doc','Reference','Text')",
                            ((ident,) for ident in range(78, 10002)))
        self.reject("Too many documents records")

    def test_invalid_key_tag_and_text(self):
        for statement, error in (
            ("UPDATE roadmap SET feature_id=0 WHERE feature_id=4", "Invalid feature_id"),
            ("UPDATE roadmap SET roadmap_status='alien' WHERE feature_id=4", "Unknown roadmap status"),
            ("UPDATE shell_decisions SET decision='   ' WHERE decision_id=2", "Missing decision text"),
            ("UPDATE documents SET body=x'0020' WHERE document_id=6", "expected text"),
        ):
            with self.subTest(statement=statement):
                self.backup.unlink()
                fixture(self.backup)
                self.mutate(statement)
                self.reject(error)


if __name__ == "__main__":
    unittest.main()
