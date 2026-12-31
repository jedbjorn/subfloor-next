"""Host push and Open pull request, run via integration.py --git-push.

A file:// repository stands in for GitHub (honoured only by a scratch
server) and the gh fixture in github_pr.py plays the API. Tokens are made
up at run time and must surface only inside the push child."""
import hashlib
import json
import os
import re
import secrets
import shutil
import subprocess
from pathlib import Path

import github_pr

REPO = github_pr.REPO
NOT_GITHUB = "This repository isn't on GitHub. Use the bundle below."
NOT_CONNECTED = "Connect this project to its GitHub repository under Settings → GitHub to open a pull request."
SIGNED_OUT = ("GitHub isn't signed in on this server. Run gh auth login on the server, "
              "or add a GitHub token to this project's vault.")
REFUSED = "GitHub refused the branch. Check the repository's rules for sf/ branches."
# The closed list: nothing else may ever reach the gh fixture.
ALLOWED = [
    re.compile(r"auth token github\.com"),
    re.compile(rf"GET /repos/{REPO}"),
    re.compile(rf"GET /repos/{REPO}/pulls\?head=example:sf/[a-z0-9-]+&state=open&per_page=10"),
    re.compile(rf"POST /repos/{REPO}/pulls"),
    # The PR watcher (pr_watch.py): one PR by number and its head's checks.
    re.compile(rf"GET /repos/{REPO}/pulls/\d+"),
    re.compile(rf"GET /repos/{REPO}/commits/[0-9a-f]{{40}}/check-runs\?filter=latest&per_page=100"),
    re.compile(rf"GET /repos/{REPO}/commits/[0-9a-f]{{40}}/statuses\?per_page=100"),
    # The host's merge (merge.py): the head commit, ready, merge, its sf/ branch.
    re.compile(rf"GET /repos/{REPO}/commits/[0-9a-f]{{40}}"),
    re.compile(r"POST graphql"),
    re.compile(rf"PUT /repos/{REPO}/pulls/\d+/merge"),
    re.compile(rf"DELETE /repos/{REPO}/git/refs/heads/sf/[a-z0-9-]+"),
]


def made_up(prefix):
    return prefix + "_" + secrets.token_hex(18)


def remote_root(h):
    return h.state.parent / "remote"


def install(h):
    root = h.state.parent
    remote = remote_root(h) / f"{REPO}.git"
    remote.mkdir(parents=True)
    subprocess.run(["git", "init", "-q", "--bare", str(remote)], check=True)
    h.env["SF_GITHUB_GIT_URL"] = "file://" + str(remote_root(h))
    token = made_up("gh" + "o")
    (root / "gh-login-token").write_text(token)
    # The owner's sign-in files and variables a harness must never see.
    for config in (root / "gh", root / ".config" / "gh"):
        config.mkdir(parents=True, exist_ok=True)
        (config / "hosts.yml").write_text(f"github.com:\n    oauth_token: {token}\n")
    h.env.update(GH_TOKEN=token, GITHUB_TOKEN=token, GH_ENTERPRISE_TOKEN=token)
    out = remote_root(h)
    hook = remote / "hooks" / "pre-receive"
    hook.parent.mkdir(exist_ok=True)
    # Runs inside the push child's sandbox (file:// push): read descriptor 3,
    # record what every process there carries, and refuse on request.
    hook.write_text(f"""#!/bin/sh
out={out}
if [ -e /proc/self/fd/3 ]; then sum=$(cat <&3 | sha256sum | cut -d' ' -f1); else sum=none; fi
if [ "$sum" = "$(cat $out/expected)" ]; then echo ok; else echo "missing $sum"; fi >> $out/token.log
for p in /proc/[0-9]*; do cat $p/cmdline $p/environ 2>/dev/null; echo; done >> $out/processes.log
ls -d /proc/[0-9]* | wc -l > $out/count.log
for path in {h.repo}/.git/config {root}/gh/hosts.yml {h.state}/vault.key; do
    test -e "$path" && echo "visible $path" || echo "hidden $path"
done > $out/sandbox.log
test ! -e $out/refuse
""")
    hook.chmod(0o755)


def expect(h, token):
    (remote_root(h) / "expected").write_text(hashlib.sha256(token.encode()).hexdigest())


def git(*args, check=True):
    result = subprocess.run(["git", *args], check=check, text=True, capture_output=True)
    return result.stdout.strip()


def browser(h, project, run, phase, line=None):
    fixture = {"project": project["id"], "run": run["id"], "phase": phase, "line": line}
    subprocess.run(["node", "tests/git_push.mjs", str(h.port), json.dumps(fixture)], check=True)


