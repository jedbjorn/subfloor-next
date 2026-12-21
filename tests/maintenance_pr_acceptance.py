"""Exact-source handoff and merged proof on the disposable maintenance project."""
import json

import acceptance as dev
from acceptance_pr import child
from git_handoff import git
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
    assert h.repo == h.state.parent / "calculator" and (h.repo / ".test-repository").is_file()
    repaired = child(h, candidate["tree"], "Local repair", p.base)
    git(h.repo, "update-ref", "HEAD", repaired, p.base)
    try:
        api = dev.endpoint(run)
        preview = h.request(api)
        assert preview["github"]["number"] is None and not preview["blocked"]
        h.request(api, dev.packet(preview, 42), status=400)
        before = p.log.read_text()
        dev.start(h, run)
        result = dev.wait(h, run)
        assert result["current"] and not result["merge"] and result["tree"] == candidate["tree"]
        assert before == p.log.read_text()
        # A separate PR for the repaired tree follows the ordinary handoff.
        path = "pulls/43"
        other = p.pr | {"id": 1235, "number": 43, "url": p.pr["url"][:-2] + "43",
                        "head": p.pr["head"] | {"sha": repaired, "ref": "repair"}}
        p.routes[path] = other
        p.add_commit(repaired, candidate["tree"], [p.base])
        p.save()
        check = {"number": 43, "revision": p.board()["github_revision"]}
        receipt = h.request(url + "/github", check)["receipt"]
        assert receipt["ready"] and receipt["tree"] == candidate["tree"] and receipt["head"] == repaired
        assert p.item()["state"] == "blocked" and p.item()["bot_pr"] == status
    finally:
        git(h.repo, "update-ref", "HEAD", p.base, repaired)
    print("✓ Local-only proof and separate PR handoff keep the original PR held", flush=True)


def exercise(h, project, p, run):
    api = dev.endpoint(run)
    github = f"runs/{run['id']}/github"
    current = h.request(github)
    source = run["delivery"]["bot_pr"]
    prior = run["delivery"]["bot_receipt"]
    assert prior["number"] == 42 and prior["head"] == p.head and prior["stale"] and not prior["ready"]
    assert source["tree"] == current["tree"] == p.tree
    assert current["settings"]["ci"] == "required"
    assert current["receipt"]["ready"] and current["receipt"]["head"] == p.head
    assert current["receipt"]["id"] != prior["id"]
    request = {"revision": current["settings"]["revision"], "expected": current["receipt"]["id"]}
    h.request(github, request | {"number": 43}, status=400)
    h.request(github, request | {"number": 42}, remote=h.USER, status=404)
    assert h.request(github) == current

    def refresh(expected):
        p.save()
        check = {"number": 42, "revision": current["settings"]["revision"],
                 "expected": h.request(github)["receipt"]["id"]}
        updated = h.request(github, check)["receipt"]
        assert updated["ready"] is expected and "PRIVATE_" not in json.dumps(updated), updated
        assert (p.item()["state"] == "integration") is expected
        return updated

    # A replacement with the same code and CI cannot replace the original
    # head, refs, repository ID or PR identity.
    other = child(h, p.tree, "Other source", p.base)
    p.add_commit(other, p.tree, [p.base])
    for row, key, wrong in (
        (p.pr, "id", 100), (p.pr["head"], "sha", other), (p.pr["base"], "ref", "another"),
        (p.pr["head"]["repo"], "id", 90), (p.pr["user"], "id", 900),
    ):
        old = row[key]
        row[key] = wrong
        assert refresh(False)["result"] == "changed"
        row[key] = old
    assert refresh(True)["head"] == p.head
    preview = h.request(api)
    assert preview["maintenance"] and preview["github"]["number"] == 42
    assert preview["github"]["head"] == p.head and preview["blocked"]
    commit = dev.integrate(h, project, run)
    p.add_commit(commit, p.tree, [p.base])
    p.pr.update(state="closed", merged=True, merge_commit_sha=commit)
    # GitHub can now report the advanced target branch.
    p.pr["base"]["sha"] = commit
    view = h.request(api)
    h.request(api, dev.packet(view), status=400)
    h.request(api, dev.packet(view, 43), status=400)
    h.request(api, dev.packet(view, 42), remote=h.USER, status=404)
    assert "PRIVATE_" not in json.dumps(view)

    def verify(expected):
        p.save()
        dev.start(h, run, 42)
        row = dev.wait(h, run, "passed" if expected else "blocked")
        assert row["current"] is expected and row["merge"]["ready"] is expected, row
        assert row["commit"] == p.pr["merge_commit_sha"] and row["tree"] == p.tree
        assert "PRIVATE_" not in json.dumps(row)
        if expected:
            assert row["merge"]["head"] == p.head
            assert row["merge"]["checks"] == [
                key | {"required": True, "state": "success"} for key in [TESTS, LINT]]
            assert all(c["tree"] == p.tree and c["status"] == "passed" for c in row["checks"])
        else:
            assert row["passed"] is None

    tests = f"commits/{commit}/check-runs?filter=latest&per_page=100"
    check, = p.routes[tests]["check_runs"]
    for row, key, wrong in (
        (p.pr, "id", 2222), (p.pr["head"], "sha", other), (p.pr["base"], "ref", "other"),
        (p.pr["head"]["repo"], "id", 123), (p.pr["user"], "id", 111),
        (p.routes[f"commits/{commit}"]["commit"]["tree"], "sha", "f" * 40),
        (check, "head_sha", p.head), (check, "conclusion", "failure"),
    ):
        old = row[key]
        row[key] = wrong
        verify(False)
        row[key] = old
    before = len(p.log.read_text())
    verify(True)
    reads = p.log.read_text()[before:]
    assert reads.count(tests) == 2 and f"commits/{p.head}/check-runs" not in reads
    # Drift between preflight and final evidence must invalidate the result.
    from maintenance_pr import CHECK, NAMED
    dev.settings(h, project, verify=CHECK + "\nsleep 1", named=NAMED)
    dev.start(h, run, 42)
    dev.command(h, run)
    p.pr["id"] += 1
    p.save()
    stale = dev.wait(h, run, "blocked")
    assert stale["passed"] and not stale["current"] and not stale["merge"]["ready"]
    p.pr["id"] -= 1
    dev.settings(h, project, verify=CHECK, named=NAMED)
    for second in (other, p.head):
        merged = child(h, p.tree, "Merge", p.base, second)
        git(h.repo, "update-ref", "HEAD", merged)
        p.pr["merge_commit_sha"] = merged
        p.add_commit(merged, p.tree, [p.base, second])
        verify(second == p.head)
    final = h.request(api)
    decision = dev.decision(final, "none")
    result = h.request(api + "/decision", decision)
    assert result["checks"][0]["decisions"][0]["decision"] == "none"
    assert h.request(api + "/decision", decision) == result
    assert h.request(f"state?review={run['id']}")["runs"][-1]["delivery"] == run["delivery"]
    print("✓ Pinned PR handoff, squash and two-parent integration, identity drift and integrated CI", flush=True)
