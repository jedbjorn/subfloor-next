#!/usr/bin/python3 -I
"""Deterministic gh fixture and host tests. Run via integration.py --github."""
from concurrent.futures import ThreadPoolExecutor
import fcntl
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

REPO = "example/calculator"
HEAD = "a" * 40
TESTS = {"name": "Tests", "source": "check", "issuer": 15368}
LINT = {"name": "Lint", "source": "status", "issuer": 24}


def install(h):
    executable = Path(h.env["SF_GH"])
    assert executable == h.state.parent / "fixture-gh" and not executable.is_symlink()
    if not executable.exists():
        shutil.copyfile(__file__, executable)
        executable.chmod(0o700)


def scenario(h, approved, case="success"):
    root = h.state.parent
    (root / "second").unlink(missing_ok=True)
    file = root / "github.json"
    file.write_text(json.dumps({"base": approved["base"], "tree": approved["tree"], "case": case}))
    return file


def fixture():
    root = Path(__file__).parent
    assert Path.cwd() == Path("/") and Path(os.environ["HOME"]) == root
    assert os.environ["GH_CONFIG_DIR"] == str(root / "gh")
    assert not ({"GITHUB_TOKEN", "SF_STATE", "PATH_EXTRA", "GIT_DIR",
                 "SF_DATABASE_URL", "SSH_AUTH_SOCK", "CODEX_HOME"} & os.environ.keys())
    # Record which variables arrived (names only, never values) and whether a
    # GH_TOKEN equals the test's expected fake token.
    args = sys.argv[1:]
    expected = root / "gh-token"
    token = os.environ.get("GH_TOKEN")
    with (root / "gh-env.log").open("a") as out:
        print(json.dumps({"api": args[:1] == ["api"], "names": sorted(os.environ),
                          "token_ok": token is not None and expected.exists() and token == expected.read_text()}),
              file=out)
    with (root / "github.log").open("a") as out:
        print(args[-1], file=out)
    if args == ["auth", "status", "--hostname", "github.com"]:
        return
    calls = root / "github-calls.log"
    if args == ["auth", "token", "--hostname", "github.com"]:
        with calls.open("a") as out:
            print("auth token github.com", file=out)
        if (root / "gh-signed-out").exists():
            print("You are not logged into any GitHub hosts.", file=sys.stderr)
            sys.exit(1)
        print((root / "gh-login-token").read_text())
        return
    if (root / "releases.json").exists() and releasing(root, args, calls):
        return
    method = args[4] if len(args) > 4 else ""
    write = method in ("POST", "PATCH", "PUT")
    assert args[:-1] == [
        "api", "--hostname", "github.com", "--method", method, "--include",
        *(["--input", "-"] if write else []),
        "-H", "Accept: application/vnd.github+json", "-H", "X-GitHub-Api-Version: 2026-03-10",
    ] and method in ("GET", "POST", "PATCH", "PUT", "DELETE")
    assert os.environ["GH_PROMPT_DISABLED"] == os.environ["GH_NO_UPDATE_NOTIFIER"] == "1"
    with calls.open("a") as out:
        print(method, args[-1], file=out)
    if host_pull(root, method, args[-1]):
        return
    prefix = f"/repos/{REPO}/"
    assert args[-1].startswith(prefix)
    path = args[-1][len(prefix):]
    url = "https://api.github.com" + prefix
    config = json.loads((root / "github.json").read_text())
    case = config["case"]
    if case == "unavailable":
        print("PRIVATE_TOKEN", file=sys.stderr)
        sys.exit(1)
    if case == "sleep":
        (root / "waiting").touch()
        while not (root / "release").exists():
            time.sleep(.01)
    if case == "large":
        print("x" * (4 * 1024 * 1024 + 1))
        return
    tree, base = config["tree"], config["base"]
    wrong = "b" * 40
    print("HTTP/2.0 200 OK\r\nX-Private: PRIVATE_HEADER")
    if path.startswith("pulls/"):
        number = int(path[6:])
        second = root / "second"
        if case == "vanished" and second.exists():
            sys.exit(1)
        head = wrong if case == "changed" and second.exists() else HEAD
        if case == "bad_sha":
            head = "../PRIVATE_TOKEN"
        second.touch()
        data = {
            "id": 1234, "number": number + (case == "wrong_number"),
            "title": "PRIVATE_TITLE", "body": "PRIVATE_PROMPT",
            "state": "closed" if case in {"merged", "closed"} else "open",
            "merged": case == "merged", "draft": case == "draft",
            "head": {"sha": head, "ref": "fix", "repo": {"full_name": "fork/calculator" if case == "fork" else REPO}},
            "base": {"sha": wrong if case == "moved" else base, "ref": "main",
                     "repo": {"full_name": "wrong/calculator" if case == "wrong_repo" else REPO}},
        }
    elif path == f"commits/{HEAD}":
        data = {"sha": wrong if case == "wrong_commit" else HEAD, "url": url + path,
                "commit": {"message": "PRIVATE_MESSAGE", "tree": {"sha": wrong if case == "wrong_tree" else tree}},
                "parents": [{"sha": wrong if case == "wrong_parent" else base}]}
        if case == "merge":
            data["parents"].append({"sha": wrong})
    elif path == f"commits/{HEAD}/check-runs?filter=latest&per_page=100":
        if case == "incomplete":
            print('Link: <PRIVATE_URL>; rel="next"')
        if case == "paged":
            print(f'Link: <{url}{path}&page=2>; rel="next"')
        run = {"head_sha": wrong if case == "old" else HEAD,
               "app": {"id": 11 if case == "different" else TESTS["issuer"]},
               "id": 99, "name": TESTS["name"], "url": url + "check-runs/99",
               "status": "in_progress" if case == "pending" else "completed",
               "conclusion": {"pending": None, "failure": "failure", "skip": "skipped"}.get(case, "success"),
               "output": {"title": "PRIVATE_TITLE"}, "details_url": "PRIVATE_LINK"}
        if case == "foreign":
            run["url"] = run["url"].replace(REPO, "other/repo")
        rows = [] if case == "missing" else [run]
        if case == "ambiguous":
            rows.append({**run, "id": 100, "url": url + "check-runs/100", "conclusion": "failure"})
        if case == "paged":
            rows = [{**run, "id": 200 + i, "name": f"Other {i}", "url": url + f"check-runs/{200 + i}"} for i in range(100)]
        data = {"total_count": len(rows) + (case in ("partial", "paged")), "check_runs": rows}
    elif path == f"commits/{HEAD}/check-runs?filter=latest&per_page=100&page=2":
        print(f'Link: <{url}commits/{HEAD}/check-runs?filter=latest&per_page=100&page=1>; rel="prev"')
        data = {"total_count": 101, "check_runs": [
            {"head_sha": HEAD, "app": {"id": TESTS["issuer"]}, "id": 99, "name": TESTS["name"],
             "url": url + "check-runs/99", "status": "completed", "conclusion": "success"}]}
    elif path == f"commits/{HEAD}/statuses?per_page=100":
        item = {"id": 102, "state": "failure" if case == "lint" else "success",
                "context": LINT["name"], "creator": {"id": LINT["issuer"], "login": "PRIVATE_LOGIN"},
                "url": url + "statuses/" + (wrong if case == "stale_status" else HEAD)}
        data = [item, {**item, "id": 101, "state": "pending"}]
        if case == "collision":
            data[1]["creator"] = {"id": 19}
        if case == "full":
            data *= 50
    else:
        raise AssertionError(path)
    print()
    print(json.dumps(data))