def exercise(h, project, fresh):
    request, root = h.request, h.state.parent
    remote = remote_root(h) / f"{REPO}.git"
    calls, pulls = root / "github-calls.log", root / "pulls.json"
    login_token = (root / "gh-login-token").read_text()
    seen = []

    def api(*args, **kwargs):
        result = request(*args, **kwargs)
        seen.append(json.dumps(result))
        return result

    def same(found):
        return {k: v for k, v in found.items() if k != "opened_at"} == {
            k: v for k, v in pull.items() if k != "opened_at"}

    def logged():
        return calls.read_text().splitlines() if calls.exists() else []

    path = "projects/" + project["id"]
    editor = {"provider": "codex", "workload": "medium"}
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}
    turn = {"prompt": "Correct addition", "kind": "build", "selection": editor, "reviewer": reviewer}
    run = h.wait_for(request(path + "/runs", turn), "verified")
    direct = h.wait_for(request(path + "/runs", {**turn, "reviewer": None}), "verified")
    approved = run["delivery"]["rounds"][-1]
    endpoint = "runs/" + run["id"] + "/github/open"
    base = approved["base"]
    # Seeded by fetching, so the hook below only ever runs inside the push child.
    git("--git-dir", str(remote), "fetch", "-q", str(h.repo), base + ":refs/heads/main")

    # Only an approved run, only for its operator.
    request("runs/" + direct["id"] + "/github/open", status=404)
    request("runs/" + direct["id"] + "/github/open", {}, status=404)
    request(endpoint, remote=h.USER, status=404)
    assert request("runs/" + direct["id"] + "/patch", raw=True)[1]
    print("✓ Unreviewed work keeps the patch; only an approved run can open a PR.", flush=True)

    # One line, with what to do, until the project is on GitHub and connected.
    state = api(endpoint)
    assert state == {"pull_request": None, "repository": None, "blocked": NOT_GITHUB, "watch": None}, state
    assert api(endpoint, {}, status=409) == {"error": NOT_GITHUB}
    git("-C", str(h.repo), "remote", "add", "origin", "https://gitlab.example.test/example/calculator.git")
    assert api(endpoint)["blocked"] == NOT_GITHUB
    git("-C", str(h.repo), "remote", "set-url", "origin", "https://github.com/example/calculator.git")
    assert api(endpoint)["blocked"] == NOT_CONNECTED
    assert api(endpoint, {}, status=409) == {"error": NOT_CONNECTED}
    browser(h, project, run, "blocked", NOT_CONNECTED)
    assert not logged()
    settings = path + "/github"
    request(settings, {"repository": REPO, "ci": "off", "required": [], "revision": 0})
    assert api(endpoint) == {"pull_request": None, "repository": REPO, "blocked": None, "watch": None}
    print("✓ A repository off GitHub, then an unconnected one, each give one line and make no GitHub call.",
          flush=True)

    # Signed out: one line, nothing pushed, nothing stored.
    (root / "gh-signed-out").touch()
    assert api(endpoint, {}, status=409) == {"error": SIGNED_OUT}
    (root / "gh-signed-out").unlink()
    assert logged() == ["auth token github.com"] and not git("--git-dir", str(remote), "branch", "--list", "sf/*")
    assert h.sql("SELECT count(*) FROM pull_requests") == "0"

    # A push the remote refuses: a clear error and no half-made record.
    expect(h, login_token)
    (remote_root(h) / "refuse").touch()
    assert api(endpoint, {}, status=409) == {"error": REFUSED}
    (remote_root(h) / "refuse").unlink()
    assert not git("--git-dir", str(remote), "branch", "--list", "sf/*")
    assert h.sql("SELECT count(*) FROM pull_requests") == "0"
    assert not any(line.startswith("POST") for line in logged())
    print("✓ Signed-out gh and a refused push each leave a clear error, no branch and no record.", flush=True)

    # Open: one commit with the approved tree on the approved base, a draft PR.
    before = len(logged())
    browser(h, project, run, "open")
    opened = api(endpoint, {})
    pull = opened["pull_request"]
    branch = pull["branch"]
    assert re.fullmatch(r"sf/b" + run["id"][:8] + r"-[a-z0-9-]+", branch), branch
    assert pull["draft"] is True and pull["state"] == "open" and pull["number"] > 0
    assert pull["url"] == f"https://github.com/{REPO}/pull/{pull['number']}"
    assert (pull["tree"], pull["base"]) == (approved["tree"], base)
    head = git("--git-dir", str(remote), "rev-parse", "refs/heads/" + branch)
    assert head == pull["head"]
    assert git("--git-dir", str(remote), "rev-parse", head + "^{tree}") == approved["tree"]
    assert git("--git-dir", str(remote), "rev-list", "--parents", "-n1", head).split() == [head, base]
    assert git("--git-dir", str(remote), "rev-list", "--count", "main.." + branch) == "1"
    # The shell that made it is the author and a co-author, the server records it.
    dev = "DEV 1 <dev1-calculator@subfloornext.local>"
    said = git("--git-dir", str(remote), "log", "-1", "--format=%an <%ae>%n%cn <%ce>%n%(trailers)", head)
    assert said.splitlines() == [dev, "Subfloor Next <server@subfloornext.local>", "Co-authored-by: " + dev], said
    stored = json.loads(pulls.read_text())
    assert len(stored) == 1 and stored[0]["draft"] and stored[0]["head"]["ref"] == branch
    assert stored[0]["base"]["ref"] == "main"
    assert "Made by DEV 1, reviewed by REV 1 in Subfloor Next. Approved tree" in stored[0]["body"], stored[0]["body"]
    assert (remote_root(h) / "token.log").read_text().splitlines()[-1] == "ok"
    assert [line.split()[0] for line in (remote_root(h) / "sandbox.log").read_text().splitlines()] == ["hidden"] * 3
    assert int((remote_root(h) / "count.log").read_text()) < 20
    assert [line.split()[0] + " " + line.split()[1].split("?")[0] for line in logged()[before:]] == [
        "auth token", f"GET /repos/{REPO}", f"GET /repos/{REPO}/pulls", f"POST /repos/{REPO}/pulls"]
    assert api(endpoint)["pull_request"] == pull
    row = h.sql("SELECT run_id,number,branch,head_sha,pushed_tree,approved_tree,draft,state FROM pull_requests")
    assert row == "|".join([run["id"], str(pull["number"]), branch, head, approved["tree"], approved["tree"], "t", "open"])
    print("✓ The remote branch has one commit: the approved tree on the approved base. A draft PR is stored and shown.",
          flush=True)

    # Again, by API and CLI: the stored PR, no GitHub call, nothing moves.
    before = logged()
    assert api(endpoint, {}) == opened
    assert h.cli("pr", run["id"], "--open") == opened
    assert logged() == before and len(json.loads(pulls.read_text())) == 1
    assert git("--git-dir", str(remote), "rev-parse", "refs/heads/" + branch) == head
    print("✓ Opening again changes nothing and makes no GitHub call.", flush=True)

    # A lost record: the same commit is already there and the PR is found by
    # its exact head, never opened twice.
    h.sql("DELETE FROM pull_requests")
    count = len(logged())
    assert same(api(endpoint, {})["pull_request"])
    assert not any(line.startswith("POST") for line in logged()[count:])
    assert len(json.loads(pulls.read_text())) == 1

    # Never a force push: a branch moved to other commits stays as it is.
    h.sql("DELETE FROM pull_requests")
    other = subprocess.run(["git", "--git-dir", str(remote), "commit-tree", base + "^{tree}", "-p", base,
                            "-m", "someone else"], check=True, text=True, capture_output=True,
                           env={**os.environ, "GIT_AUTHOR_NAME": "x", "GIT_AUTHOR_EMAIL": "x@example.test",
                                "GIT_COMMITTER_NAME": "x", "GIT_COMMITTER_EMAIL": "x@example.test"}).stdout.strip()
    git("--git-dir", str(remote), "update-ref", "refs/heads/" + branch, other)
    error = api(endpoint, {}, status=409)["error"]
    assert error.startswith(branch + " already exists on GitHub with other commits."), error
    assert git("--git-dir", str(remote), "rev-parse", "refs/heads/" + branch) == other
    assert h.sql("SELECT count(*) FROM pull_requests") == "0"
    git("--git-dir", str(remote), "update-ref", "refs/heads/" + branch, head)
    assert same(api(endpoint, {})["pull_request"])
    print("✓ A lost record finds the PR by its exact head; a moved branch is refused, never forced.", flush=True)

    # A project's vault token replaces the owner's sign-in for the push too.
    vault_token = made_up("gh" + "p")
    request("vault/entries", {"name": "GitHub", "kind": "github", "value": vault_token,
                              "project_id": project["id"]})
    (root / "gh-token").write_text(vault_token)
    expect(h, vault_token)
    h.sql("DELETE FROM pull_requests")
    git("--git-dir", str(remote), "update-ref", "-d", "refs/heads/" + branch)
    pulls.write_text("[]")
    count = len(logged())
    again = api(endpoint, {})["pull_request"]
    assert again["head"] == head and again["number"] != pull["number"]
    assert (remote_root(h) / "token.log").read_text().splitlines()[-1] == "ok"
    assert "auth token github.com" not in logged()[count:]
    env_log = [json.loads(line) for line in (root / "gh-env.log").read_text().splitlines()]
    assert all(c["token_ok"] for c in env_log[-3:] if c["api"])
    print("✓ A project vault token reaches the push child the same way; gh reads keep their existing token path.",
          flush=True)

    # Reads take the project's own token, follow its rotation and fall back
    # to the sign-in while the vault is locked. Another project's never comes.
    def read():
        (root / "gh-env.log").unlink(missing_ok=True)
        # The host reads a pull request at most every few seconds.
        h.sql("UPDATE pull_requests SET last_read_at=NULL")
        request("runs/" + run["id"] + "/github/watch", {})
        seen = [c for c in map(json.loads, (root / "gh-env.log").read_text().splitlines()) if c["api"]]
        assert seen and not any("GITHUB_TOKEN" in c["names"] for c in seen)
        return {("GH_TOKEN" in c["names"], c["token_ok"]) for c in seen}

    entry = next(e for e in request("vault?project=" + project["id"])["entries"] if e["name"] == "GitHub")
    rotated, foreign = made_up("gh" + "p"), made_up("gh" + "p")
    request("vault/entries", {"name": "GitHub", "kind": "github", "value": foreign, "project_id": fresh["id"]})
    assert read() == {(True, True)}
    request(f"vault/entries/{entry['id']}/rotate", {"value": rotated, "version": 1})
    assert read() == {(True, False)}
    (root / "gh-token").write_text(rotated)
    assert read() == {(True, True)}
    key, aside = h.state / "vault.key", root / "vault.key.aside"
    h.stop()
    key.rename(aside)
    h.launch()
    assert request("vault")["state"] == "locked" and read() == {(False, False)}
    h.stop()
    aside.rename(key)
    h.launch()
    assert read() == {(True, True)}
    print("✓ A project's token feeds only its own gh reads, follows rotation and falls back when locked.", flush=True)

    # The harness side: no gh configuration, key file, database socket or
    # GH_* variable, and no other process to look into.
    assert (h.state / "vault.key").is_file() and (h.state / "pg").is_dir()
    hidden = [str(root / "gh" / "hosts.yml"), str(root / ".config" / "gh" / "hosts.yml"),
              str(root / "gh"), str(h.state / "vault.key"), str(h.state / "pg")]
    visible = [str(h.repo / ".test-repository")]
    homes = {"codex": Path(h.env["CODEX_HOME"]), "claude": Path(h.env["CLAUDE_CONFIG_DIR"])}
    for home in homes.values():
        (home / "probe.json").write_text(json.dumps({"hidden": hidden, "visible": visible, "server": h.daemon.pid}))
    for provider, selection in (("codex", {"provider": "codex", "workload": "question", "model": "first"}),
                                ("claude", {"provider": "claude", "workload": "question", "model": "sonnet"})):
        h.wait_for(request(path + "/runs", {"kind": "ask", "prompt": "PROBE_HARNESS", "selection": selection}),
                   "complete")
        probe = json.loads((homes[provider] / f"probe-{provider}.json").read_text())
        # A commit of the turn's own shell names the shell too.
        assert probe["git"] == "DEV 1 <dev1-calculator@subfloornext.local>", probe
        assert probe["paths"] == {**{p: "hidden" for p in hidden}, **{p: "visible" for p in visible}}, probe
        assert probe["env"] == [] and probe["server"] is False, probe
    print("✓ Codex and Claude harnesses cannot read the gh sign-in, vault key or database, see GH_* or the server.",
          flush=True)

    # Every gh call was on the closed list, and no made-up token surfaced
    # anywhere but the push child's descriptor.
    for line in logged():
        assert any(rule.fullmatch(line) for rule in ALLOWED), line
    dump = subprocess.run(["pg_dump", "--data-only"], check=True, capture_output=True, text=True,
                          env={**h.env, "PGHOST": str(h.state / "pg"), "PGDATABASE": "postgres"}).stdout
    places = {
        "API responses and errors": "\n".join(seen),
        "gh argument and call logs": (root / "github.log").read_text() + calls.read_text(),
        "gh environment log": (root / "gh-env.log").read_text(),
        "PR requests": pulls.read_text(),
        "server log": (root / "daemon.log").read_text(errors="replace"),
        "database": dump,
        "push child arguments and environment": (remote_root(h) / "processes.log").read_text(errors="replace"),
    }
    for token in (login_token, vault_token, rotated, foreign):
        for place, text in places.items():
            where = [line.replace(token, "<token>")[:400] for line in text.splitlines() if token in line]
            assert not where, (place, where)
    assert "sf/" in places["push child arguments and environment"]
    assert request("runs/" + run["id"] + "/bundle", raw=True)[1].startswith(b"# v2 git bundle")
    print("✓ Only closed-list gh calls; no token in arguments, environment, logs, receipts, the database or errors.",
          flush=True)
    shutil.rmtree(remote_root(h))
