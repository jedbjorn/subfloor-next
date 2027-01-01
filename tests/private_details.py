"""Private details on their way to a public repository, run via integration.py
--private-details. The stand-in for GitHub and the DEV side are those of
github_boundary.py. Every name, address and word here is made up."""
import json
import shutil
import subprocess
import time
from pathlib import Path

import git_push
import merge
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

    def work(first, told=None, again=None, **extra):
        (home / "boundary.json").write_text(json.dumps({"first": first, "told": told or {}, "again": again or told or {}}))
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
    h.request(path + "/members", {"login": h.USER, "role": "user"})
    h.request(words, remote=h.USER, status=403)
    h.request(words, {"words": []}, remote=h.USER, status=403)
    error = h.request(words, {"words": [{"word": "heron", "stand_in": "a Heron"}]}, status=400)["error"]
    assert error == "“Write instead” can't contain a word from this list.", error
    error = h.request(words, {"words": [{"word": "server", "stand_in": None}]}, status=400)["error"]
    assert error == "That word is too common: Subfloor uses it in its own names and examples.", error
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
    state, state_run = opened(run), run
    assert len(log) == 1 and "replaced" not in state and state["pull_request"], state
    head = state["pull_request"]["head"]
    assert git("show", head + ":private.md") == text.strip() and git("show", head + ":private.py") == code.strip()
    body = pulls()[-1]["body"]
    assert MAIL in body and MARK in body and leaked not in on_github()
    print("✓ A private repository gets the files and the text as they are; a key is still taken out", flush=True)

    # ---- It turns public after the check before review and before the push
    api(path + "/merge-settings", {"draft_prs": False})
    run_early, log = work({"write": {"docs/early.md": text, "early.py": code}, "answer": f"For {MAIL}."})
    assert len(log) == 1, log
    earlier |= objects() | {p["head"]["ref"] for p in pulls()}
    assert not held(on_github())
    (root / "github-public").touch()
    before = git("for-each-ref")
    error = api("runs/" + run_early["id"] + "/github/open", {}, status=409)["error"]
    assert error == "This repository was private and is public now. Try again to check everything for private details.", error
    assert git("for-each-ref") == before and not held(on_github())
    refused = opened(run_early)["refused"]
    assert {"docs/early.md", "early.py"} == {f["place"] for f in refused["findings"]}, refused
    assert git("for-each-ref") == before and not held(on_github())
    (home / "boundary.json").write_text(json.dumps({"told": {"write": {"early.py": code.replace("/home/wrenlark", "/home/example")
                                                                      .replace(MAIL, "example@example.com")}, "answer": "Out."}}))
    fixed = h.wait_for(api("runs/" + run_early["id"] + "/github/repair", {}), "verified", timeout=60)
    head = opened(fixed)["pull_request"]["head"]
    assert "Ask example@example.com" in git("show", head + ":docs/early.md") and not held(on_github())
    assert git("rev-parse", head + "^{tree}") == fixed["delivery"]["rounds"][-1]["tree"]
    api(path + "/merge-settings", {"draft_prs": True})
    # The words of a pull request from before, sent again on what was last known.
    old = {p["head"]["ref"]: p["number"] for p in json.loads((root / "pulls.json").read_text())}[state["pull_request"]["branch"]]
    h.sql("UPDATE github_projects SET private=true,private_at=now()")
    h.sql(f"UPDATE pull_requests SET described='' WHERE number={old}")
    opened(state_run)
    for _ in range(200):
        body = next(p["body"] for p in json.loads((root / "pulls.json").read_text()) if p["number"] == old)
        if MAIL not in body:
            break
        time.sleep(.1)
    assert "Wrote to example@example.com" in body, body
    print("✓ Public between the check and the push: nothing is sent, the next try finds all of it, and the repair is pushed", flush=True)

    h.sql("UPDATE github_projects SET private_at=NULL")  # As ten minutes later.

    # ---- Text and prose: replaced by the host, before REV. The project's
    # name is in every address of its shells, and what a tool says of itself
    # never leaves.
    h.request(path, {**project, "name": f"{WORD} tools"})
    signature = ("\n\n🤖 Generated with [Claude Code](https://claude.com/claude-code)\n\n"
                 "Co-Authored-By: Claude <noreply@anthropic.com>")
    run, log = work({"write": {"docs/notes.md": text},
                     "answer": f"Fixed for {MAIL}; tried on casey@{HOST} in /home/wrenlark/.cache.{signature}"},
                    prompt=f"Correct addition for {WORD} GITHUB_BOUNDARY")
    assert [entry["told"] for entry in log] == [False], log
    want = ("# Notes\n\nAsk example@example.com, or run `ssh example-2@server-2.example`.\n"
            "Data is in /home/example/.config/calc on server.example.ts.net (192.0.2.10).\nthe project uses it.\n")
    sees = json.loads(reviewed.read_text())
    assert sees["files"]["docs/notes.md"] == want, sees
    assert "+Ask example@example.com" in sees["patch"] and not held(sees["patch"])
    state = opened(run)
    head, (last,) = state["pull_request"]["head"], run["delivery"]["rounds"]
    assert git("rev-parse", head + "^{tree}") == last["tree"] and git("show", head + ":docs/notes.md") == want.strip()
    for _ in range(300):  # It opened before review; the host brings its text up to date by itself.
        if "reviewed by REV 1" in pulls()[-1]["body"]:
            break
        time.sleep(.1)
    pull = pulls()[-1]
    assert pull["title"] == "Correct addition for the project GITHUB_BOUNDARY", pull["title"]
    for sent in (pull["body"], git("log", "-1", "--format=%B", head)):
        assert "Fixed for example@example.com; tried on example-2@server.example in /home/example/.cache." in sent, sent
        assert "Claude" not in sent and "Generated with" not in sent, sent
    dev = "DEV 1 <dev1-the-project-tools@subfloornext.local>"
    said = git("log", "-1", "--format=%an <%ae>%n%(trailers)", head).splitlines()
    assert said == [dev, "Co-authored-by: " + dev], said
    assert "Made by DEV 1, reviewed by REV 1 in Subfloor Next." in pull["body"], pull["body"]
    h.request(path, project)
    assert not held(on_github()), held(on_github())
    found = state["replaced"]["findings"]
    assert {"docs/notes.md", "pull request title", "pull request text"} == {f["place"] for f in found}, found
    assert ("docs/notes.md", 3, "email address", "example@example.com") in places(found), found
    assert ("pull request title", None, "private word", "the project") in places(found), found
    browser("replaced", run)
    print("✓ Public: title, body, commit message and a Markdown file have stand-ins; REV reads the file that is pushed", flush=True)

    # ---- Code goes back to DEV in the same turn
    repaired = "# settings\n\nDATA = '/home/example/.config/calc'\nMAIL = 'example@example.com'\n"
    run, log = work({"write": {"src/config.py": code, "docs/two.md": text}, "answer": "Added settings."},
                    {"write": {"src/config.py": repaired}, "answer": "Uses examples now."})
    assert [(entry["told"], entry["resumed"]) for entry in log] == [(False, False), (True, True)], log
    receipt = log[1]["prompt"]
    assert "- src/config.py:3: home folder, use /home/example\n" in receipt, receipt
    assert "- src/config.py:4: email address, use example@example.com\n" in receipt, receipt
    assert "docs/two.md" not in receipt and not held(receipt), receipt
    assert json.loads(reviewed.read_text())["files"] == {"docs/two.md": want, "src/config.py": repaired}
    state = opened(run)
    assert state["pull_request"] and len(run["delivery"]["rounds"]) == 1 and not held(on_github())
    assert {f["place"] for f in state["replaced"]["findings"]} == {"docs/two.md"}, state["replaced"]
    print("✓ Public: a detail in code goes back to DEV with place, kind and stand-in, and is repaired before review", flush=True)

    # ---- What DEV leaves goes back to it once more
    code = f"MAIL = '{MAIL}'\n"
    run, log = work({"write": {"src/later.py": code}, "answer": "Added it."}, {"answer": "Looks fine."},
                    {"write": {"src/later.py": "MAIL = 'example@example.com'\n"}, "answer": "Out now."})
    assert [(entry["told"], entry["resumed"]) for entry in log] == [(False, False), (True, True), (True, True)], log
    assert "- src/later.py:1: email address, use example@example.com\n" in log[2]["prompt"] and not held(log[2]["prompt"])
    assert "say why with sc work keep" in log[2]["prompt"], log[2]["prompt"]
    state = opened(run)
    assert state["pull_request"] and len(run["delivery"]["rounds"]) == 1 and not held(on_github())
    print("✓ Public: a detail DEV leaves goes back to it once more, in the same turn", flush=True)

    # ---- What it leaves then is refused, waits with its reason, and a person allows one value
    before = git("for-each-ref")
    run, log = work({"write": {"src/mail.py": code}, "answer": "Added it."}, {"answer": "Looks fine."},
                    {"keep": f"People write to {MAIL}, so it has to stay."})
    state = opened(run)
    refused = state["refused"]
    assert len(log) == 3 and state["pull_request"] is None and git("for-each-ref") == before
    assert refused["reason"] == "People write to example@example.com, so it has to stay.", refused
    assert api("check-in")["refusals"][0]["reason"] == refused["reason"]
    assert places(refused["findings"]) == [("src/mail.py", 1, "email address", "example@example.com")], refused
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
    assert len(log) == 1 and git("show", head + ":docs/three.md") == want.replace("example@example.com", MAIL).strip()
    assert f"For {MAIL} on the project." in pulls()[-1]["body"]
    assert held(on_github()) == [MAIL], held(on_github())
    print("✓ Public: what DEV leaves is refused and waits; one value a person allows passes from then on, the others do not", flush=True)

    # ---- A word listed after REV's approval counts at the push, and is not said to a member
    api(path + "/merge-settings", {"draft_prs": False})
    run, log = work({"write": {"src/late.py": "NAME = 'Osprey'\n"}, "answer": "Named it."})
    h.request(words, {"words": [*listed, {"word": "osprey", "stand_in": None}]})
    before = git("for-each-ref")
    refused = opened(run)["refused"]
    assert len(log) == 1 and places(refused["findings"]) == [("src/late.py", 1, "private word", "example")], refused
    assert "osprey" not in json.dumps(refused).lower() and refused["reason"] is None and git("for-each-ref") == before
    error = h.request(words, {"words": [{"word": "example", "stand_in": "sample"}]}, status=400)["error"]
    assert error == "That word is too common: Subfloor uses it in its own names and examples.", error
    h.request(words, {"words": listed})
    api(path + "/merge-settings", {"draft_prs": True})
    print("✓ Public: a word listed after the approval is refused at the push", flush=True)

    # ---- A key is refused in a public repository as before
    key = github_key()
    run, log = work({"write": {"docs/key.md": f"{key} and {TAILNET}\n"}, "answer": "Added a key."}, {"keep": "Kept."})
    refused = opened(run)["refused"]
    assert [(f["place"], f["kind"], f["stand_in"]) for f in refused["findings"]] == [("docs/key.md", "GitHub token", None)], refused
    assert "GitHub token" in log[1]["prompt"] and key not in log[1]["prompt"] and key not in on_github()
    print("✓ Public: a key in a Markdown file is refused, never replaced", flush=True)

    # ---- Units of a sprint side by side: each is cleaned in its own run, and the whole is pushed as reviewed
    h.sql("DELETE FROM github_allowed")
    source = h.repo / "calculator.py"
    source.write_text(source.read_text().replace("a - b", "a + b"))
    merge.git(h.repo, "commit", "-qam", "Correct addition")
    git("fetch", "-q", str(h.repo), "HEAD:refs/heads/main")
    earlier |= objects() | {p["head"]["ref"] for p in pulls()}
    h.request(path, {**project, "mode": "small"})
    shutil.rmtree(home / "holds", ignore_errors=True)
    unit = {"kind": "build", "requires": []}
    kept = f"HOME = '/home/wrenlark/.config'\nMAIL = '{MAIL}'\n"
    plan = [{**unit, "title": "First guide", "task": "Write it. DO " + json.dumps({"write": {"docs/s1.md": f"Ask {MAIL}.\n"}})},
            {**unit, "title": f"Second guide for {WORD}", "task": "Write it. DO " + json.dumps(
                {"write": {"docs/s2.md": f"On {TAILNET}, for {MAIL}.\n", "src/s2.py": kept}})}]
    (home / "boundary.json").write_text(json.dumps({
        "told": {"write": {"src/s2.py": f"HOME = '/home/example/.config'\nMAIL = '{MAIL}'\n"}, "answer": "The folder is out."},
        "again": {"keep": f"{MAIL} is where the program writes to."}}))
    (home / "boundary.log").unlink(missing_ok=True)
    codex = {"provider": "codex", "workload": "medium"}
    run = h.request(path + "/runs", {"kind": "sprint", "selection": codex, "planner": codex, "max_units": 5, "merge_approved": None,
                                     "reviewer": {"provider": "claude", "model": "sonnet", "workload": "medium"},
                                     "prompt": "Write two guides.\nPARALLEL " + json.dumps(plan)})

    def until(check, what):
        for _ in range(900):
            if found := check():
                return found
            time.sleep(.1)
        print(h.sql("SELECT id,kind,step,status,progress,delivery->>'stage',question FROM runs ORDER BY created_at DESC LIMIT 12"))
        print((root / "daemon.log").read_text(errors="replace")[-3000:])
        raise AssertionError(what)

    refused = until(lambda: next((r for r in h.request("check-in").get("refusals", []) if r["run_id"] == run["id"]), None), "the sprint is held")
    assert places(refused["findings"]) == [("src/s2.py", 2, "email address", "example@example.com")], refused
    assert refused["reason"] == "example@example.com is where the program writes to." and not held(json.dumps(refused)), refused
    log = [json.loads(line)["prompt"] for line in (home / "boundary.log").read_text().splitlines()]
    assert len(log) == 2 and "src/s2.py:1" in log[0] and "src/s2.py:1" not in log[1] and "src/s2.py:2" in log[1], log
    assert h.sql(f"SELECT count(*) FROM runs WHERE sprint_run='{run['id']}'") == "2" and not held(on_github())
    api("runs/" + run["id"] + "/github/allow", {"key": refused["findings"][0]["key"]})
    pull = until(lambda: next(iter(pulls()), None), "the sprint's pull request")
    head = git("rev-parse", "refs/heads/" + pull["head"]["ref"])
    assert git("show", head + ":docs/s1.md") == "Ask example@example.com."
    assert git("show", head + ":docs/s2.md") == "On example.ts.net, for example@example.com.", git("show", head + ":docs/s2.md")
    assert MAIL in git("show", head + ":src/s2.py") and held(on_github()) == [MAIL], held(on_github())
    tree = until(lambda: h.sql(f"SELECT delivery#>>'{{rounds,-1,tree}}' FROM runs WHERE id='{run['id']}' "
                               "AND delivery#>>'{rounds,-1,verdict}'='approved'"), "REV approves the whole")
    assert git("rev-parse", head + "^{tree}") == tree
    print("✓ Public: units side by side lose their details each in its own run; what one leaves holds the sprint, with that"
          " unit's reason, and the tree REV approved is the one pushed", flush=True)

    # ---- Read as the push reads it: a moved file adds nothing, a binary one counts
    earlier |= objects() | {p["head"]["ref"] for p in pulls()}
    h.sql("DELETE FROM github_allowed")
    old = "".join(f"line_{n} = {n}\n" for n in range(30)) + f"MAIL = '{MAIL}'\n"
    source = h.repo / "calculator.py"
    source.write_text(source.read_text().replace("a + b", "a - b"))
    (h.repo / "legacy.py").write_text(old)
    merge.git(h.repo, "add", "-A")
    merge.git(h.repo, "commit", "-qm", "Before the check")
    git("fetch", "-q", str(h.repo), "HEAD:refs/heads/main")
    earlier |= objects()
    run, log = work({"write": {"legacy.py": None, "src/moved.py": old + "more = 1\n", "built.bin": f"\0\1\n{MAIL}\0"}, "answer": "Moved."},
                    {"write": {"built.bin": "\0\1\n"}, "answer": "Built without it."})
    assert len(log) == 2 and "- built.bin:2: email address" in log[1]["prompt"] and "moved.py" not in log[1]["prompt"], log
    state = opened(run)
    assert state["pull_request"] and "R" in git("log", "-1", "-M", "--name-status", "--format=", state["pull_request"]["head"]), state
    print("✓ Public: a moved file brings back nothing GitHub has already, and a detail in a binary file goes to DEV", flush=True)

    # ---- No value where only places belong
    dump = subprocess.run(["pg_dump", "--data-only", "-t", "github_refusals", "-t", "github_allowed", "-t", "github_replaced"],
                          check=True, capture_output=True, text=True,
                          env={**h.env, "PGHOST": str(h.state / "pg"), "PGDATABASE": "postgres"}).stdout
    for place, text in {"API": "\n".join(seen), "server log": (root / "daemon.log").read_text(errors="replace"),
                        "findings": dump, "gh log": (root / "github-calls.log").read_text()}.items():
        assert not held(text) and key not in text, (place, held(text))
    print("✓ No value in the findings, the server's answers about them, its log or the gh log", flush=True)