def releasing(root, args, calls):
    """Releases, their files and tags (releases.py). releases.json holds them
    and the faults to play, each once: a status per kind of call, an answer
    that gets lost after the work was done, an error instead of it ("late", or a dict with the seconds GitHub asks to wait),
    one that waits for the test, a file that arrives cut."""
    route, method = args[-1], args[4]
    api, uploads = f"/repos/{REPO}/", f"https://uploads.github.com/repos/{REPO}/releases/"
    kinds = [("list", "GET", r"releases\?per_page=100"), ("draft", "POST", "releases"),
             ("read", "GET", r"releases/(\d+)"), ("publish", "PATCH", r"releases/(\d+)"),
             ("delete", "DELETE", r"releases/(\d+)"), ("assets", "GET", r"releases/(\d+)/assets\?per_page=100"),
             ("download", "GET", r"releases/assets/(\d+)"), ("drop", "DELETE", r"releases/assets/(\d+)"),
             ("look", "GET", r"git/ref/tags/([\w.-]+)"), ("tag", "POST", "git/refs"),
             ("untag", "DELETE", r"git/refs/tags/([\w.-]+)")]
    if route.startswith(uploads):
        kind, found = "upload", re.fullmatch(r"(\d+)/assets\?name=([\w.%-]+)", route[len(uploads):])
        name = found.group(2).replace("%2B", "+")
        source = args[7]
        assert method == "POST" and args[:7] == ["api", "--hostname", "github.com", "--method", "POST", "--include", "--input"]
        assert args[8:-1] == ["-H", "Accept: application/vnd.github+json", "-H", "X-GitHub-Api-Version: 2026-03-10",
                              "-H", "Content-Type: application/octet-stream"], args
    else:
        if not route.startswith(api):
            return False
        for kind, verb, rule in kinds:
            found = re.fullmatch(rule, route[len(api):])
            if found and verb == method:
                break
        else:
            return False
        accept = "application/octet-stream" if kind == "download" else "application/vnd.github+json"
        assert args[5:-1] == [*(["--include"] if kind != "download" else []),
                              *(["--input", "-"] if kind in ("draft", "tag", "publish") else []),
                              "-H", "Accept: " + accept, "-H", "X-GitHub-Api-Version: 2026-03-10"], args
    with calls.open("a") as out:
        print(method, route, file=out)
    remote = root / "remote" / f"{REPO}.git"

    def git(*command):
        return subprocess.run(["git", "--git-dir", str(remote), *command], capture_output=True, text=True)

    def say(status, data=None, head=""):
        sys.stdout.write(f"HTTP/2.0 {status} X\r\n{head}\r\n" + ("" if data is None else json.dumps(data)))
        sys.stdout.flush()
        if status >= 400:
            print(f"gh: HTTP {status}", file=sys.stderr)
            sys.exit(1)

    store = root / "releases.json"
    with (root / "releases.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        state = json.loads(store.read_text())
        fault = state["faults"].pop(kind, None)
        if isinstance(fault, list):
            # One fault per call, in turn.
            state["faults"].update({kind: fault[1:]} if fault[1:] else {})
            fault = fault[0]

        def save():
            store.write_text(json.dumps(state))
        save()
        if isinstance(fault, int):
            say(fault, {"message": "Resource not accessible by integration" if fault in (403, 404) else "Validation Failed"})
        releases, assets = state["releases"], state["assets"]
        body = json.loads(sys.stdin.read()) if kind in ("draft", "tag", "publish") else None
        id = found.group(1) if found.groups() else None
        release = next((r for r in releases if str(r["id"]) == id), None)
        own = [a for a in assets if a["release"] == (release or {}).get("id")]
        shown = lambda a: {k: a[k] for k in ("id", "name", "size", "state", "digest")}
        files = root / "release-files"
        status, data, head = 200, None, ""
        if kind == "list":
            data = releases
        elif kind == "draft":
            assert set(body) == {"tag_name", "target_commitish", "name", "body", "draft", "prerelease"}, body
            assert body["draft"] is True and git("cat-file", "-e", body["target_commitish"]).returncode == 0
            data = {"id": 100 + len(calls.read_text().splitlines()), "html_url": f"https://github.com/{REPO}/releases/tag/untagged", **body}
            releases.append(data)
            status = 201
        elif kind in ("read", "publish", "delete", "assets", "upload") and release is None:
            status, data = 404, {"message": "Not Found"}
        elif kind == "read":
            data = release
        elif kind == "publish":
            assert body == {"draft": False, "make_latest": "legacy"}, body
            # As the real one makes a missing tag itself, seeing it here means the server came first.
            assert git("rev-parse", "-q", "--verify", "refs/tags/" + release["tag_name"]).returncode == 0
            release.update(draft=False, html_url=f"https://github.com/{REPO}/releases/tag/{release['tag_name']}")
            state["published_with"] = sorted(a["name"] for a in own)
            data = release
        elif kind == "delete":
            assert release["draft"], "a published release was deleted"
            releases.remove(release)
            state["assets"] = [a for a in assets if a not in own]
            status = 204
        elif kind == "assets":
            data = [shown(a) for a in own]
        elif kind == "upload":
            if any(a["name"] == name for a in own):
                status, data = 422, {"message": "Validation Failed"}
            else:
                assert release["draft"], "a file was added to a published release"
                content = Path(source).read_bytes()
                kept = content[:len(content) // 2] if fault == "cut" else content
                data = {"id": 9000 + len(calls.read_text().splitlines()), "release": release["id"], "name": name,
                        "size": len(kept), "state": "starter" if fault == "cut" else "uploaded",
                        "digest": "sha256:" + hashlib.sha256(kept).hexdigest()}
                files.mkdir(exist_ok=True)
                (files / str(data["id"])).write_bytes(kept)
                assets.append(data)
                status, data = (502, {"message": "Bad Gateway"}) if fault == "cut" else (201, shown(data))
        elif kind == "drop":
            assert any(str(a["id"]) == id and next(r for r in releases if r["id"] == a["release"])["draft"] for a in assets)
            state["assets"] = [a for a in assets if str(a["id"]) != id]
            status = 204
        elif kind == "look":
            at = git("rev-parse", "-q", "--verify", "refs/tags/" + id)
            status, data = (404, {"message": "Not Found"}) if at.returncode else (
                200, {"ref": "refs/tags/" + id, "object": {"type": "commit", "sha": at.stdout.strip()}})
        elif kind == "tag":
            assert set(body) == {"ref", "sha"} and body["ref"].startswith("refs/tags/"), body
            # Only ever a new one: Git's "must not exist yet".
            made = git("update-ref", body["ref"], body["sha"], "0" * 40)
            status, data = (422, {"message": "Reference already exists"}) if made.returncode else (201, {"ref": body["ref"]})
        elif kind == "untag":
            published = [r for r in releases if r["tag_name"] == id and not r["draft"]]
            assert not published, "the tag of a published release was deleted"
            git("update-ref", "-d", "refs/tags/" + id)
            status = 204
        if fault == "late":
            status, data = 502, {"message": "Bad Gateway"}
        if isinstance(fault, dict):
            status, data, head = 429, {"message": "Too many requests"}, f"Retry-After: {fault['after']}\r\n"
        save()
    if kind == "download":
        if fault == "broken":
            print("gh: Bad Gateway (HTTP 502)", file=sys.stderr)
            sys.exit(1)
        content = (files / id).read_bytes()
        sys.stdout.buffer.write(content[::-1] if fault == "wrong" else content)
        return True
    if fault == "lost":
        print("error connecting to api.github.com", file=sys.stderr)
        sys.exit(1)
    if fault == "pause":
        (root / "release-paused").touch()
        while (root / "release-paused").exists():
            time.sleep(.01)
    if fault == "hang":
        (root / "release-held").touch()
        while (root / "releases.json").exists():
            time.sleep(.05)
        sys.exit(1)
    say(status, data, head)
    return True


def host_pull(root, method, route):
    """The repository and the host's own pull requests (git_push.py): the
    file:// stand-in for GitHub holds the branches, pulls.json the PRs."""
    pulls = root / "pulls.json"
    remote = root / "remote" / f"{REPO}.git"
    if (root / "github-down").exists():
        print("error connecting to api.github.com", file=sys.stderr)
        sys.exit(1)
    if (root / "gh-no-login").exists():
        print("To get started with GitHub CLI, please run:  gh auth login", file=sys.stderr)
        sys.exit(4)
    # The repositories this sign-in may push to (git_status.py).
    named = re.fullmatch(r"/repos/([\w-]+/[\w.-]+)", route)
    if named and (root / "can-push.json").exists():
        assert method == "GET"
        name = json.loads((root / "can-push.json").read_text()).get(named.group(1).lower())
        if name is None:
            answer(404, {}, {"message": "Not Found"})
        else:
            answer(200, {}, {"id": 1, "full_name": name or named.group(1), "default_branch": "main", "private": True,
                             "url": f"https://api.github.com/repos/{name}", "permissions": {"push": bool(name), "pull": True}})
        return True
    listed = json.loads(pulls.read_text()) if pulls.exists() else []
    for pull in listed:
        # A PR's head is its branch: a later push moves it.
        tip = subprocess.run(["git", "--git-dir", str(remote), "rev-parse", "--verify", "-q",
                              "refs/heads/" + pull["head"]["ref"]], capture_output=True, text=True)
        if pull["state"] == "open" and tip.returncode == 0:
            pull["head"]["sha"] = tip.stdout.strip()
    if route == f"/repos/{REPO}":
        assert method == "GET"
        data = {"id": 1, "full_name": REPO, "url": f"https://api.github.com/repos/{REPO}",
                "default_branch": "main", "private": not (root / "github-public").exists()}
        if (root / "read-only").exists():
            data["permissions"] = {"admin": False, "push": False, "pull": True}
        print("HTTP/2.0 200 OK\r\n")
        print(json.dumps(data))
        return True

    def hold(when):
        # Never answers, for a server that stops around opening the PR.
        if (root / ("pull-hold-" + when)).exists():
            (root / "pull-held").touch()
            while True:
                time.sleep(.02)

    head = f"/repos/{REPO}/pulls?head=example:"
    if route.startswith(head):
        assert method == "GET"
        branch, query = route[len(head):].split("&", 1)
        assert query == "state=open&per_page=10" and branch.startswith("sf/")
        print("HTTP/2.0 200 OK\r\n")
        print(json.dumps([p for p in listed if p["head"]["ref"] == branch and p["state"] == "open"]))
        return True
    if route == f"/repos/{REPO}/pulls" and method == "POST":
        body = json.loads(sys.stdin.read())
        assert set(body) == {"title", "head", "base", "body", "draft", "maintainer_can_modify"}, body
        with (root / "pull-tries.log").open("a") as out:
            print(json.dumps({"head": body["head"], "draft": body["draft"]}), file=out)
        refusal = root / "draft-refusal.json"  # GitHub's 422 to a draft PR (draft_pr.py)
        if body["draft"] and refusal.exists():
            print("HTTP/2.0 422 Unprocessable Entity\r\n")
            print(refusal.read_text())
            print("gh: HTTP 422", file=sys.stderr)
            sys.exit(1)
        assert (body["draft"] is True or (root / "ordinary-pulls").exists()) and body["maintainer_can_modify"] is False and body["base"] == "main"
        found = subprocess.run(["git", "--git-dir", str(remote), "rev-parse", "--verify", "-q",
                                "refs/heads/" + body["head"]], capture_output=True, text=True)
        if found.returncode or any(p["head"]["ref"] == body["head"] and p["state"] == "open" for p in listed):
            print("HTTP/2.0 422 Unprocessable Entity\r\n")
            print(json.dumps({"message": "Validation Failed"}))
            sys.exit(1)
        hold("before")
        counter = root / "pull-counter"
        number = int(counter.read_text()) + 1 if counter.exists() else 7
        counter.write_text(str(number))
        repo = {"full_name": REPO}
        main = subprocess.run(["git", "--git-dir", str(remote), "rev-parse", "refs/heads/main"],
                              capture_output=True, text=True).stdout.strip()
        pull = {"id": 9000 + number, "node_id": f"PR_fixture{number}", "number": number, "state": "open",
                "url": f"https://api.github.com/repos/{REPO}/pulls/{number}",
                "draft": body["draft"], "title": body["title"], "body": body["body"],
                "head": {"ref": body["head"], "sha": found.stdout.strip(), "repo": repo},
                "base": {"ref": "main", "sha": main, "repo": repo}}
        pulls.write_text(json.dumps(listed + [pull]))
        hold("after")
        print("HTTP/2.0 201 Created\r\n")
        print(json.dumps(pull))
        return True
    if method == "PATCH":
        found = re.fullmatch(rf"/repos/{REPO}/pulls/(\d+)", route)
        body = json.loads(sys.stdin.read())
        assert found and set(body) == {"body"}, (route, body)
        with (root / "watch.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            stored = json.loads(pulls.read_text())
            pull = next(p for p in stored if str(p["number"]) == found.group(1))
            pull["body"] = body["body"]
            pulls.write_text(json.dumps(stored))
        answer(200, {}, pull)
        return True
    if merging(root, method, route, listed, pulls, remote):
        return True
    if (root / "ci.json").exists() and scripted_ci(root, method, route, listed, remote):
        return True
    number = re.fullmatch(rf"/repos/{REPO}/pulls/(\d+)", route)
    commit = re.fullmatch(rf"/repos/{REPO}/commits/([0-9a-f]{{40}})/(check-runs|statuses)\?"
                          r"(filter=latest&per_page=100|per_page=100)", route)
    script = root / "watch.json"
    if (number or commit) and (pulls.exists() or script.exists()):
        assert method == "GET"
        watched(root, listed, script, number, commit, route)
        return True
    assert method == "GET", route
    return False


def open_pulls(root, body, listed):
    """The one question about a repository's open pull requests: those of
    pulls.json, and what open-pulls.json has by repository."""
    assert "mutation" not in body["query"] and set(body["variables"]) == {"owner", "name"}, body
    name = body["variables"]["owner"] + "/" + body["variables"]["name"]
    nodes = [{"number": p["number"], "title": p["title"], "isDraft": p["draft"], "headRefOid": p["head"]["sha"],
              "mergeStateStatus": "UNKNOWN", "author": {"login": "example"}, "statusCheckRollup": None,
              "latestOpinionatedReviews": {"nodes": []}} for p in listed if p["state"] == "open" and name == REPO]
    extra = root / "open-pulls.json"
    more = json.loads(extra.read_text()).get(name, {}) if extra.exists() else {}
    if more.get("error"):
        print("HTTP/2.0 200 OK\r\n")
        print(json.dumps({"data": {"repository": None}, "errors": [{"type": more["error"], "message": "no"}]}))
        print("gh: no", file=sys.stderr)
        sys.exit(1)
    nodes += more.get("nodes", [])
    print("HTTP/2.0 200 OK\r\n")
    print(json.dumps({"data": {"repository": {"nameWithOwner": name, "pullRequests": {
        "totalCount": len(nodes) + more.get("beyond", 0), "nodes": nodes}}}}))


def merging(root, method, route, listed, pulls, remote):
    """The host's merge (merge.py): mark ready, merge by squash with the
    expected head, delete its sf/ branch, and the commits it reads back.
    merge.json may refuse (review, rule) or hold the answer after merging."""
    def git(*args, **kwargs):
        return subprocess.run(["git", "--git-dir", str(remote), *args], capture_output=True, text=True,
                              **kwargs)

    def reply(status, data=None):
        reasons = {200: "OK", 204: "No Content", 404: "Not Found", 405: "Method Not Allowed",
                   409: "Conflict", 422: "Unprocessable Entity"}
        sys.stdout.write(f"HTTP/2.0 {status} {reasons[status]}\r\n\r\n")
        if data is not None:
            sys.stdout.write(json.dumps(data) + "\n")
        sys.stdout.flush()
        if status >= 400:
            print(f"gh: {reasons[status]} (HTTP {status})", file=sys.stderr)
            sys.exit(1)

    config = json.loads((root / "merge.json").read_text()) if (root / "merge.json").exists() else {}
    if route == "graphql":
        assert method == "POST"
        body = json.loads(sys.stdin.read())
        if body["query"].startswith("query("):
            open_pulls(root, body, listed)
            return True
        assert set(body) == {"query", "variables"} and set(body["variables"]) == {"id"}, body
        assert body["query"].startswith("mutation($id:ID!){markPullRequestReadyForReview(")
        with (root / "watch.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            listed = json.loads(pulls.read_text())
            pull = next(p for p in listed if p.get("node_id") == body["variables"]["id"])
            pull["draft"] = False
            pulls.write_text(json.dumps(listed))
        reply(200, {"data": {"markPullRequestReadyForReview": {"pullRequest": {
            "number": pull["number"], "isDraft": False, "repository": {"nameWithOwner": REPO}}}}})
        return True
    found = re.fullmatch(rf"/repos/{REPO}/pulls/(\d+)/merge", route)
    if found:
        assert method == "PUT"
        body = json.loads(sys.stdin.read())
        assert set(body) == {"sha", "merge_method", "commit_title", "commit_message"} and body["merge_method"] == "squash", body
        with (root / "watch.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            listed = json.loads(pulls.read_text())
            pull = next(p for p in listed if str(p["number"]) == found.group(1))
            script = root / "watch.json"
            plan = json.loads(script.read_text()) if script.exists() else {}
            tip = git("rev-parse", "--verify", "-q", "refs/heads/" + pull["head"]["ref"]).stdout.strip()
            head = plan.get(found.group(1), {}).get("head") or tip or pull["head"]["sha"]
            pull["head"]["sha"] = head
            with (root / "merge-calls.log").open("a") as out:
                print(json.dumps({"number": pull["number"], "sha": body["sha"], "title": body["commit_title"]}),
                      file=out)
            refuse = config.get("refuse")
            if pull.get("merged"):
                reply(405, {"message": "Pull Request is not mergeable"})
            if refuse == "review":
                reply(405, {"message": "At least 1 approving review is required by reviewers with write access."})
            if refuse == "rule":
                reply(405, {"message": "Repository rule violations found\n\nCommits must have verified signatures.\n"})
            if pull.get("draft"):
                reply(405, {"message": "Pull Request is still a draft"})
            if body["sha"] != head:
                reply(409, {"message": "Head branch was modified. Review and try the merge again."})
            parent = git("rev-parse", "refs/heads/main").stdout.strip()
            # A squash merges both sides since they parted, as GitHub does.
            joined = git("merge-tree", "--write-tree", "--allow-unrelated-histories", parent, head)
            if joined.returncode:
                reply(405, {"message": "Pull Request is not mergeable"})
            tree = joined.stdout.split()[0]
            people = {"GIT_AUTHOR_NAME": "GitHub", "GIT_AUTHOR_EMAIL": "noreply@github.invalid",
                      "GIT_COMMITTER_NAME": "GitHub", "GIT_COMMITTER_EMAIL": "noreply@github.invalid"}
            sha = git("commit-tree", tree, "-p", parent, "-m", body["commit_title"], "-m", body["commit_message"],
                      env={**os.environ, **people}).stdout.strip()
            assert git("update-ref", "refs/heads/main", sha, parent).returncode == 0
            pull.update(state="closed", merged=True, merge_commit_sha=sha, draft=False,
                        merged_at="2026-12-22T10:00:00Z")
            pulls.write_text(json.dumps(listed))
        if config.get("hold"):
            # Merged on GitHub; the answer never reaches a server stopped now.
            (root / "merge-held").touch()
            while not (root / "merge-release").exists():
                time.sleep(.02)
            sys.exit(1)
        reply(200, {"sha": sha, "merged": True, "message": "Pull Request successfully merged"})
        return True
    found = re.fullmatch(rf"/repos/{REPO}/git/refs/heads/(.+)", route)
    if found:
        assert method == "DELETE" and found.group(1).startswith("sf/"), route
        with (root / "deleted-refs.log").open("a") as out:
            print(found.group(1), file=out)
        if git("update-ref", "-d", "refs/heads/" + found.group(1),
               git("rev-parse", "--verify", "-q", "refs/heads/" + found.group(1)).stdout.strip() or "x").returncode:
            reply(422, {"message": "Reference does not exist"})
        reply(204)
        return True
    found = re.fullmatch(rf"/repos/{REPO}/commits/([0-9a-f]{{40}})", route)
    if found and remote.exists():
        assert method == "GET"
        raw = git("cat-file", "commit", found.group(1))
        if raw.returncode:
            return False
        lines = raw.stdout.split("\n\n", 1)[0].splitlines()
        tree = next(l.split()[1] for l in lines if l.startswith("tree "))
        parents = [l.split()[1] for l in lines if l.startswith("parent ")]
        url = f"https://api.github.com/repos/{REPO}/commits/{found.group(1)}"
        answer(200, {}, {"sha": found.group(1), "url": url, "commit": {"tree": {"sha": tree}, "message": "x"},
                         "parents": [{"sha": p} for p in parents]})
        return True
    return False


def scripted_ci(root, method, route, listed, remote):
    """CI by commit (draft_pr.py). ci.json gives check runs per commit, or by
    how many of the host's commits are on the base ("rounds", "0" the base
    itself), and the job logs by check name. No checks are listed for a
    commit it does not name."""
    assert method == "GET", route
    config = json.loads((root / "ci.json").read_text())

    def git(*args):
        return subprocess.run(["git", "--git-dir", str(remote), *args], capture_output=True, text=True)

    def checks(sha):
        if sha in config.get("commits", {}):
            return config["commits"][sha]
        # Or by what the commit holds: a file it has, one it lacks (parallel.py).
        for has, lacks, found in config.get("files", []):
            names = git("ls-tree", "--name-only", sha).stdout.split()
            if has in names and lacks not in names:
                return found
        names = subprocess.run(["git", "--git-dir", str(remote), "log", "--first-parent", "--format=%cn", sha],
                               capture_output=True, text=True).stdout.splitlines()
        own = next((i for i, name in enumerate(names) if name != "Subfloor Next"), len(names))
        return config.get("rounds", {}).get(str(own), [])

    url = f"https://api.github.com/repos/{REPO}/"
    found = re.fullmatch(rf"/repos/{REPO}/pulls/(\d+)", route)
    if found:
        pull = next(p for p in listed if str(p["number"]) == found.group(1))
        head = git("rev-parse", "--verify", "-q", "refs/heads/" + pull["head"]["ref"]).stdout.strip()
        apart = head and git("merge-tree", "--write-tree", "refs/heads/main", head).returncode
        answer(200, {}, {"merged": False, "mergeable_state": "dirty" if apart else "clean", **pull})
        return True
    found = re.fullmatch(rf"/repos/{REPO}/commits/([0-9a-f]{{40}})/(check-runs|statuses)\?.*", route)
    if found:
        sha = found.group(1)
        if found.group(2) == "statuses":
            answer(200, {}, [])
            return True
        runs = [{"id": 500 + i, "name": c["name"], "head_sha": sha,
                 "app": {"id": TESTS["issuer"], "slug": c.get("app", "github-actions")},
                 "url": url + f"check-runs/{500 + i}", "status": c["status"], "conclusion": c["conclusion"]}
                for i, c in enumerate(checks(sha))]
        answer(200, {}, {"total_count": len(runs), "check_runs": runs})
        return True
    found = re.fullmatch(rf"/repos/{REPO}/actions/jobs/(\d+)/logs", route)
    if found:
        sys.stdout.write("HTTP/2.0 200 OK\r\nContent-Type: text/plain\r\n\r\n" + config["log"])
        return True
    found = re.fullmatch(rf"/repos/{REPO}/check-runs/(\d+)(/annotations\?per_page=100)?", route)
    if found:
        answer(200, {}, [{"path": "src/add.ts", "start_line": 4, "message": "unused name"}] if found.group(2) else
               {"id": int(found.group(1)), "output": {"title": "1 problem", "summary": config["log"], "text": None}})
        return True
    return False


REASONS = {200: "OK", 401: "Unauthorized", 403: "Forbidden", 404: "Not Found", 429: "Too Many Requests",
           500: "Internal Server Error", 502: "Bad Gateway", 504: "Gateway Timeout"}


def answer(status, headers, data):
    """Like gh api --include: status line and headers, then the body. An
    HTTP error still prints both and exits 1."""
    sys.stdout.write(f"HTTP/2.0 {status} {REASONS.get(status, 'Status')}\r\n")
    for key, value in headers.items():
        sys.stdout.write(f"{key}: {value}\r\n")
    sys.stdout.write("\r\n" + json.dumps(data) + "\n")
    sys.stdout.flush()
    if status != 200:
        print(f"gh: {REASONS.get(status, 'Error')} (HTTP {status})", file=sys.stderr)
        sys.exit(1)


def watched(root, listed, script, number, commit, route):
    """The PR watcher's reads (pr_watch.py). watch.json scripts each PR as a
    list of steps; every read of pulls/N takes the next step and the last one
    repeats. Check runs and statuses answer from the step of the PR whose
    last-read head they name. Without a script, the stored PR as opened."""
    with (root / "watch.lock").open("a") as lock:
        # The test rewrites the script between reads; never lose its write.
        fcntl.flock(lock, fcntl.LOCK_EX)
        plan = json.loads(script.read_text()) if script.exists() else {}
        step, pull = advance(plan, script, listed, number, commit)
        # When, what and the status it gets, written under the same lock.
        status = (step or {}).get("status" if number else commit.group(2) + "_status", 200)
        with (root / "watch-calls.log").open("a") as out:
            print(f"{time.time():.3f} {status} {route}", file=out)
    respond(listed, number, commit, step, pull)


def advance(plan, script, listed, number, commit):
    """The step this read answers from, and the head it names."""
    if number:
        key = number.group(1)
        pull = next((p for p in listed if str(p["number"]) == key), None)
        entry = plan.get(key)
        if entry is None:
            return None, pull
        steps, at = entry["steps"], entry.get("at", 0)
        step = steps[min(at, len(steps) - 1)]
        head = step.get("head", pull["head"]["sha"])
        entry.update(at=at + 1, current=step, head=head)
        script.write_text(json.dumps(plan))
        return step, pull
    head = commit.group(1)
    return next((e["current"] for e in plan.values() if e.get("head") == head and "current" in e), {}), None


def respond(listed, number, commit, step, pull):
    if number:
        if step is None:
            answer(200, {}, pull) if pull else answer(404, {}, {"message": "Not Found"})
            return
        head = step.get("head", pull["head"]["sha"])
        if step.get("status", 200) != 200:
            answer(step["status"], step.get("headers", {}), {"message": "PRIVATE_ERROR"})
            return
        state = "merged" if pull.get("merged") else step.get("state", "open")
        merged = state == "merged"
        data = {**pull, "state": "closed" if state in ("closed", "merged") else "open", "merged": merged,
                "merged_at": "2026-12-22T10:00:00Z" if merged else None,
                "draft": False if merged else step.get("draft", pull["draft"]), "mergeable_state": step.get("mergeable", "unknown"),
                "head": {**pull["head"], "sha": head}, "title": step.get("title", "PRIVATE_TITLE"),
                "body": pull["body"]}
        answer(200, {}, data)
        return
    head, kind = commit.group(1), commit.group(2)
    failure = step.get(kind + "_status", 200)
    if failure != 200:
        answer(failure, {}, {"message": "PRIVATE_ERROR"})
        return
    url = f"https://api.github.com/repos/{REPO}/"
    if kind == "check-runs":
        runs = []
        for i, c in enumerate(step.get("checks", [])):
            id = c.get("id", 100 + i)
            runs.append({"id": id, "name": c["name"], "head_sha": head, "app": {"id": c.get("app", TESTS["issuer"])},
                         "url": url + f"check-runs/{id}", "status": c.get("status", "completed"),
                         "conclusion": c.get("conclusion"), "output": {"title": "PRIVATE_TITLE"}})
        answer(200, {}, {"total_count": len(runs), "check_runs": runs})
    else:
        answer(200, {}, [{"id": 200 + i, "state": s["state"], "context": s["context"],
                          "creator": {"id": s.get("creator", LINT["issuer"])}, "url": url + "statuses/" + head}
                         for i, s in enumerate(step.get("statuses", []))])


if __name__ == "__main__":
    fixture()


def exercise(h, project, other):
    request = h.request
    root = h.state.parent
    log = root / "github.log"
    path = "projects/" + project["id"]
    settings = path + "/github"
    member = path + "/members"
    empty = {"repository": "", "ci": "off", "required": [], "revision": 0}
    default = {**empty, "can_edit": True, "can_bind": True}
    assert request(settings) == request("projects/" + other["id"] + "/github") == default
    request("projects/" + other["id"] + "/github", remote=h.USER, status=404)
    # This suite scripts every read of GitHub: automatic drafts have their own (draft_pr.py).
    request(path + "/merge-settings", {"draft_prs": False})
    binding = {**empty, "repository": REPO}
    request(settings, binding, remote=h.USER, status=403)
    request(settings, binding, remote=h.OWNER, status=403)
    for invalid in ["http://x/y", "x/y/z", "/repo", "../project", "x/..", "x/y?x", "-flag/input",
                    "owner./repo", "a" * 40 + "/repo", "a/b%2Fc", "a/b\n", "a/{owner}"]:
        request(settings, {**binding, "repository": invalid}, status=400)
    for invalid in [[], [TESTS] * 2, [{**TESTS, "issuer": 0}], [{**TESTS, "name": "\u202e"}]]:
        request(settings, {**binding, "ci": "required", "required": invalid}, status=400)
    editor = {"provider": "codex", "workload": "medium"}
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}
    turn = {"prompt": "Correct addition", "kind": "build", "selection": editor, "reviewer": reviewer}
    run = h.wait_for(request(path + "/runs", turn), "verified")
    direct = h.wait_for(request(path + "/runs", {**turn, "reviewer": None}), "verified")
    approved = run["delivery"]["rounds"][-1]
    run_path = "runs/" + run["id"]
    endpoint = run_path + "/github"
    initial = request(endpoint)
    assert initial == {"settings": default, "base": approved["base"], "tree": approved["tree"],
                       "receipt": None, "previous": None}
    request(endpoint, {"number": 42, "revision": 0}, status=400)
    request(endpoint, remote=h.USER, status=404)
    request("runs/" + direct["id"] + "/github", status=404)
    config = request(settings, binding)
    assert config == {**default, "repository": REPO, "revision": 1}
    request(settings, binding, status=409)
    request(endpoint, {"revision": 1, "number": 0}, status=400)
    request(endpoint, {"revision": 1, "number": 42, "head": HEAD}, status=422, raw=True)
    assert not log.exists()
    print("✓ GitHub and CI start off. Access, settings, approval and input checks precede any CLI use.", flush=True)

    def args(number=42, data=None):
        data = data or request(endpoint)
        return {"number": number, "revision": data["settings"]["revision"],
                "expected": (data["receipt"] or {}).get("id")}

    def check(case, result="match", ready=False, number=42):
        scenario(h, approved, case)
        data = request(endpoint, args(number))
        assert request(endpoint) == data and "PRIVATE_" not in json.dumps(data)
        receipt = data["receipt"]
        assert receipt["result"] == result and receipt["ready"] is ready, (case, receipt)
        assert not receipt["stale"] and receipt["checked_ms"] > 0
        return receipt

    def policy(mode, keys=None, remote=None):
        return request(settings, {**request(settings), "ci": mode, "required": keys or []}, remote=remote)

    match = check("success", ready=True)
    assert (match["tree"], match["base"], match["head"]) == (approved["tree"], approved["base"], HEAD)
    assert match["ci"] == "off" and not match["checks"]
    assert log.read_text().splitlines() == [f"/repos/{REPO}/{path}" for path in
                                            ["pulls/42", f"commits/{HEAD}", "pulls/42"]]
    request(endpoint, {"number": 13, "revision": 1}, status=409)
    check("unavailable", "unavailable", number=13)
    previous = request(endpoint)["previous"]
    assert previous["id"] == match["id"] and previous["stale"] and not previous["ready"]
    for case in ["draft", "closed", "merged", "fork", "wrong_tree", "wrong_parent", "changed"]:
        check(case, case)
    check("merge", "wrong_parent")
    check("moved", "base_moved")
    for case in ["bad_sha", "wrong_commit", "wrong_number", "wrong_repo", "vanished", "large"]:
        check(case, "unavailable")
    assert "/check-runs" not in log.read_text() and "/statuses" not in log.read_text()
    assert "PRIVATE_" not in log.read_text()
    print("✓ Exact PR head, approved tree and single parent, state, drift, replacement and failure receipts.", flush=True)

    # A project's vault `github` token reaches only that project's gh child.
    env_log, expected = root / "gh-env.log", root / "gh-token"
    first, second, foreign = ("ghp_test_project_first_0123", "ghp_test_project_second_456",
                              "ghp_test_other_project_7890")

    def calls():
        seen = [json.loads(line) for line in env_log.read_text().splitlines()] if env_log.exists() else []
        seen = [c for c in seen if c["api"]]
        env_log.unlink(missing_ok=True)
        assert seen
        assert all(not ({"GITHUB_TOKEN"} & set(c["names"])) for c in seen)
        return seen

    def without_token():
        check("success", ready=True)
        return all("GH_TOKEN" not in c["names"] and not c["token_ok"] for c in calls())

    def with_token(value):
        expected.write_text(value)
        check("success", ready=True)
        return all("GH_TOKEN" in c["names"] and c["token_ok"] for c in calls())

    env_log.unlink(missing_ok=True)
    assert without_token()
    request("vault/entries", {"name": "GitHub", "kind": "github", "value": foreign, "project_id": other["id"]})
    assert without_token()
    token = request("vault/entries", {"name": "GitHub", "kind": "github", "value": first,
                                      "project_id": project["id"]})
    assert with_token(first)
    listed = request("vault?project=" + project["id"])["entries"]
    assert next(e for e in listed if e["id"] == token["id"])["last_used_at"]
    request(f"vault/entries/{token['id']}/rotate", {"value": second, "version": 1})
    expected.write_text(first)
    check("success", ready=True)
    assert all("GH_TOKEN" in c["names"] and not c["token_ok"] for c in calls())
    assert with_token(second)
    key, aside = h.state / "vault.key", root / "vault.key.aside"
    h.stop()
    key.rename(aside)
    h.launch()
    assert request("vault")["state"] == "locked"
    assert without_token()
    h.stop()
    aside.rename(key)
    h.launch()
    assert with_token(second)
    expected.unlink()
    for value in (first, second, foreign):
        assert value not in log.read_text()
    print("✓ A project's GitHub token feeds only its own gh reads, follows rotation and falls back when locked.",
          flush=True)

    request(member, {"role": "admin", "login": h.USER})
    request(settings, {**config, "repository": "other/repo", "can_bind": True}, remote=h.USER, status=403)
    assert not policy("advisory", remote=h.USER)["can_bind"]
    check("failure", ready=True)
    policy("required", [TESTS])
    stale = request(endpoint)["receipt"]
    assert stale["stale"] and not stale["ready"]
    for case in ["pending", "failure", "missing", "ambiguous", "different", "old", "skip", "foreign", "incomplete", "partial"]:
        row = check(case)
        first = row["checks"][0]
        expected = case if case in {"pending", "failure", "missing", "ambiguous"} else (
            "missing" if case == "different" else "unknown")
        assert first == {**TESTS, "state": expected, "required": True}, (case, row)
    # The hundred-and-first check is on the second page.
    assert check("paged", ready=True)["checks"][0] == {**TESTS, "state": "success", "required": True}
    assert check("lint", ready=True)["checks"][1]["state"] == "failure"
    policy("required", [TESTS, LINT])
    for case in ["lint", "collision", "stale_status"]:
        check(case)
    check("full", ready=True)
    success = check("success", ready=True)
    assert all(c["required"] and c["state"] == "success" for c in success["checks"])
    assert "PRIVATE_" not in h.sql("SELECT * FROM github_receipts")
    assert request(run_path + "/bundle", raw=True)[1].startswith(b"# v2 git bundle")
    print("✓ Latest commit statuses and workflow checks pinned to the head, repository and issuer. Only selected CI blocks.", flush=True)

    # Keep one read in flight during a replacement, policy change and revocation.
    waiting, release = root / "waiting", root / "release"

    def pause(pool, url=endpoint, remote=None, status=409):
        waiting.unlink(missing_ok=True)
        release.unlink(missing_ok=True)
        scenario(h, approved, "sleep")
        body = args(data=request(url, remote=remote))
        task = pool.submit(request, url, body, remote=remote, status=status)
        for _ in range(100):
            if waiting.exists():
                break
            time.sleep(.015)
        assert waiting.exists()
        pending = request(url, remote=remote)["receipt"]
        assert pending["result"] == "unconfirmed" and not pending["ready"]
        request(url, body, remote=remote, status=409)
        return task

    with ThreadPoolExecutor(max_workers=1) as pool:
        older = pause(pool)
        newer = check("failure", number=41)
        release.touch()
        older.result()
        assert request(endpoint)["receipt"] == newer
        pending = pause(pool)
        policy("off")
        release.touch()
        pending.result()
        assert request(endpoint)["receipt"]["stale"]

        profile = Path(request("connections/profile", {"login": h.USER})["home"])
        assert profile.parent == h.state / "profiles"
        (profile / "connected").touch()
        own = request(path + "/runs", turn, remote=h.USER)
        url = "runs/" + own["id"] + "/github"
        for _ in range(120):
            row = request("state?review=" + own["id"], remote=h.USER)["runs"][-1]
            if row["status"] not in ("running", "queued"):
                break
            time.sleep(.1)
        assert row["git_handoff"], (row["status"], row["progress"])
        scenario(h, row["delivery"]["rounds"][-1])
        request(url, status=404)
        assert request(url, args(data=request(url, remote=h.USER)), remote=h.USER)["receipt"]["ready"]
        pending = pause(pool, url, h.USER, 404)
        request(member, {"role": "remove", "login": h.USER})
        pending.result()
        assert not h.sql(f"SELECT run_id FROM github_receipts WHERE login='{h.USER}'")
        request(member, {"role": "user", "login": h.USER})
        invitation = request("state", remote=h.USER)["invitations"][0]
        request("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)
        assert not request(url, remote=h.USER)["receipt"]

        pending = pause(pool)
        cli = h.cli
        assert cli("github", project["id"], "--disconnect")["repository"] == ""
        release.touch()
        pending.result()
        assert not request(endpoint)["receipt"]
    print("✓ Overlapping checks, project changes and revocation discard late reads. Rejoining gives no old receipt.", flush=True)

    def github(*flags):
        return h.cli("github", project["id"], *flags)

    renewed = github("--repository", REPO, "--ci", "required", "--require", "check:15368:Tests")
    assert github() == renewed and renewed["required"] == [TESTS]
    assert request(endpoint)["receipt"] is None
    scenario(h, approved)
    verified = h.cli("pr", run["id"], "--check", "42")
    assert verified["receipt"]["ready"]
    request(path, {**project, "mode": "small"})
    for planner in [None, reviewer]:
        sprint = request(path + "/runs", {**turn, "kind": "sprint", "planner": planner,
                                          "prompt": "Correct addition\nREV_REPAIR"})
        if planner:
            # Nothing can be pushed from here: it waits, and concludes once GitHub is disconnected.
            row = lambda: h.request("state?conversation=" + sprint["conversation_id"])["runs"][0]
            until = time.monotonic() + 60
            while row()["progress"] != "Draft PR waiting · the push failed":
                assert time.monotonic() < until and row()["status"] in ("queued", "running"), row()
                time.sleep(.2)
            assert row()["delivery"]["stage"] == "merging" and not row()["delivery"]["conclusion"]
            bound = request(path + "/github")
            bound = request(path + "/github", {"repository": "", "ci": "off", "required": [], "revision": bound["revision"]})
        sprint = h.wait_for(sprint, "verified")
        if planner:
            request(path + "/github", {"repository": REPO, "ci": "required", "required": [TESTS], "revision": bound["revision"]})
        delivery = sprint["delivery"]
        assert delivery["stage"] == ("concluded" if planner else "approved")
        first, final = delivery["rounds"]
        assert first["tree"] != final["tree"]
        target = "runs/" + sprint["id"] + "/github"
        scenario(h, first)
        assert request(target, args(data=request(target)))["receipt"]["result"] == "wrong_tree"
        scenario(h, final)
        assert request(target, args(data=request(target)))["receipt"]["ready"]
    print("✓ Reviewed and planned Team sprints both bind only the final approved tree.", flush=True)
    # Reconnecting dropped the earlier receipts.
    scenario(h, approved)
    verified = h.cli("pr", run["id"], "--check", "42")
    assert verified["receipt"]["ready"]
    before = log.read_text()
    h.stop()
    h.launch()
    assert h.cli("pr", run["id"]) == verified and log.read_text() == before
    h.sql(f"UPDATE runs SET diff=diff||'drift' WHERE id='{run['id']}'")
    request(endpoint, status=404)
    request(endpoint, args(data=verified), status=404)
    assert log.read_text() == before
    print("✓ CLI shares the API, receipts survive restart without polling, approval drift blocks all lookups.", flush=True)
