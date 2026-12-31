"""What follows a verified Dependabot PR, on the disposable maintenance project."""
import json

import acceptance as dev
from github_pr import TESTS, LINT


def local(h, p, run):
    """The original PR stays separate when a grouped repair changes the tree."""
    url = f"runs/{run['id']}"
    candidate = run["delivery"]["rounds"][-1]
    historical = run["delivery"]["bot_receipt"]
    assert historical["head"] == p.head and historical["tree"] == p.tree
    assert historical["stale"] and not historical["ready"]
    assert b"diff --git a/calculator.py" not in h.request(url + "/patch?round=1", raw=True)[1]
    assert b"diff --git a/calculator.py" in h.request(url + "/patch", raw=True)[1]
    assert h.request(url + "/bundle", raw=True)[1].startswith(b"# v2 git bundle")
    assert h.request(url + "/github")["receipt"] is None
    status = p.item()["bot_pr"]
    assert status["local"] and status["receipt"] == historical
    assert candidate["tree"] != p.tree
    print("✓ The local repair has its own patch and bundle, the original PR its own receipt", flush=True)


def receipt(h, p, run):
    github = f"runs/{run['id']}/github"
    current = h.request(github)
    prior = run["delivery"]["bot_receipt"]
    assert prior["number"] == 42 and prior["head"] == p.head and prior["stale"] and not prior["ready"]
    assert run["delivery"]["bot_pr"]["tree"] == current["tree"] == p.tree
    assert current["settings"]["ci"] == "required"
    assert current["receipt"]["ready"] and current["receipt"]["head"] == p.head
    assert current["receipt"]["id"] != prior["id"]
    assert h.cli("pr", run["id"]) == current
    h.request(github, remote=h.USER, status=404)
    print("✓ The verified PR keeps its private receipt", flush=True)


def merged(h, project, p, run):
    """The verified PR is watched. Merged on GitHub, it is followed like one of the server's own."""
    watch = f"runs/{run['id']}/github/watch"
    rows = "SELECT count(*),count(branch) FROM pull_requests WHERE number=42"
    assert h.sql(rows) == "1|0"
    before = h.request(watch)
    assert before["state"] == "open" and before["reviewed"] and before["merge"] is None, before
    h.request(f"projects/{p.pid}/pull-requests/42/merge", {}, status=409)
    commit = dev.integrate(h, project, run)
    p.add_commit(commit, p.tree, [p.base])
    p.pr.update(state="closed", merged=True, merge_commit_sha=commit)
    # GitHub can now report the advanced target branch.
    p.pr["base"]["sha"] = commit
    p.save([])
    after = h.request(watch, {})
    assert after["state"] == "merged" and after["merge"]["merge"]["sha"] == commit, after
    assert after["merge"]["grant"] is None and not after["merge"]["merge"]["by_host"], after
    h.request(watch, {})
    assert h.sql(rows) == "1|0" and h.sql("SELECT count(*) FROM merges") == "1"

    def check(status):
        p.save([])
        dev.start(h, run, 42)
        row = dev.wait(h, run, status)
        assert row["merge"]["ready"] is (status == "passed") and row["tree"] == p.tree, row
        assert "PRIVATE_" not in json.dumps(row)
        return row["merge"]

    p.pr["user"]["id"] += 1
    check("blocked")
    p.pr["user"]["id"] -= 1
    proof = check("passed")
    assert proof["head"] == p.head
    assert proof["checks"] == [key | {"required": True, "state": "success"} for key in [TESTS, LINT]]
    offered = h.request(f"projects/{p.pid}/github/checks")["checks"]
    assert {(c["source"], c["issuer"], c["name"]) for c in offered} == {
        (c["source"], c["issuer"], c["name"]) for c in [TESTS, LINT]}, offered
    print("✓ A Dependabot PR merged on GitHub is recorded once and its merge commit is checked", flush=True)
