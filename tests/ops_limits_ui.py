"""Only run via integration.py --ops-limits-ui: the owner's tap on a machine,
and DevOps as another project admin sees it."""
import json
import subprocess
from pathlib import Path

import ops_limits
from ops_limits import install  # noqa: F401  the same stand-ins


def exercise(h, root):
    api, ops = h.request, ops_limits.Ops(h)
    project = api("projects", {"name": "Calculator", "path": str(root), "verify": h.CHECK})
    path = root.parent / "fresh"
    other = api("projects", {"path": str(path), "create": True})
    api("projects/" + other["id"], {**other, "name": "Invoices"})
    h.membership("projects/" + project["id"], project["id"])
    api(f"projects/{project['id']}/members", {"login": h.USER, "role": "admin"})
    # Their own model account, connected.
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()

    ops_limits.fallback(h, ops, browser=True)
    ops.ask("Set up Bench for checks", {"action": "trust_device", "device": "#bench", "account": "sfdev"},
            "Approve the connection to bench here and I go on.")
    ops.plan(ops_limits.APPROVED, {"action": "enroll", "target": "@bench"}, "bench is ready.")
    ops.plan("What do we have?", "Your project has this server's own dev target.")
    subprocess.run(["node", "tests/ops_limits.mjs", str(h.port), json.dumps({
        "project": project["id"], "host": h.HOST, "login": h.USER, "portFile": str(h.state / "proxy-port")})],
        check=True, timeout=240)
    device, = api("trust")["devices"]
    assert device["state"] == "approved"
    rows = h.sql("SELECT DISTINCT owner_login||' '||coalesce(project_id::text,'') FROM conversations WHERE role='OPS'")
    assert f"{h.USER} {project['id']}" in rows.splitlines(), rows
    print("✓ Machine approval and a project admin's DevOps in the browser, light, dark and phone", flush=True)
