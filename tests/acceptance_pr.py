#!/usr/bin/python3 -I
"""Merged PR proof against the disposable repository in integration.py --acceptance-pr."""
import json
import os
from pathlib import Path
import shutil
import sys
import time


def fixture():
    root = Path(__file__).parent
    assert Path.cwd() == Path("/") and Path(os.environ["HOME"]) == root
    assert os.environ["GH_CONFIG_DIR"] == str(root / "gh")
    assert not ({"GH_TOKEN", "GITHUB_TOKEN", "SF_STATE", "GIT_DIR", "SF_DATABASE_URL",
                 "SSH_AUTH_SOCK", "CODEX_HOME"} & os.environ.keys())
    assert sys.argv[1:-1] == [
        "api", "--hostname", "github.com", "--method", "GET", "--include",
        "-H", "Accept: application/vnd.github+json", "-H", "X-GitHub-Api-Version: 2026-03-10",
    ]
    cfg = json.loads((root / "merge.json").read_text())
    prefix = f"/repos/{cfg['repo']}/"
    assert sys.argv[-1].startswith(prefix)
    path = sys.argv[-1][len(prefix):]
    log = root / "github.log"
    pulls = log.read_text().splitlines().count("pulls/42")
    with log.open("a") as out:
        print(path, file=out)
    case = cfg["case"]
    if case.startswith("finish_"):
        case = case[7:] if pulls >= 2 else "success"
    if case == "unavailable":
        sys.exit("PRIVATE_ERROR")
    sha, tree, base, repo = cfg["commit"], cfg["tree"], cfg["base"], cfg["repo"]
    head = cfg["alternate"] if case == "replaced" else cfg["head"]
    url = "https://api.github.com" + prefix
    wrong = "b" * 40
    print("HTTP/2.0 200 OK\r\nX-Private: PRIVATE_HEADER")
    if path == "pulls/42":
        if case == "wait" and pulls == 3:
            (root / "waiting").touch()
            while not (root / "release").exists():
                time.sleep(.01)
        if case == "changed" and pulls % 2:
            head = cfg["alternate"]
        row = {
            "id": 1234, "number": 43 if case == "number" else 42, "url": url + path,
            "title": "PRIVATE_TITLE", "body": "PRIVATE_PROMPT",
            "state": "open" if case == "open" else "closed",
            "merged": case not in {"open", "closed"}, "draft": False,
            "merge_commit_sha": head if case == "different_merge" else sha,
            "head": {"sha": head, "ref": "fix", "repo": {"full_name": "fork/app" if case == "fork" else repo}},
            "base": {"sha": sha if pulls and case == "advanced" else base, "ref": "main",
                     "repo": {"full_name": "other/app" if case == "foreign" else repo}},
        }
    elif path in {f"commits/{head}", f"commits/{sha}"}:
        src = path == f"commits/{head}"
        side = "source" if src else "integrated"
        parents = [base] if src else cfg["parents"]
        if case == side + "_parents":
            parents = [wrong]
        if case == side + "_tree":
            tree = wrong
        if case == side + "_url":
            url = url.replace(repo, "other/app")
        row = {"sha": head if src else sha, "url": url + path,
               "commit": {"message": "PRIVATE_MESSAGE", "tree": {"sha": tree}},
               "parents": [{"sha": p} for p in parents]}
    elif path == f"commits/{sha}/check-runs?filter=latest&per_page=100":
        test = cfg["test"]
        run = {"head_sha": head if case == "head_ci" else sha,
               "app": {"id": 11 if case == "issuer" else test["issuer"]},
               "id": 99, "name": test["name"], "url": url + "check-runs/99",
               "status": "completed", "conclusion": "failure" if case == "failure" else "success",
               "output": {"title": "PRIVATE_OUTPUT"}, "details_url": "PRIVATE_LINK"}
        runs = [] if case == "source" else [run]
        row = {"total_count": len(runs) + (case == "partial"), "check_runs": runs}
    elif path == f"commits/{sha}/statuses?per_page=100":
        if case == "truncated":
            print('Link: <PRIVATE_URL>; rel="next"')
        lint = cfg["test"] if case == "source" else cfg["lint"]
        row = [{"id": 100, "state": "success", "context": lint["name"],
                "creator": {"id": 12 if case == "creator" else lint["issuer"]},
                "url": url + "statuses/" + (head if case == "stale" else sha)}]
    else:
        raise AssertionError(path)
    print()
    print(json.dumps(row))


if __name__ == "__main__":
    fixture()


def child(h, tree, title, *parents):
    from git_handoff import git
    assert h.repo == h.state.parent / "calculator" and (h.repo / ".test-repository").is_file()
    return git(h.repo, "commit-tree", tree, "-m", title, *[x for p in parents for x in ("-p", p)]).decode()


def install(h, base, tree, commit):
    from github_pr import REPO, TESTS, LINT

    root = h.state.parent
    executable = Path(h.env["SF_GH"])
    assert executable in {root / "fixture-gh", root / "fixture-dependabot"} and not executable.is_symlink()
    shutil.copyfile(__file__, executable)
    executable.chmod(0o700)
    data = {"repo": REPO, "base": base, "tree": tree, "commit": commit, "parents": [base],
            "head": child(h, tree, "PR", base), "alternate": child(h, tree, "other PR", base),
            "test": TESTS, "lint": LINT}

    def scenario(case):
        (root / "github.log").write_text("")
        (root / "merge.json").write_text(json.dumps({**data, "case": case}))

    return data, scenario


