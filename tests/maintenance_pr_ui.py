"""Private browser flows for the disposable --maintenance-pr-ui fixture."""
import json
import subprocess

import acceptance as dev
from acceptance_pr import child
import event_intake as events
from git_handoff import git
import maintenance_pr as bot


def exercise(h, project, fresh):
    p = bot.setup(h, project)
    assert h.repo == h.state.parent / "calculator" and (h.repo / ".test-repository").is_file()
    assert events.state(h, fresh["id"])["events"]["action"] == "off"
    verify = "grep -q 'minimist-1.2.8.tgz' package-lock.json"

    def browser(phase, **data):
        args = {"project": p.pid, "repo": str(h.repo), "owner": h.OWNER, "member": h.USER,
                "repository": events.REPO, "repoId": events.REPO_ID, "installation": events.INSTALLATION_ID,
                "item": p.item()["id"], "head": p.head, "base": p.base, "tree": p.tree, **data}
        subprocess.run(["node", "tests/maintenance_pr.mjs", str(h.port), phase, json.dumps(args)], check=True)

    def usage():
        return int(h.sql("SELECT count(*) FROM model_usage"))

    guest = h.request(f"projects/{p.pid}/environments", {"action": "register", "machine": {
        "kind": "tailscale", "name": "Dev guest", "platform": "linux",
        "address": "devbox", "runner": "runner-fixture"}})["id"]
    dev.settings(h, project, verify=verify, target=guest)
    browser("guest")
    dev.settings(h, project, verify=verify)
    p.call("set", mode="track")
    check, = p.routes[f"commits/{p.head}/check-runs?filter=latest&per_page=100"]["check_runs"]
    check["conclusion"] = "failure"
    p.save()
    browser("hold", required=[bot.TESTS, bot.LINT])
    assert usage() == 0 and not p.item()["run_id"]
    assert "required GitHub checks" in p.item()["hold"]

    p.ci("off")
    p.alerts = "unavailable"
    p.save()
    p.call("sync")
    browser("manual")
    run = p.wait()
    assert usage() == 2 and p.item()["state"] == "integration"
    assert p.board()["events"]["action"] == "off" and not h.notify.requests

    # A GitHub refresh after a policy change uses no new model call.
    p.ci("advisory")
    p.alerts = []
    p.save("partial")
    p.call("sync")
    browser("advisory")
    assert p.item()["state"] == "integration" and p.board()["prs"] == "incomplete"
    p.pr["head"]["sha"] = "a" * 40
    p.save()
    p.call("sync")
    browser("drift", run=run["id"])
    assert usage() == 2

    # A failed drive produces a separate reviewed candidate. Supply a
    # matching second PR and committed tree in this test repository only.
    h.request("preferences", {"theme": "Light"})
    p.pr["head"]["sha"] = p.head
    check["conclusion"] = "success"
    p.save()
    p.call("sync")
    dev.settings(h, project, verify=verify, drive="python3 -B -c 'from calculator import add; print(add(2, 3)); assert add(2, 3) == 5'")
    p.call("set", mode="drive")
    p.ci("required")
    repair = p.verify()
    tree = repair["delivery"]["rounds"][-1]["tree"]
    assert tree != p.tree and p.item()["state"] == "blocked"
    repaired = child(h, tree, "Reviewed repair", p.base)
    p.routes["pulls/43"] = p.pr | {"id": 1235, "number": 43, "url": bot.URL + "pulls/43",
                                  "head": p.pr["head"] | {"sha": repaired, "ref": "repair"}}
    p.add_commit(repaired, tree, [p.base])
    p.save()
    git(h.repo, "update-ref", "HEAD", repaired, p.base)
    try:
        browser("repair")
        assert p.item()["state"] == "blocked"
    finally:
        git(h.repo, "update-ref", "HEAD", p.base, repaired)

    # A new head and an explicit, fresh subscription for this project.
    p.call("set", mode="prepare")
    dev.settings(h, project, verify=verify)
    p.head = child(h, p.tree, "Updated bot PR", p.base)
    p.pr["head"]["sha"] = p.head
    p.add_commit(p.head, p.tree, [p.base])
    p.save()
    p.call("sync")
    before = usage()
    browser("optin")
    assert usage() == before and p.board()["events"]["action"] == "prepare_and_verify"
    p.pr["updated_at"] = events.fresh_time()
    p.save()
    packet = events.envelope(h, {"action": "synchronize", "number": 42, "pull_request": p.pr,
                                "repository": events.IDENTITY,
                                "installation": {"id": int(events.INSTALLATION_ID)}}, "pull_request")
    assert h.request(events.IMPORT, packet, headers=events.HEADERS)["status"] == "queued"
    auto = p.wait()
    assert p.board()["events"]["last"]["run_id"] == auto["id"]
    commit = dev.integrate(h, project, auto)
    p.add_commit(commit, p.tree, [p.base])
    p.pr.update(state="closed", merged=True, merge_commit_sha=commit)
    p.save([])
    browser("integration", run=auto["id"], work=auto["work_ref"]["number"], commit=commit)
    assert dev.wait(h, auto)["current"] and usage() == before + 2
    assert p.item()["state"] == "closed" and p.board()["events"]["action"] == "off"
    assert not h.notify.requests
