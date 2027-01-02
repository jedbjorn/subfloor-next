#!/usr/bin/python3 -I
"""Deterministic gh fixture and host tests. Run via integration.py --github."""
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
import uuid

REPO = "example/calculator"
HEAD = "a" * 40
TESTS = {"name": "Tests", "source": "check", "issuer": 15368}
LINT = {"name": "Lint", "source": "status", "issuer": 24}


def install(h):
    executable = h.state.parent / "fixture-gh"
    assert not executable.is_symlink()
    h.env.update(SF_GH=str(executable), GH_CONFIG_DIR=str(h.state.parent / "gh"))
    if not executable.exists():
        shutil.copyfile(__file__, executable)
        executable.chmod(0o700)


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
    if (root / "texts.json").exists() and written(root, method, args[-1]):
        return
    if host_pull(root, method, args[-1]):
        return
    raise AssertionError(args[-1])


def written(root, method, route):
    """What people wrote on GitHub (release_audit.py): texts.json has the rows
    of each list, and each gives what changed since the time it is asked for."""
    lists = {"issues?state=all&": "issues", "issues/comments?": "comments", "pulls/comments?": "remarks"}
    api, query = f"/repos/{REPO}/", "per_page=30&sort=created&direction=asc"
    texts = json.loads((root / "texts.json").read_text())
    reviews = re.fullmatch(re.escape(api) + r"pulls/(\d+)/reviews\?per_page=30", route)
    if reviews:
        assert method == "GET"
        answer(200, {}, texts["reviews"].get(reviews.group(1), []))
        return True
    for start, name in lists.items():
        if route.startswith(api + start + query):
            assert method == "GET"
            since = route[len(api + start + query):].removeprefix("&since=")
            assert re.fullmatch(r"(\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ)?", since), route
            answer(200, {}, [row for row in texts[name] if row["updated_at"] >= since])
            return True
    return False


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
        shown = lambda a: {k: a[k] for k in ("id", "name", "size", "state", "digest", "updated_at") if k in a}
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
    reads = root / "maintenance-reads.json"
    if method == "GET" and reads.exists() and route in (responses := json.loads(reads.read_text())):
        answer(200, {}, responses[route])
        return True
    listed = json.loads(pulls.read_text()) if pulls.exists() else []
    for pull in listed:
        # A PR's head is its branch: a later push moves it.
        tip = subprocess.run(["git", "--git-dir", str(remote), "rev-parse", "--verify", "-q",
                              "refs/heads/" + pull["head"]["ref"]], capture_output=True, text=True)
        if pull["state"] == "open" and tip.returncode == 0:
            pull["head"]["sha"] = tip.stdout.strip()
    hidden = root / "merge-hidden"
    if hidden.exists() and not (root / "merge-release").exists() and (method == "GET" or route == "graphql"):
        for pull in listed:
            if str(pull["number"]) == hidden.read_text():
                pull.update(state="open", merged=False)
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
            if config.get("hold"):
                # A read does not show the merge before the answer is out, or
                # the watcher records it while the server waits for the answer.
                (root / "merge-hidden").write_text(found.group(1))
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
        if status := config.get("head_status"):
            answer(status, {}, {"message": "PRIVATE_ERROR"})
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
    commit it does not name. "strict": a branch must hold all of the base."""
    assert method == "GET", route
    config = json.loads((root / "ci.json").read_text())

    def git(*args):
        return subprocess.run(["git", "--git-dir", str(remote), *args], capture_output=True, text=True)

    def checks(sha):
        if sha in config.get("commits", {}):
            return config["commits"][sha]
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
        behind = config.get("strict") and git("merge-base", "--is-ancestor", "refs/heads/main", head).returncode
        answer(200, {}, {"merged": False, "mergeable_state": "dirty" if apart else "behind" if behind else "clean", **pull})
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


def saved(h, run, number=42):
    """What an earlier release read of a PR that a person named: it stays readable."""
    approved = run["delivery"]["rounds"][-1]
    receipt = {"id": str(uuid.uuid4()), "number": number, "checked_ms": 1790000000000, "stale": False, "ready": True,
               "result": "match", "head": HEAD, "tree": approved["tree"], "base": approved["base"], "ci": "complete",
               "checks": [{**key, "state": "success", "required": True} for key in (TESTS, LINT)]}
    h.sql(f"""INSERT INTO github_receipts(run_id,project_id,login,fingerprint,revision,receipt)
        SELECT r.id,c.project_id,c.owner_login,r.review_fingerprint,g.revision,$json${json.dumps(receipt)}$json$
        FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN github_projects g ON g.project_id=c.project_id
        WHERE r.id='{run["id"]}'""")
    return receipt


def exercise(h, project, other):
    request = h.request
    log = h.state.parent / "github.log"
    path = "projects/" + project["id"]
    settings = path + "/github"
    member = path + "/members"
    empty = {"repository": "", "ci": "off", "required": [], "revision": 0}
    default = {**empty, "can_edit": True, "can_bind": True}
    assert request(settings) == request("projects/" + other["id"] + "/github") == default
    request("projects/" + other["id"] + "/github", remote=h.USER, status=404)
    # Automatic drafts have their own suite (draft_pr.py).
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
    endpoint = "runs/" + run["id"] + "/github"
    assert request(endpoint) == {"settings": default, "base": approved["base"], "tree": approved["tree"],
                                 "receipt": None, "previous": None}
    request(endpoint, {"number": 42, "revision": 0}, status=405, raw=True)
    request(endpoint, remote=h.USER, status=404)
    request("runs/" + direct["id"] + "/github", status=404)
    config = request(settings, binding)
    assert config == {**default, "repository": REPO, "revision": 1}
    # Another repository is authority: it replaces only the one that was read.
    request(settings, {**binding, "repository": "example/other"}, status=409)
    assert not log.exists()
    print("✓ GitHub and CI start off. Access, settings and approval checks use no CLI.", flush=True)

    receipt = saved(h, run)
    assert request(endpoint)["receipt"] == receipt == h.cli("pr", run["id"])["receipt"]
    request(endpoint, remote=h.USER, status=404)
    h.stop()
    h.launch()
    assert request(endpoint)["receipt"] == receipt
    request(member, {"role": "admin", "login": h.USER})
    request(settings, {**config, "repository": "other/repo", "can_bind": True}, remote=h.USER, status=403)
    advisory = request(settings, {**request(settings), "ci": "advisory"}, remote=h.USER)
    assert not advisory["can_bind"]
    old = request(endpoint)["receipt"]
    assert old == {**receipt, "ready": False, "stale": True}
    assert h.cli("github", project["id"], "--disconnect")["repository"] == ""
    assert not request(endpoint)["receipt"]
    renewed = h.cli("github", project["id"], "--repository", REPO, "--ci", "required", "--require", "check:15368:Tests")
    assert h.cli("github", project["id"]) == renewed and renewed["required"] == [TESTS]
    assert request(endpoint)["receipt"] is None
    saved(h, run)
    h.sql(f"UPDATE runs SET diff=diff||'drift' WHERE id='{run['id']}'")
    request(endpoint, status=404)
    assert not log.exists() or "/repos/" not in log.read_text()
    print("✓ A PR read in an earlier release stays private and readable. Settings, disconnecting and drift void it.",
          flush=True)