def exercise(h, project, other):
    import acceptance as dev
    from git_handoff import git, snapshot
    from github_pr import REPO, TESTS, LINT

    root = h.state.parent
    log = root / "github.log"
    request = h.request
    settings = f"projects/{project['id']}/github"

    def policy(mode, *required):
        return request(settings, {**request(settings), "repository": REPO, "ci": mode, "required": required})

    policy("required", TESTS, LINT)
    # The PR here is the person's own; draft_pr.py has the server's.
    request(f"projects/{project['id']}/merge-settings", {"draft_prs": False})
    run = dev.approve(h, project)
    commit = dev.integrate(h, project, run)
    api = dev.endpoint(run)
    pr = f"runs/{run['id']}/github"
    preview = request(api)
    base, tree = preview["base"], preview["tree"]
    request(api, dev.packet(preview), status=400)
    request(api, dev.packet(preview, 42), remote=h.USER, status=404)
    stale = dev.packet(preview, 42)
    policy("advisory")
    request(api, stale, status=409)
    dev.start(h, run)
    local = dev.wait(h, run)
    assert local["merge"] is None and local["number"] is None and not log.exists()
    data, scenario = install(h, base, tree, commit)
    head, alternate = data["head"], data["alternate"]

    def check(case, passed=False):
        scenario(case)
        dev.start(h, run, 42)
        row = dev.wait(h, run, "passed" if passed else "blocked")
        assert row["current"] is passed and row["number"] == 42 and row["commit"] == data["commit"]
        merged = row["merge"]
        assert merged["ready"] is passed and merged["result"] and merged["checked_at"], (case, row)
        assert "PRIVATE_" not in json.dumps(row)
        if passed or case.startswith("finish_"):
            assert row["passed"] is True and merged["head"] in (None, head)
        else:
            assert row["passed"] is None
        history = request(api)["checks"]
        assert not any(c["current"] for c in history[1:])
        return merged

    policy("off")
    before = snapshot(h.repo)
    for case in ["open", "closed", "number", "fork", "foreign", "different_merge", "changed",
                 "source_tree", "source_parents", "source_url", "integrated_tree", "integrated_parents",
                 "integrated_url", "unavailable", "finish_replaced", "finish_unavailable"]:
        check(case)
    assert check("advanced", True)["ci"] == "off"
    reads = ["pulls/42", f"commits/{head}", f"commits/{commit}"]
    assert log.read_text().splitlines() == (reads + ["pulls/42"]) * 2
    assert snapshot(h.repo) == before
    print("✓ Merged PR, source and result trees and parents, changing head and interrupted reads.", flush=True)

    policy("advisory")
    assert check("failure", True)["checks"][0]["state"] == "failure"
    assert check("partial", True)["ci"] == "incomplete"
    policy("required", TESTS)
    for case in ["source", "issuer", "head_ci", "partial", "finish_failure"]:
        check(case)
    assert check("truncated", True)["ci"] == "incomplete"
    policy("required", LINT)
    assert check("partial", True)["ci"] == "incomplete"
    policy("required", TESTS, LINT)
    for case in ["creator", "stale", "truncated", "finish_partial"]:
        check(case)
    dev.settings(h, project, named=dev.EXTRA)
    success = check("success", True)
    integrated = request(api)["checks"][0]
    assert [c["label"] for c in integrated["checks"]] == ["Verification", "Tests", "Lint"]
    assert all(c["tree"] == tree and c["status"] == "passed" for c in integrated["checks"])
    assert "PRIVATE_TEST" not in json.dumps(integrated)
    assert success["head"] == head and success["ci"] == "complete"
    assert success["checks"] == [{**key, "required": True, "state": "success"} for key in [TESTS, LINT]]
    ci = [f"commits/{commit}/check-runs?filter=latest&per_page=100", f"commits/{commit}/statuses?per_page=100"]
    assert log.read_text().splitlines() == (reads + ci + ["pulls/42"]) * 2
    print("✓ Only explicit PR checks read GitHub. Selected CI binds to the integrated SHA before and after dev.", flush=True)

    scenario("wait")
    dev.start(h, run, 42)
    for _ in range(500):
        if (root / "waiting").exists():
            break
        time.sleep(.02)
    assert (root / "waiting").exists()
    pending = request(api)["checks"]
    assert not any(c["current"] or (c["merge"] and c["merge"]["ready"]) for c in pending)
    config = policy("off")
    (root / "release").touch()
    interrupted = dev.wait(h, run, "blocked")
    assert not interrupted["current"] and not interrupted["merge"]["ready"]

    scenario("open")
    previous = request(api)
    stored = request(pr, {"number": 42, "revision": config["revision"]})
    assert stored["receipt"]["ready"] and stored["receipt"]["head"] == head
    request(api, dev.packet(previous, 42), status=409)
    check("replaced")
    assert request(pr) == stored
    for second in [alternate, head]:
        data.update(commit=child(h, tree, "merge", base, second), parents=[base, second])
        git(h.repo, "update-ref", "HEAD", data["commit"])
        check("success", second == head)
    assert request(pr) == stored
    print("✓ Settings and prior PR drift invalidate proof. A normal merge must include the approved source.", flush=True)
