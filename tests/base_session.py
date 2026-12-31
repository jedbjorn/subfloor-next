"""A chat that holds a native session on an earlier build of this host goes on
in that session after this build's migrations and reworded texts.

Usage: python3 tests/base_session.py BASE_TREE
BASE_TREE is a built checkout of the earlier commit, for Sprint #43 the commit
of the default branch it was brought up to. Both hosts run the fixture Codex
of this checkout on one temporary state folder. No model login is used.
"""
import ctypes
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import urllib.request

import launcher
import scratch

SELECTION = {"provider": "codex", "workload": "question", "model": "first", "effort": "high"}
RECORD = "# Money\n\nAmounts are stored in cents.\nNothing is rounded before the total."


def check(base_tree, base):
    port = launcher.port()
    state, repo = base / "state", base / "calculator"
    version = next(line.split('"')[1] for line in (launcher.ROOT / "Cargo.toml").read_text().splitlines()
                   if line.startswith("version"))
    env = {"PATH": os.environ["PATH"], "HOME": str(base), "TMPDIR": os.environ.get("TMPDIR", "/tmp"), "LANG": "C.UTF-8",
           "SF_STATE": str(state), "SF_PORT": str(port), "SF_SCRATCH_SERVER": "1", "SF_TIMEOUT": "40",
           "SF_CODEX": str(launcher.ROOT / "tests/fixture-codex"), "SF_CLAUDE": str(launcher.ROOT / "tests/fixture-claude"),
           "CODEX_HOME": str(base / "codex-home"), "CLAUDE_CONFIG_DIR": str(base / "claude-config"),
           "SF_OPENCODE": "off", "SF_DEFAULT_LEADS": "host", "SF_MEMORY_TOTAL": "16384", "SF_MEMORY_AVAILABLE": "8192",
           "SF_WEB": str(launcher.ROOT / "web/dist" / version), "FAI_HOME": str(base / "fai"),
           "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
    for folder in ("codex-home", "claude-config"):
        (base / folder).mkdir(mode=0o700)
    repo.mkdir()
    (repo / ".test-repository").write_text("Subfloor integration test")
    (repo / "calculator.py").write_text("def add(a, b):\n    return a - b\n")
    git = ["git", "-C", str(repo), "-c", "user.name=Test", "-c", "user.email=test@example.test"]
    subprocess.run(["git", "init", "-q", "-b", "main", str(repo)], check=True, env=env)
    subprocess.run([*git, "add", "-A"], check=True, env=env)
    subprocess.run([*git, "commit", "-qm", "Fixture"], check=True, env=env)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    def call(path, body=None):
        headers = {"Content-Type": "application/json",
                   "Authorization": "Bearer " + (state / "owner/token").read_text().strip()}
        data = None if body is None else json.dumps(body).encode()
        with opener.open(urllib.request.Request(f"http://127.0.0.1:{port}/api/{path}", data, headers=headers), timeout=20) as res:
            return json.load(res)

    def value(query):
        return subprocess.check_output(["psql", "-XAt", "-v", "ON_ERROR_STOP=1", "-c", query], text=True, timeout=15,
                                       env={**env, "PGHOST": str(state / "pg"), "PGDATABASE": "postgres"}).strip()

    def start(tree):
        proc = subprocess.Popen(["scripts/subfloor", "serve"], cwd=tree, env=env)
        for _ in range(300):
            try:
                assert proc.poll() is None, "the host exited"
                call("status")
                return proc
            except OSError:
                time.sleep(.1)
        proc.terminate()
        raise AssertionError("Startup timed out")

    def stop(tree, proc):
        proc.terminate()
        proc.wait(timeout=20)
        subprocess.run(["scripts/subfloor", "stop"], cwd=tree, env=env, check=True, timeout=45)

    def turn(project, **fields):
        run = call(f"projects/{project}/runs", {"kind": "ask", "selection": SELECTION, **fields})
        for _ in range(600):
            row = next(r for r in call("state?conversation=" + run["conversation_id"])["runs"] if r["id"] == run["id"])
            if row["status"] not in ("queued", "running"):
                assert row["status"] == "complete", row
                return row
            time.sleep(.1)
        raise AssertionError(run)

    # The earlier build: a decision, a preference and a chat with a session.
    proc = start(base_tree)
    try:
        before = int(value("SELECT max(version) FROM _sqlx_migrations WHERE success"))
        project = call("projects", {"name": "Calculator", "path": str(repo), "verify": ""})["id"]
        call(f"projects/{project}/decisions", {"body": RECORD})
        value("INSERT INTO preferences(login,body,impact) VALUES ('local','Keep answers short.',0.8)")
        first = turn(project, prompt="require fresh. repeat context")
        chat = first["conversation_id"]
        assert "Amounts are stored in cents." in first["answer"] and "Keep answers short." in first["answer"]
        kept = value(f"SELECT session_id||' '||(session_parts ? 'preferences')||' '||(session_parts ? 'entries') "
                     f"FROM runs WHERE id='{first['id']}'")
        session = kept.split()[0]
        assert kept == session + " true false", kept
    finally:
        stop(base_tree, proc)

    # This build on the same state: its migrations run, and the chat goes on.
    proc = start(launcher.ROOT)
    try:
        after = int(value("SELECT max(version) FROM _sqlx_migrations WHERE success"))
        assert after > before, (before, after)
        # The fixture itself refuses "require resume" on a thread it did not resume.
        second = turn(project, prompt="require resume. repeat context", conversation_id=chat)
        assert value(f"SELECT session_id||' '||session_reason FROM runs WHERE id='{second['id']}'") == session + " continued"
        sent = second["answer"]
        assert not any(text in sent for text in ("Subfloor. Role", "Amounts are stored in cents.", "Keep answers short.",
                                                 "decisions and preferences changed")), sent
        assert value(f"SELECT session_parts ? 'entries' FROM runs WHERE id='{second['id']}'") == "t"
        # What it had is in force as it was, and a new chat reads it in the new lists.
        assert value("SELECT status||' '||distil FROM decisions") == "active waits"
        assert value("SELECT active::text||' '||(project_id IS NULL)::text FROM preferences") == "true true"
        new = turn(project, prompt="require fresh. repeat context")["answer"]
        assert "Whole-project decisions:\n- Decision #1 · Money\n" in new and "Global preferences:\n- Keep answers short.\n" in new, new
        third = turn(project, prompt="require resume. repeat context", conversation_id=chat)
        assert value(f"SELECT session_id||' '||session_reason FROM runs WHERE id='{third['id']}'") == session + " continued"
    finally:
        stop(launcher.ROOT, proc)
    print(f"✓ A chat with a session kept on migration {before} goes on in it after migration {after} of this build: "
          "the same session, nothing sent again, and its entries taken up as they stand.")


if __name__ == "__main__":
    if not __debug__ or ctypes.CDLL(None).prctl(36, 1, 0, 0, 0):
        sys.exit("Run with assertions and Linux child process reaping available.")
    if len(sys.argv) != 2 or not (Path(sys.argv[1]) / "target/debug/subfloord").is_file():
        sys.exit(__doc__)
    with scratch.folder("sf-base-") as tmp:
        check(Path(sys.argv[1]).resolve(), Path(tmp))
        launcher.reap()
