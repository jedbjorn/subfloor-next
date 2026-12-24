"""Stars and the order of the sidebar's project list: integration.py --project-stars.

All in the browser: the order is this device's own, the server keeps none of it."""
import json
from pathlib import Path
import subprocess


def exercise(h, project, fresh):
    root = Path(fresh["path"]).parent
    # Added after Calculator and fresh, the last one newest.
    north, south = (h.request("projects", {"name": name, "path": str(root / name.replace(" ", "-")), "create": True})
                    for name in ("Quill north", "Quill south"))
    (Path(north["path"]) / ".test-repository").write_text("Subfloor integration test")
    data = {"project": project["id"], "fresh": fresh["id"], "north": north["id"]}
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--project-stars", json.dumps(data)], check=True)
    assert [p["name"] for p in h.request("state")["projects"]] == ["Calculator", "fresh", "Quill north", "Quill south"]
    print("✓ The server's own order and first project are unchanged", flush=True)
