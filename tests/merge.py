"""The host's merge, run via integration.py --merge.

The server opens draft PRs through the file:// stand-in for GitHub
(git_push.py); the gh fixture answers the watcher from a script per PR and
merges by squash on the stand-in's main (github_pr.py). Nothing merges
without the operator's grant, and only the reviewed tree at the PR head."""
import fcntl
import json
import os
import subprocess
import time
import uuid

import git_push
import pr_watch

REPO = git_push.REPO
TESTS = pr_watch.TESTS
ALLOWED = git_push.ALLOWED
run_check = pr_watch.run_check
LOG = []


def until(check, timeout=20, step=0.03, what="condition"):
    try:
        return pr_watch.until(check, timeout, step, what)
    except AssertionError:
        # The server's own words about merges, to say why it waited.
        lines = LOG[0].read_text(errors="replace").splitlines() if LOG else []
        print("\n".join([line for line in lines if "erge" in line or "panic" in line][-30:]), flush=True)
        if LOG:
            print(LOG[1]("SELECT number,state,draft,head_sha,observed_head,ci_state,ci_head,mergeable_state,merge_wait,"
                         "merge_next_at,merge_checked_at,next_poll_at,failure_class FROM pull_requests ORDER BY number"))
            print(LOG[1]("SELECT pull_request,state,checkout,note,next_follow_at,followed_at FROM merges"))
            print(LOG[1]("SELECT kind,pr_id,sprint_run_id,via,revoked_at FROM merge_grants"))
        raise


def install(h):
    pr_watch.install(h)


def git(repo, *args):
    return git_push.git("-C", str(repo), "-c", "user.name=Test", "-c", "user.email=test@example.test",
                        "-c", "core.hooksPath=/dev/null", *args)


