"""The secret check on what goes to GitHub, run via integration.py --github-boundary.

git_push.py's file:// repository and gh fixture stand in for GitHub. Every
secret-shaped sample is assembled at run time and is made up."""
import json
import secrets
import shutil
import string
import subprocess
import zlib
from pathlib import Path

import git_push
import github_pr
from waiting import until

REPO = github_pr.REPO
ALNUM = string.digits + string.ascii_uppercase + string.ascii_lowercase
MARK = "[redacted secret]"


def github_key():
    """A made-up GitHub token with a valid checksum, as real ones have."""
    value = "".join(secrets.choice(ALNUM) for _ in range(30))
    rest, digits = zlib.crc32(value.encode()), ""
    for _ in range(6):
        rest, digit = divmod(rest, 62)
        digits = ALNUM[digit] + digits
    return "gh" + "p_" + value + digits


def exercise(h, project, fresh):
    root, home = h.state.parent, Path(h.env["CODEX_HOME"])
    remote = git_push.remote_root(h) / f"{REPO}.git"
    path = "projects/" + project["id"]
    git_push.expect(h, (root / "gh-login-token").read_text())
    values, seen = [], []

    def secret(make=lambda: "vault-" + secrets.token_hex(12)):
        values.append(make())
        return values[-1]

    def api(*args, **kwargs):
        result = h.request(*args, **kwargs)
        seen.append(json.dumps(result))
        return result

    def on_github():
        """Everything GitHub holds: every object, branch and pull request."""
        listed = subprocess.run(["git", "--git-dir", str(remote), "cat-file", "--batch-all-objects", "--batch"],
                                check=True, capture_output=True).stdout.decode(errors="replace")
        pulls = root / "pulls.json"
        return listed + git_push.git("--git-dir", str(remote), "for-each-ref") + (pulls.read_text() if pulls.exists() else "")

    def branches():
        return git_push.git("--git-dir", str(remote), "for-each-ref", "--format=%(refname:short)", "refs/heads/sf").split()

    def clean():
        text = on_github()
        assert not [i for i, value in enumerate(values) if value in text and value not in allowed]

    allowed = set()
    turn = {"kind": "build", "selection": {"provider": "codex", "workload": "medium"},
            "reviewer": {"provider": "claude", "model": "sonnet", "workload": "medium"}}

    def work(first, told=None, status="verified", **extra):
        (home / "boundary.json").write_text(json.dumps({"first": first, "told": told or {}}))
        (home / "boundary.log").unlink(missing_ok=True)
        run = h.wait_for(h.request(path + "/runs", {**turn, "prompt": "Correct addition GITHUB_BOUNDARY", **extra}),
                         status, timeout=60)
        return run, [json.loads(line) for line in (home / "boundary.log").read_text().splitlines()]

    def opening(run):
        return "runs/" + run["id"] + "/github/open"

    def commit(message, **files):
        for name, text in files.items():
            file = h.repo / name.replace("_txt", ".txt")
            file.unlink() if text is None else file.write_text(text)
        git = ["git", "-C", str(h.repo), "-c", "user.name=Test", "-c", "user.email=test@example.test",
               "-c", "core.hooksPath=/dev/null"]
        subprocess.run([*git, "add", "-A"], check=True)
        subprocess.run([*git, "commit", "-qm", message], check=True)

    def browser(phase, run, **extra):
        subprocess.run(["node", "tests/github_boundary.mjs", str(h.port),
                        json.dumps({"project": project["id"], "run": run["id"], "phase": phase, **extra})], check=True)

    # ---- Placeholders and public values pass; the summary loses its values
    deploy = secret()
    api("vault/entries", {"name": "Deploy key", "kind": "custom", "value": deploy})
    base = git_push.git("-C", str(h.repo), "rev-parse", "HEAD")
    git_push.git("--git-dir", str(remote), "fetch", "-q", str(h.repo), base + ":refs/heads/main")
    api(path + "/github", {"repository": REPO, "ci": "off", "required": [], "revision": 0})
    public = "\n".join([
        "GITHUB_TOKEN=" + "gh" + "p_" + "x" * 36, "OPENAI_API_KEY=" + "sk-" + "your-key-here",
        "AWS=" + "AKIA" + "IOSFODNN7" + "EXAMPLE", "PASSWORD=changeme123", "GITLAB=glpat-example00000000000000",
        "STRIPE=" + "pk_" + "live_" + secrets.token_hex(12), "sha512-" + secrets.token_hex(64),
        "-----BEGIN PUBLIC " + "KEY-----\n" + secrets.token_hex(32) + "\n-----END PUBLIC " + "KEY-----", ""])
    leaked = secret(github_key)
    run, log = work({"write": {".env.example": public},
                     "answer": f"Fixed the arithmetic. I tried {deploy} and {leaked}."})
    assert [entry["told"] for entry in log] == [False], log
    pull = api(opening(run), {})["pull_request"]
    assert "squashed" not in pull
    message = git_push.git("--git-dir", str(remote), "log", "-1", "--format=%B", pull["head"])
    body = json.loads((root / "pulls.json").read_text())[-1]["body"]
    assert message.count(MARK) == 2 and body.count(MARK) == 2, (message, body)
    assert git_push.git("--git-dir", str(remote), "show", pull["head"] + ":.env.example") == public.strip()
    clean()
    print("✓ Placeholders and public values pass; a vault value and a key leave the commit message and the PR body", flush=True)

    # ---- Told in the same turn: the agent repairs and carries on
    for value, words in ((secret(github_key), "looks like a real GitHub token. For a made-up one write ghp_example0000"), (deploy, 'the vault value "Deploy key"')):
        run, log = work({"write": {"src/config.py": f"# settings\n\nTOKEN = '{value}'\n"}, "answer": "Added a token."},
                        {"write": {"src/config.py": "import os\n\nTOKEN = os.environ['TOKEN']\n"}, "answer": "It is read from the environment now."})
        assert [(entry["told"], entry["resumed"]) for entry in log] == [(False, False), (True, True)], log
        receipt = log[1]["prompt"]
        assert f"- src/config.py:3: {words}\n" in receipt and value not in receipt, receipt
        assert ("A person can allow it. You cannot." in receipt) == (value != deploy)
        assert len(run["delivery"]["rounds"]) == 1 and "It is read from the environment now." in run["answer"]
        assert api(opening(run), {})["pull_request"]["number"]
        clean()
    print("✓ A key and a vault value in a file: told file, line and kind in the same turn, repaired, reviewed, sent", flush=True)

    run, log = work({"write": {"leak.txt": deploy}},
                    {"retry": {"write": {"leak.txt": None}, "answer": "Removed the local key."}})
    assert len(log) == 3 and log[1]["told"], log
    assert "Removed the local key." in run["answer"] and not Path(run["worktree"], "leak.txt").exists()
    assert deploy not in h.sql(f"SELECT row_to_json(r)::text FROM runs r WHERE id='{run['id']}'")
    assert h.sql(f"SELECT tries FROM runs WHERE parent_run='{run['id']}' AND step='develop'") == "1"
    assert api(opening(run), {})["pull_request"]["number"]
    clean()
    print("✓ DEV removed a local vault value on retry and the same work was reviewed and sent", flush=True)

    # ---- A key the agent left: refused, waits in Check in, a person allows it
    key = secret(github_key)
    keep = {"write": {"tests/sample.txt": f"one\n{key}\n"}, "answer": "Added a sample."}
    run, log = work(keep, {"keep": "The sample is not a real key."})
    assert len(log) == 2
    before = branches()
    state = api(opening(run), {})
    refused = state["refused"]
    assert state["pull_request"] is None and branches() == before
    (finding,) = refused["findings"]
    assert (finding["place"], finding["line"], finding["kind"]) == ("tests/sample.txt", 2, "GitHub token"), finding
    assert refused["can_allow"] and finding["key"] and api(opening(run))["refused"] == refused
    assert [r["id"] for r in api("check-in")["refusals"]] == [refused["id"]]
    allow = "runs/" + run["id"] + "/github/allow"
    # An agent cannot, in Full access either.
    api("server/commands", {"mode": "full"})
    work({"allow": {"port": h.port, "run": run["id"], "key": finding["key"], "owner": h.OWNER,
                    "token": str(h.state / "owner/token")}}, reviewer=None)
    tried = json.loads((home / "boundary-tried.json").read_text())
    assert set(tried["statuses"]) == {403} and len(tried["statuses"]) == 15 and not tried["token"], tried
    api("server/commands", {"mode": "approve"})
    api(allow, {"key": finding["key"]}, remote=h.USER, status=404)
    api(allow, {"key": "0" * 16}, status=409)
    assert branches() == before and h.sql("SELECT count(*) FROM github_allowed") == "0"
    clean()
    browser("refused", run)
    allowed.add(key)
    browser("allow", run)
    # The page may close before the send ends.
    pull = until(lambda: api(opening(run))["pull_request"])
    assert pull["number"] and "refusals" not in api("check-in") and key in on_github()
    assert h.sql("SELECT repository,kind,allowed_by,length(digest) FROM github_allowed") == f"{REPO}|GitHub token|local|64"
    # The same value in the same repository is not asked about again.
    run, log = work(keep)
    assert len(log) == 1 and api(opening(run), {})["pull_request"]["number"]
    print("✓ A key the agent leaves is refused and waits in Check in; an agent and a member cannot allow it, the owner can, once", flush=True)

    # ---- A value the vault learned after the approval: no Allow, one repair
    # Such work is not on GitHub yet only where drafts wait for the approval.
    api(path + "/merge-settings", {"draft_prs": False})
    late = secret()
    run, _ = work({"write": {"late.txt": f"{late}\n"}, "answer": "Added late.txt."})
    api("vault/entries", {"name": "Late key", "kind": "custom", "value": late})
    refused = api(opening(run), {})["refused"]
    (finding,) = refused["findings"]
    assert (finding["place"], finding["name"], finding["key"], finding["kind"]) == ("late.txt", "Late key", None, None), finding
    api("runs/" + run["id"] + "/github/allow", {"key": ""}, status=409)
    browser("vault", run)
    (home / "boundary.json").write_text(json.dumps({"told": {"write": {"late.txt": None}, "answer": "Removed late.txt."}}))
    fixed = h.wait_for(api("runs/" + run["id"] + "/github/repair", {}), "verified", timeout=60)
    assert fixed["conversation_id"] == run["conversation_id"] and fixed["delivery"]["rounds"][-1]["verdict"] == "approved"
    assert "refusals" not in api("check-in")
    assert api(opening(fixed), {})["pull_request"]["number"]
    sent = json.loads((root / "pulls.json").read_text())[-1]
    assert sent["title"] == "Correct addition GITHUB_BOUNDARY" and "Added late.txt.\n\nRemoved late.txt." in sent["body"], sent
    clean()
    print("✓ A vault value has no Allow; one action has DEV remove it, and the reviewed repair is sent", flush=True)

    # ---- Unsent commits under the approved base
    old = secret()
    api("vault/entries", {"name": "Old key", "kind": "custom", "value": old})
    commit("add settings", settings_txt=f"a\n{old}\n")
    commit(f"remove {old}", settings_txt="a\n")
    run, _ = work({"answer": "Fixed."})
    pull = api(opening(run), {})["pull_request"]
    assert pull["squashed"] is True, pull
    assert git_push.git("--git-dir", str(remote), "rev-list", "--parents", "-n1", pull["head"]).split()[1:] == [base]
    assert git_push.git("--git-dir", str(remote), "rev-parse", pull["head"] + "^{tree}") == run["delivery"]["rounds"][-1]["tree"]
    assert old in git_push.git("-C", str(h.repo), "log", "--format=%B"), "the person's own branch is untouched"
    clean()
    browser("squashed", run)
    print("✓ A vault value in an earlier unsent commit and in its message stays here: one commit goes on what GitHub has", flush=True)

    commit("settings again", settings_txt=f"a\n\n{old}\n")
    run, _ = work({"answer": "Fixed."})
    before = branches()
    (finding,) = api(opening(run), {})["refused"]["findings"]
    assert (finding["place"], finding["line"], finding["name"], finding["commit"]) == ("settings.txt", 3, "Old key", None)
    assert branches() == before
    api("runs/" + run["id"] + "/github/set-aside", {})
    assert "refusals" not in api("check-in") and "refused" not in api(opening(run))
    commit("settings without it", settings_txt="a\n")
    clean()
    print("✓ A value still in the files is refused with its file and line, whoever committed it", flush=True)

    # ---- A locked vault: nothing is sent, the approved work waits
    run, _ = work({"answer": "Fixed."})
    before = branches()
    keyfile = h.state / "vault.key"
    h.stop()
    keyfile.chmod(0o644)
    h.launch()
    error = api(opening(run), {}, status=409)["error"]
    assert error == "vault.key is not private. Run chmod 600 on it and restart. Nothing goes to GitHub until then.", error
    assert branches() == before
    h.stop()
    keyfile.chmod(0o600)
    h.launch()
    assert api(opening(run), {})["pull_request"]["number"]
    clean()
    print("✓ A locked vault sends nothing and says why; once it opens the same work is sent", flush=True)

    # ---- No value anywhere but where it was written
    dump = subprocess.run(["pg_dump", "--data-only", "-t", "github_refusals", "-t", "github_allowed"], check=True,
                          capture_output=True, text=True,
                          env={**h.env, "PGHOST": str(h.state / "pg"), "PGDATABASE": "postgres"}).stdout
    for place, text in {"API": "\n".join(seen), "server log": (root / "daemon.log").read_text(errors="replace"),
                        "refusals and allows": dump, "gh log": (root / "github-calls.log").read_text()}.items():
        assert not [i for i, value in enumerate(values) if value in text], place
    print("✓ No value in an answer of the server, its log, the refusals or the allows", flush=True)
    shutil.rmtree(git_push.remote_root(h))
