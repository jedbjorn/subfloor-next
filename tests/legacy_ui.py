"""Disposable v1 browser coverage for integration.py --legacy-ui."""
import json
import subprocess

from legacy_bulk import DECISIONS, LISTS, scaled_knowledge
from legacy_export import export_fixture


def check(ctx, project, fresh, root):
    files = root.parent / "handoff"
    source = export_fixture(files)
    backup = files / "legacy-backup.db"
    original = backup.read_bytes()
    dirty = root / "calculator.py"
    dirty.write_text("# Uncommitted work\n" + dirty.read_text())
    untouched = dirty.read_bytes()
    data = {"project": project["id"], "target": str(root), "other": fresh["id"],
            "files": str(files)}
    subprocess.run(["node", "tests/legacy.mjs", str(ctx.port), json.dumps(data)], check=True)
    assert backup.read_bytes() == original and dirty.read_bytes() == untouched
    path = "projects/" + project["id"]
    receipt = ctx.request(path + "/legacy/report")["receipt"]
    assert receipt["state"] == "imported" and not receipt["can_undo"] and not receipt["activate"]
    assert receipt["counts"]["documents"] == len(source["documents"]) == 77
    assert not ctx.request("projects/" + fresh["id"] + "/legacy/report")["receipt"]
    assert not ctx.request("projects/" + fresh["id"] + "/plan")["docs"]
    state = ctx.request("state?project=" + project["id"])
    assert not state["conversations"] and not state["runs"]
    assert [d["status"] for d in state["decisions"]] == ["proposed", "proposed"]
    assert next(p for p in state["projects"] if p["id"] == project["id"])["verify"] == ctx.CHECK
    print("✓ Unchanged backup, working edits, dev checks, second project and no agent activity", flush=True)
    scaled = root.parent / "scaled"
    scaled_knowledge(scaled)
    subprocess.run(["node", "tests/legacy_bulk.mjs", str(ctx.port), json.dumps({
        "project": fresh["id"], "source": str(scaled / "knowledge.json"), "decisions": DECISIONS, "lists": LISTS})], check=True)
