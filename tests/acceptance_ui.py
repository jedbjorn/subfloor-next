"""Browser fixtures on the disposable member-only loopback host, via --acceptance-ui."""
import json
import subprocess
import time

import acceptance
import acceptance_pr
import github_pr
import notify
from git_handoff import git, snapshot
from pr_watch import until


def quiet_snapshot(repo):
    # The worker drops the integrated sprint's ref after tidying its worktrees.
    # Two equal snapshots alone could both fall before its next pass.
    until(lambda: not git(repo, "for-each-ref", "refs/subfloor/sprint"), what="sprint cleanup")
    previous = None

    def settled():
        nonlocal previous
        try:
            current = snapshot(repo)
        except FileNotFoundError:
            previous = None
            return None
        if current == previous:
            return current
        previous = current

    return until(settled, step=.1, what="a quiet repository")


def exercise(h, project, other):
    assert h.repo == h.state.parent / "calculator" and (h.repo / ".test-repository").is_file()
    pid = project["id"]
    path = f"projects/{pid}"
    settings = path + "/github"

    def browser(phase, **options):
        approved = run["delivery"]["rounds"][-1]
        args = {"project": pid, "run": run["id"], "commit": commit, "owner": h.OWNER, "member": h.USER,
                "repo": str(h.repo), "tree": approved["tree"], "base": approved["base"], **options}
        before = quiet_snapshot(h.repo)
        subprocess.run(["node", "tests/acceptance.mjs", str(h.port), phase, json.dumps(args)], check=True)
        after = snapshot(h.repo)
        assert before == after, sorted(str(p) for p in before.keys() | after.keys() if before.get(p) != after.get(p))

    # Real, local TLS sink. The third kind of alert must be the operator's choice.
    run, alerts, change = notify.exercise(h, project, through_acceptance=True)
    commit = None
    browser("before")
    assert not h.request(acceptance.endpoint(run))["checks"]
    branch = git(h.repo, "symbolic-ref", "--short", "HEAD").decode()
    git(h.repo, "switch", "--quiet", "--detach")
    try:
        commit = acceptance.integrate(h, project, run)
        browser("maintenance")
        for _ in range(100):
            last = alerts()["last"]
            if last["kind"] == "deployment" and last["status"] == "accepted":
                break
            time.sleep(.05)
        else:
            raise AssertionError(last)
        first, second = h.notify.requests
        assert second == first | {"message": "Maintenance needs my deployment",
                                  "click": first["click"] + "&integration=1"}
        stalled = h.request(path + "/runs", {
            "kind": "build", "prompt": "Correct addition\nREV_STALL",
            "selection": {"provider": "codex", "workload": "medium"},
            "reviewer": {"provider": "claude", "model": "sonnet", "workload": "medium"},
        })
        h.wait_for(stalled, "blocked", pid)
        browser("tap", click=second["click"], blocked=stalled["id"])
        change(False)
    finally:
        git(h.repo, "switch", "--quiet", branch)

    # Keep candidate and integrated evidence separate on a concluded sprint.
    h.request(settings, {**h.request(settings), "repository": ""})
    h.request(path, {**project, "mode": "small"})
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}
    turn = h.request(path + "/runs", {
        "kind": "sprint", "prompt": "Correct addition\nUNITS_CHAIN REV_REPAIR REV_LOW",
        "selection": {"provider": "codex", "workload": "medium"},
        "planner": reviewer, "reviewer": reviewer, "max_units": 3,
    })
    run = h.wait_for(turn, "verified", pid)
    assert run["git_handoff"] and run["delivery"]["stage"] == "concluded"
    commit = acceptance.integrate(h, project, run)
    target = path + "/environments"
    active = next(t for t in h.request(target)["environments"] if t["active"])
    h.request(target, {"action": "configure", "id": active["id"], "revision": active["settings_revision"],
                       "activate": True, "verify": "sleep 20", "packs": [], "live_drive": ""})
    browser("local", verify=h.CHECK)
    local = acceptance.wait(h, run)
    proof, = local["drive"]["proofs"]
    assert local["current"] and proof["available"]
    assert [r["decision"] for r in local["decisions"]] == ["released", "none"]
    h.request("outputs/" + proof["id"], remote=h.USER, status=404)
    h.sql(f"UPDATE outputs SET expires_at=now()-interval '1 minute' WHERE id='{proof['id']}'")
    active = next(t for t in h.request(target)["environments"] if t["active"])
    h.request(target, {"action": "configure", "id": active["id"], "revision": active["settings_revision"],
                       "activate": True, "verify": h.CHECK, "packs": [], "live_drive": ""})
    data, scenario = acceptance_pr.install(h, local["base"], local["tree"], commit)
    h.request(settings, {**h.request(settings), "repository": github_pr.REPO, "ci": "advisory"})
    scenario("failure")
    browser("advisory", head=data["head"])
    h.request(settings, {**h.request(settings), "ci": "required", "required": [github_pr.TESTS, github_pr.LINT]})
    browser("required")
    scenario("success")
    browser("success", head=data["head"])
    assert acceptance.wait(h, run)["current"]
    git(h.repo, "commit", "--allow-empty", "-qm", "Another commit with the same tree")
    browser("moved")
    assert not h.request(acceptance.endpoint(run))["checks"][0]["current"]
    assert len(h.notify.requests) == 2
