"""Disposable signed deliveries for integration.py --event-intake-ui."""
import json
import subprocess

import event_intake as events


def exercise(h, project, fresh):
    pid = project["id"]
    events.setup(h, project)
    events.mode(h, pid, "track")
    # A phone following the private review link starts on a different project.
    h.sql(f"UPDATE projects SET created_at=now() - interval '1 day' WHERE id='{fresh['id']}'")
    assert h.request("state", remote=h.OWNER)["project_id"] == fresh["id"]

    def policy():
        return events.state(h, pid)["events"]

    def browser(phase, **data):
        args = {"project": pid, "repo": str(h.repo), "owner": h.OWNER, "member": h.USER,
                "repository": events.REPO, "repoId": events.REPO_ID, "installation": events.INSTALLATION_ID,
                "revision": policy()["revision"], **data}
        subprocess.run(["node", "tests/event_intake.mjs", str(h.port), phase, json.dumps(args)], check=True)

    assert policy()["action"] == "off"
    browser("sync")
    log = h.state.parent / "dependabot.log"
    # GitHub reads only. The drawer's GET /api/attention also runs `gh auth status`
    # (a local sign-in check, logged as "github.com") on its own schedule.
    reads = lambda: [line for line in log.read_text().splitlines() if line != "github.com"]
    # One deliberately wrong ID and one approved ID. No scans on page load or reload.
    assert reads() == ["/repos/" + events.REPO] * 2
    assert policy()["action"] == "sync" and events.send(h, 7)["status"] == "synced"
    assert h.sql("SELECT count(*) FROM model_usage") == "0"
    browser("enable")
    assert policy()["action"] == "prepare" and policy()["last"] is None
    assert h.sql("SELECT count(*) FROM maintenance_attempts") == "0"
    assert events.send(h, 17)["status"] == "queued"
    item = next(i for i in events.state(h, pid)["items"] if i["number"] == 17)
    assert item["run_id"] == policy()["last"]["run_id"]
    h.wait_for({"id": item["run_id"], "conversation_id": item["conversation_id"]}, "verified", pid)
    browser("review", run=item["run_id"], conversation=item["conversation_id"])
    h.request("preferences", {"theme": "Light"})
    assert events.send(h, 18)["status"] == "held" and policy()["today"] == 1
    before = reads()
    browser("held")
    path = events.profile(h)
    path.rename(path.with_suffix(".removed"))
    browser("paused")
    assert policy()["action"] == events.state(h, fresh["id"])["events"]["action"] == "off"
    assert h.sql("SELECT count(*) FROM maintenance_attempts") == "1"
    assert reads() == before
