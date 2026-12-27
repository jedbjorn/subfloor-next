"""Disposable paired Linux and simulated Windows targets for --packs-ui."""
import json
import subprocess
import testbox

from packs import pair, windows


def exercise(h, project, fresh):
    pid, other, local = project["id"], fresh["id"], project["machine_id"]
    h.request(f"projects/{other}", {**fresh, "name": "Invoices"})
    vm = pair(h, project, fresh)
    win = windows(h, project)
    for project_id, pack, check in [(pid, "linux", "make test"), (other, "postgres", "make invoices")]:
        h.cli("env", "configure", project_id, vm, "--revision", "1",
              "--pack", pack, "--verify", check, "--live-drive", check + "-drive")
    # Give both SSH fixtures live identities. Keep the existing private
    # routes and explicitly retain each project's inactive check settings.
    assert testbox.designate(h, "linux-dev") == vm
    assert testbox.designate(h, "win-dev") == win
    for project_id, machine in ((pid, vm), (other, vm), (pid, win)):
        assert h.cli("env", "prepare-dev", project_id, machine)["id"] == machine
    for machine in (local, vm, win):
        assert h.cli("machine", "check", machine)["observation"]["runner"]

    # Simulate a project with an earlier version of the Linux pack.
    targets = h.request(f"projects/{pid}/environments")["environments"]
    revision = next(t["settings_revision"] for t in targets if t["id"] == local)
    h.cli("env", "configure", pid, local, "--revision", str(revision), "--pack", "linux")
    h.sql(f"""UPDATE project_environments SET pack_versions='{{"linux":0}}'
              WHERE project_id='{pid}' AND machine_id='{local}'""")
    h.request(f"projects/{pid}/members", {"login": h.USER, "role": "admin"})
    fixture = dict(project=pid, other=other, vm=vm, win=win, local=local,
                   guest=h.USER, repo=str(h.repo), fault=str(h.state / "setup-fault"))
    subprocess.run(["node", "tests/packs.mjs", str(h.port), json.dumps(fixture)], check=True)
    assert h.sql("SELECT count(*) FROM model_usage") == h.sql("SELECT count(*) FROM runs") == "0"
    for project_id, pack, check in [(pid, "linux", "make test"), (other, "postgres", "make invoices")]:
        targets = h.request(f"projects/{project_id}/environments")["environments"]
        shared = next(t for t in targets if t["id"] == vm)
        assert shared["pack_versions"] == {pack: 1} and not shared["active"]
        assert shared["verify"] == check and shared["live_drive"] == check + "-drive"
    print("✓ Saved checks, drive scripts and active targets preserved. No model usage.", flush=True)
