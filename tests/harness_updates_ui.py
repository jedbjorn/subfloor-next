"""Connections in a private host using harness_updates.install's offline stand-ins."""
import json
from pathlib import Path
import subprocess

import harness_updates


def install(h):
    harness_updates.install(h, ui=True)


def exercise(h, project, fresh):
    home = Path(h.tmp)
    if h.env.get("SF_HARNESS_UPDATES_OFFLINE") != "1" or h.env["HOME"] != h.tmp:
        raise RuntimeError("The offline CLI fixture is required")
    for provider in ("codex", "claude"):
        launcher = Path(h.env["SF_" + provider.upper()])
        if not launcher.resolve().is_relative_to(home) or launcher.read_bytes() != (home/"stand-in").read_bytes():
            raise RuntimeError("Non-fixture CLI refused")

    # Hold the shared queue while the two projects review the same request.
    pause = "machines/" + project["machine_id"] + "/pause"
    h.request(pause, {"revision": 1, "pause_revision": 1, "paused": True})
    row = next(r for r in h.request("harness-updates")["providers"] if r["provider"] == "codex")
    assert row["eligible"] and row["state"] == "idle"
    payload = {"project": project["id"], "other": fresh["id"], "revision": row["revision"],
               "pause": pause, "repo": str(h.repo), "users": [h.OWNER, h.USER]}
    subprocess.run(["node", "tests/harness_updates.mjs", str(h.port), json.dumps(payload)], check=True)
    assert (home/".local/bin/codex-calls").read_text().splitlines() == ["update"] * 4
    assert not (home/".local/bin/claude-calls").exists()
    assert h.sql("SELECT count(*) FROM runs") == "0"
