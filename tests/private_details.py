"""Private details on their way to a public repository, run via integration.py
--private-details. The stand-in for GitHub and the DEV side are those of
github_boundary.py. Every name, address and word here is made up."""
import json
import subprocess
from pathlib import Path

import git_push
from github_boundary import MARK, github_key

REPO = git_push.REPO
MAIL, HOST, WORD = "casey.quill@fernhill.internal", "marmot", "Project Heron"
TAILNET = "vole-fathom.ts.net"
# What must never leave, whatever the letter case.
VALUES = (MAIL, "wrenlark", "@" + HOST, TAILNET, "100.72.31.9", WORD)


def exercise(h, project, fresh):
    root, home = h.state.parent, Path(h.env["CODEX_HOME"])
    reviewed = Path(h.env["CLAUDE_CONFIG_DIR"]) / "reviewed-files.json"
    remote = git_push.remote_root(h) / f"{REPO}.git"
    path = "projects/" + project["id"]
    git_push.expect(h, (root / "gh-login-token").read_text())
    seen = []

    def api(*args, **kwargs):
        result = h.request(*args, **kwargs)
        seen.append(json.dumps(result))
        return result

    def git(*args):
        return git_push.git("--git-dir", str(remote), *args)

    def held(text):
        return [value for value in VALUES if value.lower() in text.lower()]

    earlier = set()

    def pulls():
        file = root / "pulls.json"
        return [p for p in json.loads(file.read_text()) if p["head"]["ref"] not in earlier] if file.exists() else []

    def objects():
        return set(git("cat-file", "--batch-all-objects", "--batch-check=%(objectname)").split())

    def on_github():
        """What GitHub got since it called the repository public."""
        new = "".join(sha + "\n" for sha in sorted(objects() - earlier))
        listed = subprocess.run(["git", "--git-dir", str(remote), "cat-file", "--batch"], input=new.encode(),
                                check=True, capture_output=True).stdout.decode(errors="replace")
        return listed + git("for-each-ref") + json.dumps(pulls())

    def work(first, told=None, **extra):
        (home / "boundary.json").write_text(json.dumps({"first": first, "told": told or {}}))
        (home / "boundary.log").unlink(missing_ok=True)
        reviewed.unlink(missing_ok=True)
        run = h.wait_for(h.request(path + "/runs", {
            "kind": "build", "selection": {"provider": "codex", "workload": "medium"},
            "reviewer": {"provider": "claude", "model": "sonnet", "workload": "medium"},
            "prompt": "Correct addition GITHUB_BOUNDARY", **extra}), "verified", timeout=60)
        return run, [json.loads(line) for line in (home / "boundary.log").read_text().splitlines()]

    def opened(run):
        return api("runs/" + run["id"] + "/github/open", {})

    def places(findings):
        return [(f["place"], f["line"], f["kind"], f["stand_in"]) for f in findings]

    def browser(phase, run=None):
        subprocess.run(["node", "tests/private_details.mjs", str(h.port),
                        json.dumps({"project": project["id"], "run": run and run["id"], "phase": phase})], check=True)

    base = git_push.git("-C", str(h.repo), "rev-parse", "HEAD")
    git("fetch", "-q", str(h.repo), base + ":refs/heads/main")
    api(path + "/github", {"repository": REPO, "ci": "off", "required": [], "revision": 0})
    h.sql(f"INSERT INTO operators(login) VALUES ('{MAIL}')")
    h.sql(f"INSERT INTO dev_machines(name,kind,address,platform) VALUES ('{HOST}','tailscale','100.72.31.9','linux')")

    # ---- The admins' words: theirs to read and change, nobody else's
    words = path + "/github/words"
    listed = [{"word": WORD, "stand_in": "the project"}]
    h.request(words, {"words": listed}, remote=h.USER, status=404)
    h.request(path + "/members", {"login": h.USER, "role": "user"})
    h.request(words, remote=h.USER, status=403)
    h.request(words, {"words": []}, remote=h.USER, status=403)
    error = h.request(words, {"words": [{"word": "heron", "stand_in": "a Heron"}]}, status=400)["error"]
    assert error == "A stand-in can't hold a word from this list.", error
    assert h.request(words) == {"words": []}
    browser("words")
    assert h.request(words) == {"words": listed}, h.request(words)
    print("✓ Words never to post: added in the project's settings, read and changed by admins only", flush=True)

    # ---- A private repository: the secret check only
    text = (f"# Notes\n\nAsk {MAIL}, or run `ssh casey@{HOST}`.\n"
            f"Data is in /home/wrenlark/.config/calc on box.{TAILNET} (100.72.31.9).\n{WORD} uses it.\n")
    code = "# settings\n\nDATA = '/home/wrenlark/.config/calc'\nMAIL = '%s'\n" % MAIL
    leaked = github_key()
    run, log = work({"write": {"private.md": text, "private.py": code}, "answer": f"Wrote to {MAIL} with {leaked}."})
    state = opened(run)
    assert len(log) == 1 and "replaced" not in state and state["pull_request"], state
    head = state["pull_request"]["head"]
    assert git("show", head + ":private.md") == text.strip() and git("show", head + ":private.py") == code.strip()
    body = pulls()[-1]["body"]
    assert MAIL in body and MARK in body and leaked not in on_github()
    print("✓ A private repository gets the files and the text as they are; a key is still taken out", flush=True)

    # From here GitHub says the repository is public.
    earlier |= objects() | {p["head"]["ref"] for p in pulls()}
    assert not held(on_github())
    (root / "github-public").touch()
    h.sql("UPDATE github_projects SET private_at=NULL")  # As ten minutes later.

    # ---- Text and prose: replaced by the host, before REV
    run, log = work({"write": {"docs/notes.md": text},
                     "answer": f"Fixed for {MAIL}; tried on casey@{HOST} in /home/wrenlark/.cache."},
                    prompt=f"Correct addition for {WORD} GITHUB_BOUNDARY")
    assert [entry["told"] for entry in log] == [False], log
    want = ("# Notes\n\nAsk you@example.com, or run `ssh you@my-server`.\n"
            "Data is in /home/you/.config/calc on my-server.example.ts.net (192.0.2.10).\nthe project uses it.\n")
    sees = json.loads(reviewed.read_text())
    assert sees["files"]["docs/notes.md"] == want, sees
    assert "+Ask you@example.com" in sees["patch"] and not held(sees["patch"])
    state = opened(run)
    head, (last,) = state["pull_request"]["head"], run["delivery"]["rounds"]
    assert git("rev-parse", head + "^{tree}") == last["tree"] and git("show", head + ":docs/notes.md") == want.strip()
    pull = pulls()[-1]
    assert pull["title"] == "Correct addition for the project GITHUB_BOUNDARY", pull["title"]
    for sent in (pull["body"], git("log", "-1", "--format=%B", head)):
        assert "Fixed for you@example.com; tried on you@my-server in /home/you/.cache." in sent, sent
    assert not held(on_github()), held(on_github())
    found = state["replaced"]["findings"]
    assert {"docs/notes.md", "pull request title", "pull request text"} == {f["place"] for f in found}, found
    assert ("docs/notes.md", 3, "email address", "you@example.com") in places(found), found
    assert ("pull request title", None, "private word", "the project") in places(found), found
    browser("replaced", run)
    print("✓ Public: title, body, commit message and a Markdown file have stand-ins; REV reads the file that is pushed", flush=True)

    # ---- Code goes back to DEV in the same turn
    repaired = "# settings\n\nDATA = '/home/you/.config/calc'\nMAIL = 'you@example.com'\n"
    run, log = work({"write": {"src/config.py": code, "docs/two.md": text}, "answer": "Added settings."},
                    {"write": {"src/config.py": repaired}, "answer": "Uses examples now."})
    assert [(entry["told"], entry["resumed"]) for entry in log] == [(False, False), (True, True)], log
    receipt = log[1]["prompt"]
    assert "- src/config.py:3: home folder, use /home/you\n" in receipt, receipt
    assert "- src/config.py:4: email address, use you@example.com\n" in receipt, receipt
    assert "docs/two.md" not in receipt and not held(receipt), receipt
    assert json.loads(reviewed.read_text())["files"] == {"docs/two.md": want, "src/config.py": repaired}
    state = opened(run)
    assert state["pull_request"] and len(run["delivery"]["rounds"]) == 1 and not held(on_github())
    assert {f["place"] for f in state["replaced"]["findings"]} == {"docs/two.md"}, state["replaced"]
    print("✓ Public: a detail in code goes back to DEV with place, kind and stand-in, and is repaired before review", flush=True)

    # ---- What DEV leaves is refused, waits, and a person allows one value
    code = f"MAIL = '{MAIL}'\n"
    before = git("for-each-ref")
    run, log = work({"write": {"src/mail.py": code}, "answer": "Added it."}, {"answer": "It has to stay."})
    state = opened(run)
    refused = state["refused"]
    assert len(log) == 2 and state["pull_request"] is None and git("for-each-ref") == before
    assert places(refused["findings"]) == [("src/mail.py", 1, "email address", "you@example.com")], refused
    notes = h.request(path + "/pull-requests")["notes"]
    assert notes[run["id"]] == "Draft PR held · private details found", notes
    key = refused["findings"][0]["key"]
    allow = "runs/" + run["id"] + "/github/allow"
    api(allow, {"key": key}, remote=h.USER, status=404)
    assert h.sql("SELECT count(*) FROM github_allowed") == "0" and not held(on_github())
    browser("refused", run)
    api(allow, {"key": key})
    head = opened(run)["pull_request"]["head"]
    assert git("show", head + ":src/mail.py") == code.strip()
    # Allowed is allowed: in text, in prose and in code, and nothing else is.
    run, log = work({"write": {"src/mail2.py": code, "docs/three.md": text}, "answer": f"For {MAIL} on {WORD}."})
    state = opened(run)
    head = state["pull_request"]["head"]
    assert len(log) == 1 and git("show", head + ":docs/three.md") == want.replace("you@example.com", MAIL).strip()
    assert f"For {MAIL} on the project." in pulls()[-1]["body"]
    assert held(on_github()) == [MAIL], held(on_github())
    print("✓ Public: what DEV leaves is refused and waits; one value a person allows passes from then on, the others do not", flush=True)

    # ---- A key is refused in a public repository as before
    key = github_key()
    run, log = work({"write": {"docs/key.md": f"{key} and {TAILNET}\n"}, "answer": "Added a key."}, {"answer": "Kept."})
    refused = opened(run)["refused"]
    assert [(f["place"], f["kind"], f["stand_in"]) for f in refused["findings"]] == [("docs/key.md", "GitHub token", None)], refused
    assert "GitHub token" in log[1]["prompt"] and key not in log[1]["prompt"] and key not in on_github()
    print("✓ Public: a key in a Markdown file is refused, never replaced", flush=True)

    # ---- No value where only places belong
    dump = subprocess.run(["pg_dump", "--data-only", "-t", "github_refusals", "-t", "github_allowed", "-t", "github_replaced"],
                          check=True, capture_output=True, text=True,
                          env={**h.env, "PGHOST": str(h.state / "pg"), "PGDATABASE": "postgres"}).stdout
    for place, text in {"API": "\n".join(seen), "server log": (root / "daemon.log").read_text(errors="replace"),
                        "findings": dump, "gh log": (root / "github-calls.log").read_text()}.items():
        assert not held(text) and key not in text, (place, held(text))
    print("✓ No value in the findings, the server's answers about them, its log or the gh log", flush=True)
