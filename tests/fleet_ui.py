"""Browser fixtures for integration.py --fleet-ui. All dev calls use fixture-dev."""
import json
import os
from pathlib import Path
import subprocess

import testbox


def exercise(h, project, fresh):
    pid, other = project["id"], fresh["id"]
    h.request("projects/" + pid, {**project, "mode": "small"})
    h.request("projects/" + other, {**fresh, "name": "Invoices"})
    profile = Path(h.request("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()

    local = project["machine_id"]
    vm = h.cli("env", "register", pid, "--name", "Shared test VM", "--address", "linux-dev",
               "--platform", "linux", "--runner", "runner-fixture")["id"]
    h.cli("env", "attach", other, vm)
    config = h.state / "dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)
    subprocess.run(["scripts/subfloor-dev-runner", "--pair", vm], check=True,
                   env={"PATH": os.environ["PATH"], "HOME": str(h.state / "dev-home")})
    for project_id in (pid, other):
        h.cli("env", "configure", project_id, vm, "--revision", "1", "--activate",
              "--pack", "linux", "--verify", h.CHECK if project_id == pid else "echo private-command")
    # Discovery keeps both projects' existing dev selections.
    assert testbox.designate(h, "linux-dev") == vm
    for target in (local, vm):
        assert h.cli("machine", "check", target)["observation"]["runner"]

    path = f"projects/{pid}/runs"
    jobs = h.wait_for(h.request(path, {"kind": "build", "prompt": "queue background long command"}), "verified")
    assert jobs["job_wake"] == "pending"
    # The page shows work queued behind one running turn: one turn at a time.
    h.request("server/turns", {"turns": 1})
    held = h.request(path, {"kind": "build", "prompt": "Long running private assignment"})
    h.await_input(held)
    h.request(path, {"kind": "build", "prompt": "Confidential operator request"}, remote=h.USER)
    h.request(f"projects/{other}/runs", {"kind": "build", "prompt": "Private invoice calculation"})
    fixture = {"project": pid, "other": other, "guest": h.USER, "repo": str(h.repo),
               "vm": vm, "local": local, "live": held["conversation_id"], "job": jobs["jobs"][0]["id"]}
    subprocess.run(["node", "tests/fleet.mjs", str(h.port), json.dumps(fixture)], check=True)
    done = h.wait_for(held, "verified")
    assert done["inputs"][0]["status"] == "accepted"
    assert not any(m["paused"] for m in h.request("machines")["machines"])
    h.request("server/turns", {"turns": None})
