"""Browser fixtures for integration.py --diagnostics-ui. Synthetic offline exports only."""
import json
from pathlib import Path
import subprocess
import time

from diagnostics import command, encoded, sample


def exercise(h, project, fresh):
    pid, other = project["id"], fresh["id"]
    assert Path(h.env["SF_CODEX"]) == h.ROOT / "tests" / "fixture-codex"
    h.request(f"projects/{pid}/members", {"login": h.USER, "role": "admin"})
    end = int(time.time()) - 4200
    before = sample(pid, end - 900, version="2.3.8", availability="up")
    revision = command(h, pid, encoded(before))
    current = sample(pid, end, version="2.4.0", errors={
        "timeout": 19, "upstream": 2, "database": 9, "application": 3, "other": 0})
    revision = command(h, pid, encoded(current), revision)
    command(h, other, encoded(sample(other, end - 900, coverage="reset")))
    second = command(h, other, encoded(sample(other, end, version="9999.9999.9999",
                                              availability="unknown", coverage="partial")))
    fixture = dict(project=pid, other=other, guest=h.USER, repo=str(h.repo),
                   revision=revision, second=second)
    subprocess.run(["node", "tests/diagnostics.mjs", str(h.port), json.dumps(fixture)], check=True)
    assert h.sql("SELECT count(current_window)+count(previous_window) FROM diagnostics") == "0"
    assert h.sql("SELECT count(*) FROM runs") == "1"
    assert h.sql("SELECT count(*) FROM background_jobs") == "0"
    state = h.request("state?project=" + pid)
    chat, = state["conversations"]
    assert chat["role"] == "ADM" and chat["kind"] == "ask"
    run = h.wait_for(state["runs"][0], "complete")
    assert run["prompt"].endswith("Which test should I start with?")
    assert "2.4.0" in run["prompt"] and run["job_wake"] == "off"
    assert not h.request("state?project=" + pid, remote=h.USER)["conversations"]
    assert not h.request("state?project=" + other)["conversations"]
    print("✓ Only one explicit private ADM Ask reached the disposable adapter. Its chat survived clearance.", flush=True)