def exercise(h, project, fresh):
    request, root, repo = h.request, h.state.parent, h.repo
    remote = git_push.remote_root(h) / f"{REPO}.git"
    plan_file, merges_log = root / "watch.json", root / "merge-calls.log"
    calls_file, deleted_log, config = root / "github-calls.log", root / "deleted-refs.log", root / "merge.json"
    path = "projects/" + project["id"]
    settings = path + "/github"
    seen = []
    LOG.extend([root / "daemon.log", h.sql])

    def api(*args, **kwargs):
        result = request(*args, **kwargs)
        seen.append(json.dumps(result))
        return result

    def script(number, steps):
        with (root / "watch.lock").open("a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            plan = json.loads(plan_file.read_text()) if plan_file.exists() else {}
            old = {k: v for k, v in plan.get(str(number), {}).items() if k in ("current", "head")}
            if "head" in steps[0]:
                # GitHub knows a moved head at once, also for a merge under way.
                old["head"] = steps[0]["head"]
            plan[str(number)] = {"steps": steps, "at": 0, **old}
            plan_file.write_text(json.dumps(plan))

    def green(**extra):
        return {"checks": [run_check("Tests")], "mergeable": "clean", "title": "Fix addition", **extra}

    def view(run):
        return api("runs/" + run["id"] + "/github/watch")

    def merge_of(run):
        return view(run)["merge"]

    def waits(run, wait, reason=None):
        try:
            return until(lambda: (m := merge_of(run))["wait"] == wait and (reason is None or m["reason"] == reason)
                         and m, what=wait)
        except AssertionError:
            print(json.dumps(view(run)), flush=True)
            raise

    def merged_calls():
        return [json.loads(line) for line in merges_log.read_text().splitlines()] if merges_log.exists() else []

    def grants():
        return int(h.sql("SELECT count(*) FROM merge_grants WHERE kind='pr'"))

    def policy(ci, required=None):
        current = request(settings)
        return request(settings, {"revision": current["revision"], "repository": REPO, "ci": ci,
                                  "required": required or []})

    def owning(run):
        return h.sql(f"SELECT status,progress,delivery::text,answer,finished_at FROM runs WHERE id='{run['id']}'")

    def grant(number, **kwargs):
        return api(f"{path}/pull-requests/{number}/merge", {}, **kwargs)

    def open_pr(run, steps):
        counter = root / "pull-counter"
        number = int(counter.read_text()) + 1 if counter.exists() else 7
        script(number, steps)
        opened = api("runs/" + run["id"] + "/github/open", {})["pull_request"]
        assert opened["number"] == number, opened
        return opened

    def settle(run, reads=3):
        """A few watcher reads after the last change, so a pass had its chance."""
        pr = h.sql(f"SELECT id FROM pull_requests WHERE run_id='{run['id']}'")
        start = int(h.sql(f"SELECT count(*) FROM pr_transitions WHERE pull_request='{pr}'"))
        count = len(watch_reads(run))
        until(lambda: len(watch_reads(run)) >= count + reads, what="watcher reads")
        time.sleep(0.2)
        return start

    def watch_reads(run):
        number = h.sql(f"SELECT number FROM pull_requests WHERE run_id='{run['id']}'")
        lines = (root / "watch-calls.log").read_text().splitlines() if (root / "watch-calls.log").exists() else []
        return [line for line in lines if line.endswith(f"/pulls/{number}")]

    def main_tip():
        return git_push.git("--git-dir", str(remote), "rev-parse", "refs/heads/main")

    # The checkout is on the default branch, connected, with CI Off.
    if git(repo, "symbolic-ref", "--short", "HEAD") != "main":
        git(repo, "branch", "-m", "main")
    editor = {"provider": "codex", "workload": "medium"}
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}
    turn = {"prompt": "Correct addition", "kind": "build", "selection": editor, "reviewer": reviewer}
    request(path, {**project, "mode": "small"})
    policy("off")
    # This suite opens its PRs by hand and scripts what CI says; draft_pr.py has the rest.
    request(path + "/merge-settings", {"draft_prs": False, "merge_deploys": False})
    # Every piece of work is approved against the same base before anything merges.
    runs = [h.wait_for(request(path + "/runs", turn), "verified") for _ in range(4)]
    sprint_turn = {**turn, "kind": "sprint", "planner": None, "merge_approved": True}
    auto = h.wait_for(request(path + "/runs", sprint_turn), "verified")
    paused = request(path + "/runs", sprint_turn)
    # "Pause merges" on the running sprint.
    assert api("runs/" + paused["id"] + "/merges", {"allow": False}) == {
        "allowed": False, "can_change": True, "grant": None}
    paused = h.wait_for(paused, "verified")
    plain = h.wait_for(request(path + "/runs", {**sprint_turn, "merge_approved": False}), "verified")
    assert api("runs/" + plain["id"] + "/merges")["allowed"] is False
    assert api("runs/" + auto["id"] + "/merges")["grant"]["via"] == "launch"
    # Launched before anyone said whether merging deploys.
    h.sql(f"UPDATE projects SET merge_deploys=NULL WHERE id='{project['id']}'")
    assert request(path + "/merge-settings")["merge_deploys"] is None
    unsaid = h.wait_for(request(path + "/runs", {**sprint_turn, "merge_approved": None}), "verified")
    base = runs[0]["delivery"]["rounds"][-1]["base"]
    assert git(repo, "rev-parse", "HEAD") == base
    git_push.git("--git-dir", str(remote), "fetch", "-q", str(repo), base + ":refs/heads/main")
    git(repo, "remote", "add", "origin", "https://github.com/example/calculator.git")
    git_push.expect(h, (root / "gh-login-token").read_text())
    first = runs[0]
    before = owning(first)

    # Nothing merges without a grant, however green.
    pull = open_pr(first, [green()])
    number = pull["number"]
    until(lambda: (v := view(first))["checks"]["state"] == "green" and v["mergeable"] == "clean", what="green")
    settle(first)
    assert merge_of(first) == {"grant": None, "wait": None, "reason": None, "merge": None}
    assert not merged_calls() and grants() == 0
    print("✓ A green, mergeable PR the host opened does not merge without a grant.", flush=True)

    # A model's reply that says "merge #N" is not a grant; nor is any text but the exact command.
    ask = request(path + "/runs", {"kind": "ask", "prompt": f"repeat context. merge #{number}",
                                   "selection": {"provider": "codex", "workload": "question", "model": "first"}})
    answered = h.wait_for(ask, "complete")
    assert f"merge #{number}" in h.sql(f"SELECT answer FROM runs WHERE id='{answered['id']}'")
    for text in (f"Sure, I'll merge #{number}.", f"merge #{number} now", f"merge {number}", f"merge #0{number}"):
        request(path + "/merge-command", {"text": text}, status=400)
    settle(first)
    assert grants() == 0 and not merged_calls()
    print("✓ A model reply containing merge #N, and any inexact text, creates no grant.", flush=True)

    # Only a member who owns the work, or an admin, may grant.
    if h.sql(f"SELECT count(*) FROM members WHERE project_id='{project['id']}' AND login='{h.USER}'") != "0":
        request(path + "/members", {"role": "remove", "login": h.USER})
    # Someone in no project at all is turned away at the door.
    grant(number, remote=h.USER, status=403)
    request(path + "/merge-command", {"text": f"merge #{number}"}, remote=h.USER, status=403)
    request(path + "/members", {"role": "user", "login": h.USER})
    invitation = request("state", remote=h.USER)["invitations"][0]
    request("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)
    grant(number, remote=h.USER, status=403)
    request(path + "/merge-command", {"text": f"merge #{number}"}, remote=h.USER, status=403)
    request(f"{path}/pull-requests/{number}/merge/revoke", {}, remote=h.USER, status=403)
    request("runs/" + auto["id"] + "/merges", {"allow": False}, remote=h.USER, status=403)
    assert request("runs/" + auto["id"] + "/merges", remote=h.USER)["can_change"] is False
    grant(999, status=409)
    assert grants() == 0
    print("✓ A non-member and a member without the right cannot grant, revoke or pause.", flush=True)

    # A revoked grant does not merge.
    policy("required", [TESTS])
    script(number, [{"checks": [run_check("Tests", "in_progress")], "mergeable": "clean"}])
    until(lambda: view(first)["checks"]["state"] == "pending", what="pending before the grant")
    granted = grant(number)["merge"]
    assert granted["grant"]["kind"] == "pr" and granted["grant"]["by_owner"] and granted["grant"]["via"] == "button"
    assert granted == grant(number)["merge"], "granting again is the same grant"
    waits(first, "checks_running")
    revoked = api(f"{path}/pull-requests/{number}/merge/revoke", {})["merge"]
    assert revoked["grant"] is None and revoked["wait"] is None
    script(number, [green()])
    until(lambda: view(first)["checks"]["state"] == "green", what="green after revoke")
    settle(first)
    assert not merged_calls() and merge_of(first)["grant"] is None
    print("✓ A revoked grant does not merge.", flush=True)

    # Each waiting reason, in a few words; the work is never failed.
    script(number, [{"checks": [run_check("Tests", "in_progress")], "mergeable": "clean"}])
    until(lambda: view(first)["checks"]["state"] == "pending", what="pending")
    cli = h.cli("merge", project["id"], f"#{number}")
    assert cli["merge"]["grant"]["via"] == "cli"
    waits(first, "checks_running")
    script(number, [{"checks": [run_check("Tests", conclusion="failure")], "mergeable": "clean"}])
    waits(first, "checks_failed")
    script(number, [green(mergeable="behind")])
    waits(first, "behind")
    script(number, [green(mergeable="dirty")])
    waits(first, "conflicted")
    # Blocked is never tried: a token that may bypass a review would merge past it.
    script(number, [green(mergeable="blocked")])
    waits(first, "blocked")
    assert not merged_calls() and view(first)["draft"]
    asked = request("check-in")["merges"]
    assert [(m["number"], m["wait"], m["url"]) for m in asked] == [
        (number, "blocked", f"https://github.com/{REPO}/pull/{number}")], asked
    assert request("check-in", remote=h.USER).get("merges", []) == []
    # GitHub says clean but refuses for a missing review: the merge waits on you.
    config.write_text(json.dumps({"refuse": "review"}))
    script(number, [green()])
    waits(first, "approval")
    assert [m["wait"] for m in request("check-in")["merges"]] == ["approval"]
    config.write_text(json.dumps({"refuse": "rule"}))
    script(number, [green(mergeable="unstable")])
    waits(first, "rule", "Commits must have verified signatures.")
    assert request("check-in").get("merges", []) == []
    # Move the head before GitHub stops refusing, or a retry merges in between.
    moved = "d" * 40
    script(number, [green(head=moved)])
    config.unlink()
    waits(first, "head_moved")
    assert owning(first) == before
    assert h.sql(f"SELECT state FROM pull_requests WHERE number={number}") == "open"
    assert len(merged_calls()) >= 2 and all(c["sha"] == pull["head"] for c in merged_calls())
    assert main_tip() == base and not view(first)["draft"]
    print("✓ Checks running, checks failed, behind, conflicted, blocked (never tried), review required, a named rule "
          "and a moved head each wait with their words; the work is not failed.", flush=True)

    # Advisory red doesn't block; Required red does (above). Granted again by chat.
    api(f"{path}/pull-requests/{number}/merge/revoke", {})
    policy("advisory")
    script(number, [{"checks": [run_check("Tests", conclusion="failure")], "mergeable": "clean", "title": "Fix addition"}])
    until(lambda: (v := view(first))["head"] == pull["head"] and v["checks"]["state"] == "red", what="advisory red")
    refused = len(merged_calls())
    commanded = api(path + "/merge-command", {"text": f"Merge #{number}.", "request_id": str(uuid.uuid4())})
    assert commanded["merge"]["grant"]["via"] == "chat"
    done = until(lambda: (m := merge_of(first))["merge"] and m["merge"]["state"] == "merged" and m, what="merged")
    merge_sha = done["merge"]["sha"]
    assert main_tip() == merge_sha
    assert git_push.git("--git-dir", str(remote), "log", "-1", "--format=%s", merge_sha) == f"Fix addition (#{number})"
    # GitHub is the author of a squash merge, so its message names the shell.
    trailers = git_push.git("--git-dir", str(remote), "log", "-1", "--format=%(trailers:key=Co-authored-by,valueonly)", merge_sha)
    assert trailers.strip() == "DEV 1 <dev1-calculator@subfloornext.local>", trailers
    assert git_push.git("--git-dir", str(remote), "rev-parse", merge_sha + "^{tree}") == \
        first["delivery"]["rounds"][-1]["tree"]
    assert git_push.git("--git-dir", str(remote), "rev-parse", merge_sha + "^") == base
    assert len(merged_calls()) == refused + 1
    assert git_push.git("--git-dir", str(remote), "rev-list", "--count", base + "..main") == "1"
    assert h.sql(f"SELECT ci FROM merges WHERE merge_sha='{merge_sha}'") == "advisory_red"
    print("✓ Advisory red does not block; Required red does. One squash merge with the PR title, by chat grant.",
          flush=True)

    # After the merge: the sf/ branch is gone, the checkout follows, and the
    # integration check runs for the merge commit by itself.
    followed = until(lambda: (m := merge_of(first)["merge"])["integration"] and m["checkout"] and m, timeout=40,
                     what="follow-up")
    assert followed["branch_deleted"] and followed["checkout"] == "updated", followed
    assert deleted_log.read_text().splitlines() == [pull["branch"]]
    assert not git_push.git("--git-dir", str(remote), "branch", "--list", pull["branch"])
    assert git(repo, "rev-parse", "HEAD") == git(repo, "rev-parse", "refs/subfloor/base/main") == merge_sha
    assert git(repo, "symbolic-ref", "--short", "HEAD") == "main" and not git(repo, "status", "--porcelain")
    check = until(lambda: (m := merge_of(first)["merge"])["integration"]["status"] in ("passed", "failed", "blocked")
                  and m["integration"], timeout=60, what="integration check")
    row = h.sql(f"SELECT status,number,commit_id FROM acceptance_checks WHERE id='{check['id']}'")
    assert row == f"passed|{number}|{merge_sha}", (row, h.sql(f"SELECT detail FROM acceptance_checks WHERE id='{check['id']}'"))
    until(lambda: view(first)["state"] == "merged", what="watcher saw merged")
    assert owning(first) == before
    print("✓ The sf/ branch is deleted; the clean checkout on main is fast-forwarded and the integration check "
          "runs for the merge commit by itself.", flush=True)

    # Exactly once across a restart between deciding and recording.
    second = runs[1]
    policy("off")
    config.write_text(json.dumps({"hold": True}))
    pull2 = open_pr(second, [green()])
    until(lambda: view(second)["mergeable"] == "clean", what="second clean")
    grant(pull2["number"])
    until(lambda: (root / "merge-held").exists(), what="merge held")
    assert h.sql(f"SELECT m.state FROM merges m JOIN pull_requests p ON p.id=m.pull_request WHERE p.number={pull2['number']}") == "merging"
    h.stop()
    (root / "merge-release").touch()
    config.unlink()
    h.launch()
    recorded = until(lambda: (m := merge_of(second))["merge"] and m["merge"]["state"] == "merged" and m, what="recorded")
    assert recorded["merge"]["sha"] == main_tip()
    assert [c["number"] for c in merged_calls()].count(pull2["number"]) == 1
    assert h.sql(f"SELECT count(*) FROM merges m JOIN pull_requests p ON p.id=m.pull_request WHERE p.number={pull2['number']}") == "1"
    until(lambda: merge_of(second)["merge"]["checkout"], timeout=40, what="second follow-up")
    print("✓ A restart between deciding and recording still merges exactly once.", flush=True)

    # A dirty checkout is left alone with one line; the next Build still starts from the merge.
    third = runs[2]
    (repo / "calculator.py").write_text((repo / "calculator.py").read_text() + "# local edit\n")
    edited = (repo / "calculator.py").read_text()
    head_before = git(repo, "rev-parse", "HEAD")
    pull3 = open_pr(third, [green()])
    until(lambda: view(third)["mergeable"] == "clean", what="third clean")
    grant(pull3["number"])
    left = until(lambda: (m := merge_of(third)["merge"]) and m["checkout"] and m, timeout=40, what="dirty follow-up")
    assert left["checkout"] == "dirty" and left["integration"] is None, left
    assert git(repo, "rev-parse", "HEAD") == head_before and (repo / "calculator.py").read_text() == edited
    assert git(repo, "rev-parse", "refs/subfloor/base/main") == left["sha"] == main_tip()
    later = h.wait_for(request(path + "/runs", {**turn, "prompt": "Correct addition REV_SERVICE"}), "verified")
    assert later["delivery"]["rounds"][0]["base"] == left["sha"], later["delivery"]["rounds"][0]
    git(repo, "checkout", "--", "calculator.py")
    print("✓ A dirty checkout is left alone with a one-line note; the next Build starts from the merge commit.",
          flush=True)

    # On another branch with a local commit: left alone, the commit kept.
    fourth = runs[3]
    git(repo, "checkout", "-q", "-b", "local-work")
    (repo / "notes.txt").write_text("mine\n")
    git(repo, "add", "notes.txt")
    git(repo, "commit", "-qm", "local work")
    local = git(repo, "rev-parse", "HEAD")
    # A Build on this branch starts from its own HEAD, not the fetched default branch.
    side = h.wait_for(request(path + "/runs", {**turn, "prompt": "Correct addition REV_SERVICE"}), "verified")
    assert side["delivery"]["rounds"][0]["base"] == local, side["delivery"]["rounds"][0]
    pull4 = open_pr(fourth, [green()])
    until(lambda: view(fourth)["mergeable"] == "clean", what="fourth clean")
    grant(pull4["number"])
    try:
        other = until(lambda: (m := merge_of(fourth)["merge"]) and m["checkout"] and m, timeout=40,
                      what="branch follow-up")
    except AssertionError:
        print(json.dumps(merge_of(fourth)), h.sql(f"SELECT git_handoff(r,c.project_id,true) FROM runs r "
              f"JOIN conversations c ON c.id=r.conversation_id WHERE r.id='{fourth['id']}'"), flush=True)
        raise
    assert other["checkout"] == "other_branch", other
    assert git(repo, "symbolic-ref", "--short", "HEAD") == "local-work" and git(repo, "rev-parse", "HEAD") == local
    git(repo, "checkout", "-q", "main")
    # Back on main with the commit there too: diverged, never reset.
    git(repo, "merge", "-q", "--ff-only", "local-work")
    print("✓ A checkout on another branch is left alone with a one-line note and its local commits.", flush=True)

    # A sprint launched with "Merge approved units" merges its approved PR with no click;
    # "Pause merges" stopped the other one.
    pull5 = open_pr(auto, [green()])
    sprinted = until(lambda: (m := merge_of(auto))["merge"] and m["merge"]["state"] == "merged" and m, what="sprint merged")
    assert sprinted["grant"]["kind"] == "sprint" and sprinted["grant"]["via"] == "launch"
    diverged = until(lambda: (m := merge_of(auto)["merge"])["checkout"] and m, timeout=40, what="sprint follow-up")
    assert diverged["checkout"] == "diverged" and git(repo, "rev-parse", "HEAD") == local, diverged
    pull6 = open_pr(paused, [green()])
    until(lambda: view(paused)["mergeable"] == "clean", what="paused clean")
    settle(paused)
    assert merge_of(paused)["grant"] is None and merge_of(paused)["merge"] is None
    assert pull6["number"] not in [c["number"] for c in merged_calls()]
    assert h.cli("merges", paused["id"])["allowed"] is False
    allowed = h.cli("merges", paused["id"], "--allow")
    assert allowed["allowed"] is True and allowed["grant"]["via"] == "button"
    until(lambda: (m := merge_of(paused))["merge"] and m["merge"]["state"] == "merged", what="allowed merged")
    until(lambda: merge_of(paused)["merge"]["checkout"], timeout=40, what="allowed follow-up")
    print("✓ A sprint launched with merges allowed merges with no click; Pause merges stops it until allowed.",
          flush=True)

    # Nobody said yet whether merging deploys: approved and green, it merges all the same.
    open_pr(unsaid, [green()])
    went = until(lambda: (m := merge_of(unsaid))["merge"] and m["merge"]["state"] == "merged" and m, what="unsaid merged")
    assert went["grant"]["kind"] == "sprint" and went["grant"]["via"] == "launch", went
    until(lambda: merge_of(unsaid)["merge"]["checkout"], timeout=40, what="unsaid follow-up")
    asked = request(path + "/merge-settings")
    assert asked["merge_deploys"] is None and asked["can_edit"] is True, asked
    git(repo, "symbolic-ref", "refs/remotes/origin/HEAD", "refs/remotes/origin/main")
    assert request(path + "/merge-settings")["branch"] == "main"
    assert h.cli("merge", project["id"], "--deploys", "off")["merge_deploys"] is False
    print("✓ An approved sprint merges also while nobody has said whether merging deploys. The question stays open.", flush=True)

    # Merged work can't be granted or revoked again; nothing outside sf/ can be deleted.
    grant(number, status=409)
    request(f"{path}/pull-requests/{number}/merge/revoke", {}, status=409)
    assert all(line.startswith("sf/") for line in deleted_log.read_text().splitlines())
    assert len(deleted_log.read_text().splitlines()) == 7, deleted_log.read_text()
    # Follow-checkout off: the checkout stays where it is.
    request(path + "/merge-settings", {"follow_checkout": False}, remote=h.USER, status=403)
    assert h.cli("merge", project["id"], "--follow-checkout", "off")["follow_checkout"] is False
    assert request(path + "/merge-settings")["follow_checkout"] is False
    print("✓ Merged PRs refuse another grant; only sf/ branches were deleted; the follow setting is admin-only.",
          flush=True)

    # The token reached only the sandboxed children; every gh call on the closed list.
    login_token = (root / "gh-login-token").read_text()
    calls = calls_file.read_text().splitlines()
    for line in calls:
        assert any(rule.fullmatch(line) for rule in ALLOWED), line
    assert not [c for c in calls if "pulls?state=" in c]
    dump = subprocess.run(["pg_dump", "--data-only"], check=True, capture_output=True, text=True,
                          env={**h.env, "PGHOST": str(h.state / "pg"), "PGDATABASE": "postgres"}).stdout
    places = {
        "API responses": "\n".join(seen),
        "gh argument and call logs": (root / "github.log").read_text() + calls_file.read_text(),
        "gh environment log": (root / "gh-env.log").read_text(),
        "merge calls": merges_log.read_text(),
        "server log": (root / "daemon.log").read_text(errors="replace"),
        "database": dump,
        "push child arguments and environment": (git_push.remote_root(h) / "processes.log").read_text(errors="replace"),
        "project config": (repo / ".git" / "config").read_text(),
    }
    for place, text in places.items():
        where = [line.replace(login_token, "<token>")[:300] for line in text.splitlines() if login_token in line]
        assert not where, (place, where)
    assert not os.path.exists(repo / ".git" / "FETCH_HEAD") or login_token not in (repo / ".git" / "FETCH_HEAD").read_text()
    log = (root / "daemon.log").read_text(errors="replace")
    assert "PRIVATE_" not in "\n".join(line for line in log.splitlines() if line.startswith("Merge"))
    print("✓ The token reached only the sandboxed fetch and push children; only closed-list gh calls.", flush=True)

    screenshots(h, project, first)


def screenshots(h, project, run):
    """The per-work line and each waiting reason, in light and dark."""
    pr = h.sql(f"SELECT id FROM pull_requests WHERE run_id='{run['id']}'")
    h.sql(f"CREATE TABLE merge_shot AS SELECT * FROM merges WHERE pull_request='{pr}'")
    h.sql(f"DELETE FROM merges WHERE pull_request='{pr}'")
    h.sql(f"UPDATE pull_requests SET state='open',draft=false,observed_head=head_sha,ci_head=head_sha,ci_state='green',"
          f"failure_class=NULL,next_poll_at=NULL,last_ok_at=now() WHERE id='{pr}'")
    reasons = {
        "checks_running": ("pending", None), "checks_failed": ("red", None), "approval": ("green", None),
        "blocked": ("green", None),
        "rule": ("green", "Commits must have verified signatures."), "behind": ("green", None),
        "conflicted": ("green", None), "head_moved": ("green", None),
    }
    for name, (ci, reason) in reasons.items():
        value = "NULL" if reason is None else "'" + reason + "'"
        h.sql(f"UPDATE pull_requests SET merge_wait='{name}',merge_reason={value},ci_state='{ci}',merge_next_at=NULL "
              f"WHERE id='{pr}'")
        for theme in ("Light", "Dark"):
            shoot(h, project, run, name, theme)
    h.sql(f"UPDATE pull_requests SET merge_wait=NULL,merge_reason=NULL,state='merged',ci_state='green' WHERE id='{pr}'")
    h.sql("INSERT INTO merges SELECT * FROM merge_shot; DROP TABLE merge_shot")
    for theme in ("Light", "Dark"):
        shoot(h, project, run, "merged", theme)
    print("✓ The per-work line, merged and each waiting reason, in light and dark.", flush=True)


def shoot(h, project, run, name, theme):
    fixture = {"project": project["id"], "run": run["id"], "name": name, "theme": theme}
    subprocess.run(["node", "tests/merge.mjs", str(h.port), json.dumps(fixture)], check=True)
