"""Draft pull requests before review, run via integration.py --draft-pr.

A round that goes to REV is pushed and opened as a draft by itself, so CI and
REV run at the same time. git_push.py's file:// repository and the gh fixture
stand in for GitHub; ci.json says what CI reports per commit (github_pr.py)."""
import json
import os
import secrets
import subprocess
import time
import uuid
from pathlib import Path

import git_push
import github_boundary
import merge
import pr_watch
from waiting import until

REPO = git_push.REPO
NOT_YET = "**Not reviewed yet.**"
# This suite adds the PR's text and the failing checks' output to the list.
ALLOWED = git_push.ALLOWED + [git_push.re.compile(rule) for rule in (
    rf"PATCH /repos/{REPO}/pulls/\d+",
    rf"GET /repos/{REPO}/actions/jobs/\d+/logs",
    rf"GET /repos/{REPO}/check-runs/\d+(/annotations\?per_page=100)?",
)]


def install(h):
    pr_watch.install(h)


def job(name, conclusion="success", **extra):
    return {"name": name, "status": "completed" if conclusion else "in_progress", "conclusion": conclusion, **extra}


def exercise(h, project, fresh):
    request, root, sql = h.request, h.state.parent, h.sql
    remote = git_push.remote_root(h) / f"{REPO}.git"
    ci_file, pulls_file, calls = root / "ci.json", root / "pulls.json", root / "github-calls.log"
    path = "projects/" + project["id"]
    codex_holds, claude_holds = Path(h.env["CODEX_HOME"]) / "holds", Path(h.env["CLAUDE_CONFIG_DIR"]) / "holds"
    git_push.expect(h, (root / "gh-login-token").read_text())
    seen = []

    def api(*args, **kwargs):
        result = request(*args, **kwargs)
        seen.append(json.dumps(result))
        return result

    def git(*args):
        return git_push.git("--git-dir", str(remote), *args)

    def branches():
        return git("for-each-ref", "--format=%(refname:short)", "refs/heads/sf").split()

    def pulls():
        return json.loads(pulls_file.read_text()) if pulls_file.exists() else []

    def logged():
        return calls.read_text().splitlines() if calls.exists() else []

    def head_of(pull):
        return git("rev-parse", "refs/heads/" + pull["head"]["ref"])

    log = "2026-01-02T03:04:05.1234567Z starting\n2026-01-02T03:04:06.1234567Z E  assert add(0, 0) == 1\n##[error]exit 1\nCleaning up\n"

    def ci(rounds, text=log):
        """CI for the work that starts now. What earlier work saw stays."""
        old = json.loads(ci_file.read_text()) if ci_file.exists() else {"commits": {}, "rounds": {}}
        commits = old["commits"]
        for pull in pulls():
            if pull["head"]["ref"] in branches():
                shas = git("rev-list", "main.." + pull["head"]["ref"]).split()
                for n, sha in enumerate(reversed(shas), 1):
                    commits.setdefault(sha, old["rounds"].get(str(n), []))
        write({"commits": commits, "rounds": rounds, "log": text})

    def write(data):
        part = ci_file.with_suffix(".part")
        part.write_text(json.dumps(data))
        part.replace(ci_file)

    def report(sha, checks):
        """CI changes its mind about one commit."""
        data = json.loads(ci_file.read_text())
        data["commits"][sha] = checks
        write(data)

    def work(prompt, **extra):
        return request(path + "/runs", {
            "prompt": "Correct addition " + prompt, "kind": "build",
            "selection": {"provider": "codex", "workload": "medium"},
            "reviewer": {"provider": "claude", "model": "sonnet", "workload": "medium"}, **extra})

    def current(run):
        return next(r for r in request("state?conversation=" + run["conversation_id"])["runs"] if r["id"] == run["id"])

    def shown():
        return api(path + "/pull-requests")

    def watch(run):
        return shown()["pull_requests"].get(run["id"])

    def pull_of(run):
        number = watch(run)["number"]
        return next(p for p in pulls() if p["number"] == number)

    def reviewed(run, draft=True):
        """Marked reviewed here and on GitHub."""
        def check():
            w = watch(run)
            return w and w["reviewed"] and "Approved tree" in pull_of(run)["body"] and pull_of(run)
        pull = until(check, "the reviewed mark")
        assert NOT_YET not in pull["body"] and pull["draft"] is draft, pull
        return pull

    def who(sha):
        return git("log", "-1", "--format=%an <%ae>, %cn <%ce>", sha)

    signed = "DEV 1 <dev1-calculator@subfloornext.local>, Subfloor Next <server@subfloornext.local>"
    unsigned = "Subfloor Next <noreply@subfloor.invalid>"

    def commits(pull, old=0):
        """The branch as one line of commits on the base, all the host's own.
        The first `old` are from before shells signed theirs."""
        ids = git("rev-list", "--first-parent", "--reverse", "main.." + pull["head"]["ref"]).split()
        assert git("rev-parse", ids[0] + "^") == git("merge-base", "main", ids[0])
        for n, sha in enumerate(ids):
            assert len(git("rev-list", "--parents", "-n1", sha).split()) == 2
            assert who(sha) == (f"{unsigned}, {unsigned}" if n < old else signed), who(sha)
        return ids

    def as_before(run, pull):
        """The run's one commit as it was before shells signed theirs."""
        ref = "refs/heads/" + pull["head"]["ref"]
        parent, tree, made_at, message = json.loads(sql(
            f"SELECT jsonb_build_array(parent_sha,tree,made_at,message) FROM branch_commits WHERE run_id='{run['id']}'"))
        old_name, old_mail = "Subfloor Next", "noreply@subfloor.invalid"
        old = subprocess.run(["git", "--git-dir", str(remote), "commit-tree", tree, "-p", parent, "-F", "-"],
                             input=message + "\n", text=True, check=True, capture_output=True, env={
                                 **os.environ, "GIT_AUTHOR_NAME": old_name, "GIT_AUTHOR_EMAIL": old_mail,
                                 "GIT_COMMITTER_NAME": old_name, "GIT_COMMITTER_EMAIL": old_mail,
                                 "GIT_AUTHOR_DATE": f"@{made_at} +0000", "GIT_COMMITTER_DATE": f"@{made_at} +0000"}).stdout.strip()
        git("update-ref", ref, old)
        pulls_file.write_text(json.dumps([{**p, "head": {**p["head"], "sha": old}} if p["number"] == pull["number"] else p
                                          for p in pulls()]))
        sql(f"UPDATE branch_commits SET head_sha='{old}',author=NULL WHERE run_id='{run['id']}'")
        sql(f"UPDATE pull_requests SET head_sha='{old}',observed_head='{old}' WHERE run_id='{run['id']}'")
        return old

    def rounds(run):
        return current(run)["delivery"]["rounds"]

    def hold(name):
        """REV waits for release(name); DEV does not."""
        for folder in (codex_holds, claude_holds):
            folder.mkdir(exist_ok=True)
        (codex_holds / name).touch()
        return "HOLD:" + name

    def release(name):
        (claude_holds / name).touch()

    def settle(run, reads=3):
        """A few more reads of the PR, so a wrong reaction had its chance."""
        number = watch(run)["number"]
        def count():
            return sum(line == f"GET /repos/{REPO}/pulls/{number}" for line in logged())
        start = count()
        # On a slow machine the PR is older here, and an older one is read less often.
        until(lambda: count() >= start + reads, "more reads", timeout=60)
        time.sleep(0.3)

    def browser(name, text, run=None):
        subprocess.run(["node", "tests/draft_pr.mjs", str(h.port), json.dumps(
            {"project": project["id"], "run": run and run["id"], "name": name, "text": text})], check=True)

    # ---- Not connected: everything as before, silently
    repo = h.repo
    if merge.git(repo, "symbolic-ref", "--short", "HEAD") != "main":
        merge.git(repo, "branch", "-m", "main")
    request(path, {**project, "mode": "small"})
    run = h.wait_for(work(""), "verified")
    assert not logged() and sql("SELECT count(*) FROM draft_pulls") == "0"
    assert shown() == {"pull_requests": {}, "notes": {}}
    base = git_push.git("-C", str(repo), "rev-parse", "HEAD")
    git("fetch", "-q", str(repo), base + ":refs/heads/main")
    request(path + "/github", {"repository": REPO, "ci": "off", "required": [], "revision": 0})
    time.sleep(0.5)
    assert not logged() and api("runs/" + run["id"] + "/github/open")["pull_request"] is None
    print("✓ Without a GitHub connection a Build runs as before: no call, no note.", flush=True)

    # ---- Green and approved: the draft is there while REV reviews
    ci({"1": [job("Tests")]})
    run = work(hold("green"))
    watched = until(lambda: (w := watch(run)) and w["checks"]["state"] == "green" and w, "green before REV")
    row = current(run)
    assert row["status"] == "running" and row["delivery"]["stage"] == "review" and not row["git_handoff"]
    assert watched["reviewed"] is False and watched["draft"] is True and not watched["head_moved"], watched
    pull = pull_of(run)
    assert pull["body"].count(NOT_YET) == 1 and "Unreviewed tree" in pull["body"], pull["body"]
    tree = rounds(run)[0]["tree"]
    assert git("rev-parse", head_of(pull) + "^{tree}") == tree
    assert sql(f"SELECT approved_tree IS NULL FROM pull_requests WHERE run_id='{run['id']}'") == "t"
    # The person's word given early waits for REV, however green it is.
    api(f"{path}/pull-requests/{pull['number']}/merge", {"via": "button", "request_id": str(uuid.uuid4())})
    until(lambda: watch(run)["merge"]["wait"] == "review", "the merge waits for REV")
    settle(run)
    assert not (root / "merge-calls.log").exists() and git("rev-parse", "main") == base
    api(f"{path}/pull-requests/{pull['number']}/merge/revoke", {})
    browser("review", r"PR #\d+ · Not reviewed · CI passed$", run)
    browser("settings", "Open a draft PR before review")
    release("green")
    run = h.wait_for(run, "verified")
    pull = reviewed(run)
    assert len(rounds(run)) == 1 and "ci" not in rounds(run)[0]
    assert len(commits(pull)) == 1 and git("rev-parse", "main") == base
    before = len(pulls())
    assert api("runs/" + run["id"] + "/github/open", {})["pull_request"]["number"] == pull["number"]
    assert len(pulls()) == before == 1 and shown()["notes"] == {}
    print("✓ Green and approved: CI ran beside REV on a draft marked not reviewed. Nothing merged it early;"
          " the approval clears the mark on the same PR.", flush=True)

    # ---- Red and approved: DEV repairs the check in the next round
    value = "vault-" + secrets.token_hex(12)
    api("vault/entries", {"name": "Deploy key", "kind": "custom", "value": value})
    ci({"0": [job("Tests")], "1": [job("Lint"), job("Tests", "failure")], "2": [job("Tests")]},
       log.replace("##[error]", f"\x1b[31mtoken {value}\x1b[0m\n##[error]"))
    run = work(hold("red"))
    until(lambda: (w := watch(run)) and w["checks"]["state"] == "red", "red before REV")
    release("red")
    run = h.wait_for(run, "verified")
    first, second = rounds(run)
    assert first["verdict"] == second["verdict"] == "approved", (first, second)
    assert first["ci"] == {"failing": ["Tests"]} and "ci" not in second, (first, second)
    answer = run["answer"]
    assert "DEV repaired the checks. [GitHub Tests=failure base=success log=" in answer, answer
    assert "E  assert add(0, 0) == 1" in answer and "token [redacted secret]" in answer, answer
    assert value not in json.dumps(run) and "Lint=" not in answer and "\\u001b" not in answer
    pull = reviewed(run)
    ids = commits(pull)
    assert len(ids) == 2 and len(pulls()) == 2, (ids, pulls())
    assert [git("rev-parse", i + "^{tree}") for i in ids] == [first["tree"], second["tree"]]
    assert "Review round 2." in sql(f"SELECT message FROM branch_commits WHERE run_id='{run['id']}' AND position=2")
    browser("repaired", r"PR #\d+ · CI passed$", run)
    print("✓ Red and approved: one repair with the check's name, its state on the base and the end of its log,"
          " masked. A second commit on the same branch and PR.", flush=True)

    # ---- Green, changes requested
    ci({"1": [job("Tests")], "2": [job("Tests")]})
    run = h.wait_for(work("REV_REPAIR"), "verified")
    assert [r["verdict"] for r in rounds(run)] == ["changes_requested", "approved"]
    assert not any("ci" in r for r in rounds(run)) and "[GitHub" not in run["answer"]
    assert len(commits(reviewed(run))) == 2 and len(pulls()) == 3
    print("✓ Green with changes requested: the repair round updates the same PR.", flush=True)

    # ---- A branch from before the update: its commit stays, the next one is signed
    ci({"1": [job("Tests")], "2": [job("Tests")]})
    run = work("REV_REPAIR " + hold("before"))
    until(lambda: watch(run), "the draft before REV")
    pull = pull_of(run)
    old = as_before(run, pull)
    release("before")
    run = h.wait_for(run, "verified")
    ids = commits(reviewed(run), old=1)
    assert len(ids) == 2 and ids[0] == old and len(pulls()) == 4, (ids, old)
    print("✓ A branch started before shells signed their commits goes on: the old commit stays, the next is signed.", flush=True)

    # ---- Both at once: one round repairs both
    ci({"1": [job("Tests", "failure", app="checks-app")], "2": [job("Tests")]}, "Two problems")
    run = work("REV_REPAIR " + hold("both"))
    until(lambda: (w := watch(run)) and w["checks"]["state"] == "red", "red before REV")
    release("both")
    run = h.wait_for(run, "verified")
    assert len(rounds(run)) == 2 and rounds(run)[0]["ci"] == {"failing": ["Tests"]}
    assert "DEV repaired both. [GitHub Tests=failure base=did not run" in run["answer"], run["answer"]
    assert "Two problems" in run["answer"] and "src/add.ts:4 unused name" in run["answer"], run["answer"]
    assert len(commits(reviewed(run))) == 2 and len(pulls()) == 5
    print("✓ A red check and REV's findings are repaired in one round.", flush=True)

    # ---- Red on the base already: judged by the models, once
    ci({str(n): [job("Tests", "failure")] for n in range(3)})
    run = work("CI_LEAVE " + hold("base"))
    until(lambda: (w := watch(run)) and w["checks"]["state"] == "red", "red before REV")
    release("base")
    run = h.wait_for(run, "verified")
    known = rounds(run)
    pull = reviewed(run)
    settle(run)
    assert current(run)["status"] == "verified" and len(rounds(run)) == len(known), rounds(run)
    # REV had it on its desk before the first verdict or after DEV left it.
    assert known[-1]["ci"] == {"failing": ["Tests"], "judged": True}, known
    assert "[GitHub Tests=failure base=failure" in known[-1]["evidence"], known
    # DEV changed nothing: the check of the same tree stands and does not run again.
    assert len({(r["tree"], r["verification"]) for r in known}) == 1, known
    assert len(commits(pull)) == 1 and len(pulls()) == 6
    print("✓ A check that was red on the base is judged with that in view, and is not repaired over and over.", flush=True)

    # ---- Red after the approval: the same work repairs it
    ci({"1": [job("Tests", None)], "2": [job("Tests")]})
    decision = request(path + "/decisions", {"body": "Show cents."})["id"]
    run = h.wait_for(work(""), "verified")
    pull = reviewed(run)
    assert len(rounds(run)) == 1 and watch(run)["checks"]["state"] == "pending"
    assert sql(f"SELECT '{decision}'=ANY(session_decisions) FROM runs WHERE id='{run['id']}'") == "t"
    decision = request(path + "/decisions", {"body": "Show whole totals.", "supersedes": decision})["id"]
    later = Path(run["worktree"]) / "example-ci-edit.txt"
    later.write_text("example edit after approval\n")
    keep = later.parent / ".subfloor-outputs" / "keep"
    keep.parent.mkdir(exist_ok=True)
    keep.write_text("example.md\n")
    report(head_of(pull), [job("Tests", "failure")])
    until(lambda: len(rounds(run)) == 2, "the repair round")
    run = h.wait_for(run, "verified")
    assert rounds(run)[0]["ci"] == {"failing": ["Tests"]} and "DEV repaired the checks" in run["answer"]
    assert len(commits(reviewed(run))) == 2 and len(pulls()) == 7
    assert reviewed(run)["number"] == pull["number"]
    saved, = [left for left in run["leftovers"] if left["source"] == "sync"]
    assert saved["saved"] and [file["path"] for file in saved["files"]] == [later.name]
    _, patch = request(f"runs/{run['id']}/leftovers/{saved['id']}", raw=True)
    assert b"+example edit after approval" in patch
    assert b".subfloor-outputs" not in patch
    assert not later.exists() and later.name not in run["diff"]
    print("✓ Approved while CI runs ends as approved. A check that goes red later reopens the same work.", flush=True)

    # ---- The same check-in: the person keeps the approved result
    h.ask_after(project["id"], 1)
    ci({"1": [job("Tests", "failure")]})
    run = work(hold("stop"))
    h.ask_after(project["id"], 5)
    until(lambda: (w := watch(run)) and w["checks"]["state"] == "red", "red before REV")
    release("stop")
    asked = until(lambda: (r := current(run))["status"] == "blocked" and r, "the check-in", timeout=60) \
        if "ci" in until(lambda: rounds(run)[0].get("verdict") and rounds(run)[0], "a verdict", timeout=60) \
        and not rounds(run)[0]["ci"].get("judged") else None
    if asked:
        assert "Round 1 was approved, but checks are still failing on GitHub: Tests" in asked["question"], asked["question"]
        api("runs/" + run["id"] + "/escalation", {"choice": "stop", "round": 1})
    run = h.wait_for(run, "verified")
    assert asked and len(rounds(run)) == 1 and rounds(run)[0]["ci"]["judged"], rounds(run)
    reviewed(run)
    settle(run)
    assert current(run)["status"] == "verified"
    print("✓ Repairs of a check count toward the usual check-in; Stop keeps the approved result.", flush=True)

    # ---- A planned sprint waits for its CI before the merge: a red check goes back first
    ci({"1": [job("Tests", None)], "2": [job("Tests")]})
    # A Live drive ships its card.
    target = next(e for e in request(path + "/environments")["environments"] if e["id"] == project["machine_id"])
    request(path + "/environments", {"action": "configure", "id": target["id"], "revision": target["settings_revision"],
                                     "activate": True, "packs": [], "verify": target["verify"], "live_drive": "echo The result shows"})
    feature = request(path + "/features", {"title": "Late red", "status": "in_progress"})["id"]
    card = lambda: next(f for f in request(path + "/plan")["features"] if f["id"] == feature)["status"]
    # PLN runs on Codex, so only REV holds.
    run = work(hold("sprint"), kind="sprint", planner={"provider": "codex", "workload": "medium"},
               feature_id=feature, live_drive=True, merge_approved=None)
    until(lambda: (w := watch(run)) and w["checks"]["total"], "the sprint's draft", timeout=60)
    browser("board", r"PR #\d+ · Not reviewed · CI 0/1$")
    release("sprint")
    until(lambda: current(run)["delivery"]["stage"] == "merging", "the wait for its merge", timeout=60)
    # CI is Off here: it still waits for the running check.
    until(lambda: watch(run)["merge"]["wait"] == "checks_running", "the merge waits for the running check")
    assert current(run)["status"] == "running" and not current(run)["delivery"]["conclusion"] and card() == "in_progress"
    request("runs/" + run["id"] + "/merges", {"allow": False})
    report(head_of(pull_of(run)), [job("Tests", "timed_out")])
    until(lambda: len(rounds(run)) == 2, "the sprint's repair round", timeout=60)
    until(lambda: current(run)["delivery"]["stage"] == "merging", "the wait after the repair", timeout=60)
    assert not (root / "merge-calls.log").exists() and git("rev-parse", "main") == base and card() == "in_progress"
    assert len(commits(pull_of(run))) == 2 and rounds(run)[1]["verified"]
    # sprint_branch.py merges and concludes one. Here the default branch stays as it is.
    request("runs/" + run["id"] + "/cancel", {})
    h.wait_for(run, "cancelled")
    assert card() == "in_progress"
    print("✓ A planned sprint waits for its running check, repairs a red one and is verified again. It concludes and ships its card only after the merge.", flush=True)

    # ---- The secret check refuses the push: the review goes on
    ci({"1": [job("Tests")]})
    key = github_boundary.github_key()
    (Path(h.env["CODEX_HOME"]) / "boundary.json").write_text(json.dumps({
        "first": {"write": {"tests/sample.txt": f"one\n{key}\n"}, "answer": "Added a sample."},
        "told": {"answer": "The sample is not a real key."}}))
    before = (branches(), len(pulls()))
    run = h.wait_for(work("GITHUB_BOUNDARY"), "verified")
    note = until(lambda: shown()["notes"].get(run["id"]), "the note")
    assert note == "Draft PR held · possible secret found", note
    assert (branches(), len(pulls())) == before and watch(run) is None
    refused, = [r for r in api("check-in").get("refusals", []) if r["run_id"] == run["id"]]
    assert refused["findings"][0]["place"] == "tests/sample.txt"
    objects = git_push.git("--git-dir", str(remote), "cat-file", "--batch-all-objects", "--batch-check").split()
    assert rounds(run)[0]["tree"] not in objects and key not in json.dumps(pulls())
    assert key not in sql("SELECT coalesce(string_agg(message,''),'') FROM branch_commits")
    # A person allows it: the draft follows, reviewed by now.
    api("runs/" + run["id"] + "/github/allow", {"key": refused["findings"][0]["key"]})
    reviewed(run)
    assert shown()["notes"] == {} and not [r for r in api("check-in").get("refusals", []) if r["run_id"] == run["id"]]
    print("✓ A secret stops the push of unreviewed work too: nothing sent, one line, the Build is approved.", flush=True)

    # ---- GitHub down: one line, the Build ends, the draft follows later
    ci({"1": [job("Tests")]})
    before = len(pulls())
    (root / "github-down").touch()
    run = h.wait_for(work(""), "verified")
    note = until(lambda: shown()["notes"].get(run["id"]), "the note")
    assert note == "Draft PR waiting · GitHub didn't answer" and len(pulls()) == before, note
    sql(f"UPDATE draft_pulls SET wait_since=now()-interval '2 hours' WHERE run_id='{run['id']}'")
    waiting = until(lambda: next((s for s in request("check-in").get("standstills", [])
                                 if s["kind"] == "merging_wait" and s["href"].endswith(run["id"])), None),
                    "the overdue ordinary draft")
    assert waiting["buttons"] == {"go": "Try again", "stop": "Stop waiting"}
    request(f"standstills/{waiting['id']}/answer", {"choice": "stop"})
    assert until(lambda: (held := current(run))["on_hold"] and held, "the paused draft")["status"] == "verified"
    (root / "github-down").unlink()
    request("runs/" + run["id"] + "/hold", {"paused": False})
    reviewed(run)
    assert len(pulls()) == before + 1 and shown()["notes"] == {}
    print("✓ GitHub down: one line, and the Build is approved. The PR follows once it answers.", flush=True)

    # The remote refuses the branch: the same, and it is tried again by itself.
    ci({"1": [job("Tests")]})
    (git_push.remote_root(h) / "refuse").touch()
    run = work(hold("refused"))
    note = until(lambda: shown()["notes"].get(run["id"]), "the note")
    assert note == "Draft PR waiting · GitHub refused the branch" and current(run)["status"] == "running", note
    browser("note", "Draft PR waiting · GitHub refused the branch$", run)
    (git_push.remote_root(h) / "refuse").unlink()
    until(lambda: watch(run), "the retry")
    # The note goes right after the PR is saved.
    until(lambda: run["id"] not in shown()["notes"], "the note to go", timeout=5)
    release("refused")
    reviewed(h.wait_for(run, "verified"))
    print("✓ A refused push is one line and is tried again while REV reviews.", flush=True)

    # ---- A restart between the push and the PR, and just after GitHub opened it
    for when in ("before", "after"):
        ci({"1": [job("Tests")]})
        before, opened = len(pulls()), sum(line.startswith("POST") for line in logged())
        (root / "pull-held").unlink(missing_ok=True)
        (root / ("pull-hold-" + when)).touch()
        run = work(hold("restart-" + when))
        until(lambda: (root / "pull-held").exists(), "the PR call")
        branch = sql(f"SELECT branch FROM branch_commits WHERE run_id='{run['id']}'")
        head = git("rev-parse", "refs/heads/" + branch)
        assert sql(f"SELECT count(*) FROM pull_requests WHERE run_id='{run['id']}'") == "0"
        h.stop()
        (root / ("pull-hold-" + when)).unlink()
        h.launch()
        until(lambda: watch(run), "the PR after the restart")
        assert len(pulls()) == before + 1, pulls()
        assert sum(line.startswith("POST") for line in logged()) == opened + (2 if when == "before" else 1)
        assert head_of(pull_of(run)) == head and sql(
            f"SELECT count(*) FROM branch_commits WHERE run_id='{run['id']}'") == "1"
        release("restart-" + when)
        reviewed(h.wait_for(run, "verified", timeout=60))
        assert len(pulls()) == before + 1
    print("✓ A restart between push and PR continues with the same commit and never opens a second PR.", flush=True)

    # ---- Off: nothing before the approval, and the button works as before
    request(path + "/merge-settings", {"draft_prs": False}, remote=h.USER, status=403)
    settings = api(path + "/merge-settings", {"draft_prs": False})
    assert settings["draft_prs"] is False and settings["follow_checkout"] is True
    ci({"1": [job("Tests")]})
    count, queued, before = len(pulls()), sql("SELECT count(*) FROM draft_pulls"), branches()
    run = h.wait_for(work(""), "verified")
    time.sleep(0.5)
    assert (len(pulls()), sql("SELECT count(*) FROM draft_pulls"), branches()) == (count, queued, before)
    assert run["id"] not in shown()["notes"] and watch(run) is None
    opened = api("runs/" + run["id"] + "/github/open", {})
    assert opened["pull_request"]["draft"] and opened["watch"]["reviewed"]
    assert NOT_YET not in pull_of(run)["body"] and len(pulls()) == count + 1
    # Sent just before the update, and the server stopped before it knew.
    pull = pull_of(run)
    old = as_before(run, pull)
    pulls_file.write_text(json.dumps([p for p in pulls() if p["number"] != pull["number"]]))
    sql(f"UPDATE branch_commits SET pushed_at=NULL WHERE run_id='{run['id']}'")
    sql(f"DELETE FROM pull_requests WHERE run_id='{run['id']}'")
    assert api("runs/" + run["id"] + "/github/open", {})["pull_request"]["head"] == old
    assert api(path + "/merge-settings", {"draft_prs": True})["draft_prs"] is True
    print("✓ Turned off, nothing goes to GitHub before the approval, and Open pull request works as before.", flush=True)

    # ---- Another refusal of the PR is not about drafts: as any failure
    def tries(run):
        lines = [json.loads(line) for line in (root / "pull-tries.log").read_text().splitlines()]
        branch = sql(f"SELECT branch FROM branch_commits WHERE run_id='{run['id']}' LIMIT 1")
        return [line["draft"] for line in lines if line["head"] == branch]

    refusal = root / "draft-refusal.json"
    (root / "ordinary-pulls").touch()
    refusal.write_text(json.dumps({"message": "Validation Failed", "errors": [
        {"resource": "PullRequest", "field": "base", "code": "invalid"}]}))
    ci({"1": [job("Tests")]})
    run = work(hold("invalid"))
    note = until(lambda: shown()["notes"].get(run["id"]), "the note")
    assert note == "Draft PR waiting · GitHub didn't open the PR" and watch(run) is None, note
    refusal.unlink()
    until(lambda: watch(run), "the retry")
    assert watch(run)["draft"] and set(tries(run)) == {True}, tries(run)
    assert sql("SELECT count(*) FROM github_projects WHERE no_drafts_revision IS NOT NULL") == "0"
    release("invalid")
    reviewed(h.wait_for(run, "verified"))

    # ---- No draft PRs in this repository: an ordinary one, not reviewed all the same
    refusal.write_text(json.dumps({"message": "Draft pull requests are not supported in this repository."}))
    ci({"1": [job("Tests")], "2": [job("Tests")]})
    run = work("REV_REPAIR " + hold("ordinary"))
    watched = until(lambda: (w := watch(run)) and w["checks"]["state"] == "green" and w, "green before REV")
    assert watched["draft"] is False and watched["reviewed"] is False and tries(run) == [True, False], (watched, tries(run))
    assert pull_of(run)["body"].count(NOT_YET) == 1 and shown()["notes"] == {}
    browser("ordinary", r"PR #\d+ · Not reviewed · CI passed$", run)
    # Green, not a draft and with the person's word: it still waits for REV.
    asked = len(logged())
    api(f"{path}/pull-requests/{watched['number']}/merge", {})
    until(lambda: watch(run)["merge"]["wait"] == "review", "the merge waits for REV")
    settle(run)
    assert not any(line.endswith("graphql") or line.endswith("/merge") for line in logged()[asked:]), logged()[asked:]
    assert not (root / "merge-calls.log").exists() and git("rev-parse", "main") == base
    api(f"{path}/pull-requests/{watched['number']}/merge/revoke", {})
    release("ordinary")
    run = h.wait_for(run, "verified", timeout=60)
    pull = reviewed(run, draft=False)
    assert len(commits(pull)) == 2 and tries(run) == [True, False]
    # Remembered: the next work asks for an ordinary one at once.
    ci({"1": [job("Tests")]})
    run = h.wait_for(work(""), "verified")
    reviewed(run, draft=False)
    assert tries(run) == [False], tries(run)
    # A changed connection asks once more, for a plan that has them by now.
    refusal.unlink()
    saved = request(path + "/github")
    request(path + "/github", {k: saved[k] for k in ("revision", "repository", "ci", "required")})
    print("✓ Where GitHub has no drafts an ordinary PR opens, not reviewed and not merged until REV approves,"
          " and the next work does not try a draft. Another refusal stays a failure.", flush=True)

    # ---- A granted merge: only once REV approved exactly the head
    ci({"1": [job("Tests")], "2": [job("Tests")]})
    run = work("REV_REPAIR " + hold("merge"))
    until(lambda: (w := watch(run)) and w["checks"]["state"] == "green", "green before REV")
    number = watch(run)["number"]
    assert watch(run)["draft"] and tries(run) == [True]
    api(f"{path}/pull-requests/{number}/merge", {})
    until(lambda: watch(run)["merge"]["wait"] == "review", "the merge waits for REV")
    assert sql(f"SELECT '{decision}'=ANY(session_decisions) FROM runs WHERE id='{run['id']}'") == "t"
    request(path + "/decisions", {"body": "Show exact totals.", "supersedes": decision})
    release("merge")
    run = h.wait_for(run, "verified", timeout=60)
    until(lambda: watch(run)["state"] == "merged", "the merge")
    merged, = [json.loads(line) for line in (root / "merge-calls.log").read_text().splitlines()]
    assert merged["number"] == number and len(rounds(run)) == 2
    assert rounds(run)[-1]["check"] == "passed" and rounds(run)[-1]["verdict"] == "approved"
    assert git("rev-parse", merged["sha"] + "^{tree}") == rounds(run)[-1]["tree"] == git("rev-parse", "main^{tree}")
    assert sql(f"SELECT tree FROM merges m JOIN pull_requests p ON p.id=m.pull_request WHERE p.number={number}") == rounds(run)[-1]["tree"]
    print("✓ A merge granted during review happens after the approval, with the reviewed tree only.", flush=True)

    # REV judges an unavailable check and publishes its saved tree. A later
    # local file stays in the checkout and does not change the PR.
    settings = next(p for p in request("state?project=" + project["id"])["projects"]
                    if p["id"] == project["id"])
    request(path, {**settings, "verify": "example-missing-verification-command"})
    ci({"1": [job("Tests")]})
    change = " WRITE " + json.dumps({"example_saved_tree.py": "# example\n"})
    run = work("REV_INLINE " + hold("example-saved-tree") + change)
    active = h.await_input(run, lambda row: row["delivery"]["stage"] == "review", timeout=60)
    leftover = Path(active["worktree"]) / "example-leftover.txt"
    leftover.write_text("example local edit\n")
    release("example-saved-tree")
    done = h.wait_for(run, "verified", timeout=60)
    assert rounds(done)[-1]["check"] == "unavailable"
    assert rounds(done)[-1]["verdict"] == "approved" and done["git_handoff"]
    pull = reviewed(done)
    assert git("rev-parse", head_of(pull) + "^{tree}") == rounds(done)[-1]["tree"]
    assert "example-leftover.txt" not in done["diff"] and leftover.exists()
    left = until(lambda: next((item for item in current(done).get("leftovers") or []
                              if item["source"] == "publication"), None), "the private publication note")
    assert [file["path"] for file in left["files"]] == ["example-leftover.txt"]
    request(path, settings)
    print("✓ An approved unavailable check publishes the saved tree despite a later checkout edit", flush=True)

    # Every gh call was on the closed list; only sf/ branches and the merge
    # moved anything; the sign-in token and the vault value surfaced nowhere.
    for line in logged():
        assert any(rule.fullmatch(line) for rule in ALLOWED), line
    assert all(ref in ("refs/heads/main",) or ref.startswith("refs/heads/sf/")
               for ref in git("for-each-ref", "--format=%(refname)").split())
    token = (root / "gh-login-token").read_text()
    for place in ("\n".join(seen), pulls_file.read_text(), (root / "daemon.log").read_text(errors="replace")):
        assert token not in place and value not in place
    print("✓ Only closed-list GitHub calls, only sf/ branches, no credential anywhere.", flush=True)
