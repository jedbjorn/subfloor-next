"""A sprint on one branch, run via integration.py --sprint-branch.

Units build side by side and land on the sprint's local branch, with and
without GitHub. The whole is reviewed, used once (verified) and merged as one
pull request before PLN concludes. git_push.py's file:// repository and the gh
fixture stand in for GitHub; fixture_parallel.py and fixture_verify.py are the
models. Held turns (HOLD:name) show what runs at the same time."""
import json
import os
import subprocess
import time
import uuid
from pathlib import Path

import draft_pr
import git_push
import merge
from waiting import until

REPO = git_push.REPO
job = draft_pr.job


def exercise(h, project, fresh):
    request, root, sql, repo = h.request, h.state.parent, h.sql, h.repo
    remote = git_push.remote_root(h) / f"{REPO}.git"
    ci_file, pulls_file = root / "ci.json", root / "pulls.json"
    calls, merges_log = root / "github-calls.log", root / "merge-calls.log"
    holds = [Path(h.env["CODEX_HOME"]) / "holds", Path(h.env["CLAUDE_CONFIG_DIR"]) / "holds"]
    for folder in holds:
        folder.mkdir(exist_ok=True)
    path = "projects/" + project["id"]
    git_push.expect(h, (root / "gh-login-token").read_text())
    codex = {"provider": "codex", "workload": "medium"}
    claude = {"provider": "claude", "model": "sonnet", "workload": "medium"}

    def git(*args, **kwargs):
        return git_push.git("--git-dir", str(remote), *args, **kwargs)

    def unit(title, task="", requires=(), kind="build", verify=None, **work):
        found = {"title": title, "kind": kind, "requires": list(requires),
                 "task": (task + " DO " + json.dumps(work)) if work else task}
        return {**found, "verify": verify} if verify else found

    def text(units, says):
        for one in units:
            for marker in ("HOLD:", "REV_"):
                one["task"] = one["task"].replace(marker, marker[:-1] + "~" + marker[-1:])
        says += " Do a live check." if "VERIFY_" in says else ""
        return f"Keep notes beside the calculator. {says}\nPARALLEL " + json.dumps(units)

    def sprint(*units, says="", status=200, **extra):
        return request(path + "/runs", {"prompt": text(list(units), says), "kind": "sprint", "selection": codex,
                                        "reviewer": claude, "planner": codex, "max_units": 5, "merge_approved": None, **extra}, status=status)

    def current(run):
        return next(r for r in request("state?conversation=" + run["conversation_id"])["runs"] if r["id"] == run["id"])

    def board(run):
        return next(r for r in request("state?project=" + project["id"])["sprints"] if r["id"] == run["id"])

    def units(run):
        return {u["unit"]: u for u in board(run).get("unit_runs") or []}

    def unit_run(run, n):
        u = until(lambda: (u := units(run).get(n)) and u.get("run") and u, f"unit {n} started")
        return {"id": u["run"], "conversation_id": u["conversation_id"]}

    def finished(run, timeout=60):
        def ended():
            row = current(run)
            assert row["status"] in ("queued", "running", "verified"), row
            return row["status"] == "verified" and row
        return until(ended, "the end of " + run["id"], timeout)

    def said(row):
        """PLN's summary of a concluded sprint."""
        return row["delivery"]["conclusion"]["summary"]

    def stage(run, name, timeout=60):
        def there():
            row = current(run)
            assert row["status"] in ("queued", "running"), row
            return row["delivery"]["stage"] == name and row
        return until(there, "the stage " + name, timeout)

    def let(name):
        for folder in holds:
            (folder / name).touch()

    def started(name):
        files = [folder / (name + ".started") for folder in holds]
        return sum(len(f.read_text().splitlines()) for f in files if f.exists())

    def steps(run):
        """The kinds of the sprint's own steps, in order."""
        return sql(f"SELECT step FROM runs WHERE parent_run='{run['id']}' ORDER BY created_at,id").splitlines()

    def pulls():
        return json.loads(pulls_file.read_text()) if pulls_file.exists() else []

    def merged():
        return [json.loads(line)["number"] for line in merges_log.read_text().splitlines()] if merges_log.exists() else []

    def watch(run):
        return request(path + "/pull-requests")["pull_requests"].get(run["id"])

    def allow(n):
        return request(f"{path}/pull-requests/{n}/merge", {"via": "button", "request_id": str(uuid.uuid4())})

    def notes(tree="main"):
        return sorted(n for n in git("ls-tree", "--name-only", tree).split() if n.endswith(".txt"))

    def commit(name, body):
        """Someone else's work lands on the default branch."""
        work = root / "someone"
        if not work.exists():
            subprocess.run(["git", "clone", "-q", str(remote), str(work)], check=True)
        merge.git(work, "pull", "-q", "origin", "main")
        (work / name).write_text(body)
        merge.git(work, "add", name)
        merge.git(work, "commit", "-qm", "Change " + name)
        git("fetch", "-q", str(work), "HEAD:refs/heads/main")

    def browse(name, run):
        if os.environ.get("SF_SCREENSHOTS"):
            subprocess.run(["node", "tests/sprint_branch.mjs", str(h.port), json.dumps(
                {"project": project["id"], "run": run["id"], "conversation": run["conversation_id"], "name": name})], check=True)

    if merge.git(repo, "symbolic-ref", "--short", "HEAD") != "main":
        merge.git(repo, "branch", "-m", "main")
    source = repo / "calculator.py"
    source.write_text(source.read_text().replace("a - b", "a + b"))
    (repo / "shared.txt").write_text("".join(f"line {n}\n" for n in range(1, 10)))
    merge.git(repo, "add", "calculator.py", "shared.txt")
    merge.git(repo, "commit", "-qm", "Correct addition")
    base = merge.git(repo, "rev-parse", "HEAD")
    request(path, {**project, "mode": "small"})
    ci_file.write_text(json.dumps({"commits": {}, "rounds": {str(n): [job("Tests")] for n in range(20)}, "log": "E  broken\n"}))

    # ---- Without GitHub: side by side, a dependent one from the approval on, one ending
    unit_title = ("Note one [signed] [invoice amounts](https://example.test/first) and " +
                  "unbroken" * 10 + " through the very last word")
    run = sprint(
        unit(unit_title, "HOLD:a1", write={"one.txt": "1\n"}),
        unit("Note two", "HOLD:a2", write={"two.txt": "2\n"}, verify="Only testable in production."),
        unit(unit_title.replace("/first", "/third"), "HOLD:a3", requires=[1], needs=["one.txt"], without=["two.txt"], write={"three.txt": "3\n"}),
        says="Do a live check.")
    until(lambda: started("a1") and started("a2"), "two DEV steps at once")
    assert not started("a3") and current(run)["delivery"]["flow"] == 2
    trees = {current(unit_run(run, n))["worktree"] for n in (1, 2)}
    assert len({*trees, current(run)["worktree"]}) == 3
    browse("titles", run)
    assert units(run)[1]["title"] == unit_title and unit_title in current(run)["prompt"]
    let("a1")
    until(lambda: started("a3"), "unit 3 once unit 1 is approved")
    assert units(run)[1]["state"] == "done" and units(run)[2]["state"] == "active"
    let("a2")
    let("a3")
    done = finished(run)
    passed = run["id"]
    record = done["delivery"]
    assert record["stage"] == "concluded" and "merged" not in record and len(record["rounds"]) == 1, record
    assert "Merged: nowhere. Verified: True. Left out: nothing. Files: one.txt shared.txt three.txt two.txt." in said(done), said(done)
    assert steps(run) == ["plan", "sync", "check", "review", "conclude"], steps(run)
    first = record["rounds"][0]
    assert first["verified"]["lead"] == first["reviewer"] != first["developer"]
    assert sql(f"SELECT seat,provider,model FROM runs WHERE parent_run='{passed}' AND step='review'") == "REV|claude|sonnet"
    usage = next(u for u in request("models")["recent"] if u["step"] == "review")
    assert (usage["role"], usage["provider"], usage["requested_model"]) == ("REV", "claude", "sonnet")
    results = [(c["criterion"], c["result"]) for c in record["rounds"][0]["verified"]["criteria"]]
    assert results == [("It does what was asked", "seen"), ("Note two", "production")], results
    # Its report lists every unit and what was seen.
    report = request("runs/" + run["id"] + "/report", raw=True)[1].decode()
    assert all(title in report for title in ("Note one", "Note two", "through the very last word", "Seen working", "Only in production")), report
    assert not calls.exists() and merge.git(repo, "rev-parse", "HEAD") == base
    tip = sql(f"SELECT sprint_branch FROM runs WHERE id='{run['id']}'")
    assert merge.git(repo, "log", "--reverse", "--format=%s", f"{base}..{tip}").splitlines()[0] == "Unit 1 · " + unit_title
    assert merge.git(repo, "rev-parse", f"refs/subfloor/sprint/{run['id']}") == tip
    assert "sprint/" not in merge.git(repo, "branch", "--all")
    print("✓ Without GitHub units run side by side. A dependent one starts once the one it needs is approved;"
          " the whole is reviewed, used and concluded once.", flush=True)

    git("fetch", "-q", str(repo), base + ":refs/heads/main")
    request(path + "/github", {"repository": REPO, "ci": "required", "required": [merge.TESTS], "revision": 0})
    request(path + "/merge-settings", {"merge_deploys": False})

    # The required files and working addition are already on main.
    run = sprint(unit("Keep addition", needs=["calculator.py"]), unit("Keep shared notes", needs=["shared.txt"]))
    done = finished(run)
    only, = done["delivery"]["rounds"]
    assert only["check"] == "passed" and only["verdict"] == "approved"
    assert not only["has_patch"] and not done["diff"] and not pulls()
    assert "Merged: nowhere." in said(done)

    # ---- One pull request, one CI run, merged by itself before the conclusion
    run = sprint(
        unit("Second line", "HOLD:b1", replace={"shared.txt": ["line 2\n", "line 2 of unit 1\n"]}),
        unit("Eighth line", "HOLD:b2", replace={"shared.txt": ["line 8\n", "line 8 of unit 2\n"]}),
        unit("Second line again", "HOLD:b3", replace={"shared.txt": ["line 2\n", "line 2 of unit 3\n"]}),
        says="VERIFY_STAY:used")
    until(lambda: started("b1") and started("b2") and "run" in units(run)[3], "two at once, the third in the queue")
    let("b1")
    until(lambda: (u := units(run)) and u[1]["state"] == "done", "unit 1 on the branch")
    let("b2")
    until(lambda: units(run)[2]["state"] == "done", "unit 2 on the branch")
    let("b3")
    until(lambda: started("used"), "the verification", timeout=90)
    second, third = (current(unit_run(run, n))["delivery"]["rounds"] for n in (2, 3))
    # The same file, another place: REV looks again. The same line: DEV first.
    assert second[-1]["sync"]["both"] == ["shared.txt"] and second[-1]["sync"]["sprint"], second[-1]
    assert third[-2]["sync"]["conflicts"] == ["shared.txt"] and third[-1]["sync"]["resolved"], third
    opened = pulls()
    assert len(opened) == 1 and not merged(), opened
    assert current(run)["delivery"]["stage"] == "review" and "conclusion" not in {k for k, v in current(run)["delivery"].items() if v}
    browse("trying", run)
    # ---- A restart in the middle of it, as alpha.37 left it: REV had approved and had a step of its own to try it
    sql(f"""UPDATE runs SET step='verify',marks=marks-'review'-'check' WHERE parent_run='{run['id']}' AND step='review';
        UPDATE runs SET delivery=jsonb_set(delivery,'{{rounds,-1,assessment}}',
            '{{"verdict":"approved","evidence":"I read it.","gaps":"","findings":[]}}') WHERE id='{run['id']}'""")
    h.stop()
    h.launch()
    until(lambda: started("used") == 2, "the verification again", timeout=60)
    let("used")
    done = finished(run)
    n, = merged()
    # The merge names every seat whose unit it holds, once, and no other.
    names = git("log", "-1", "--format=%(trailers:key=Co-authored-by,valueonly)", "main").splitlines()
    assert sorted(filter(None, names)) == [f"DEV {i} <dev{i}-calculator@subfloornext.local>" for i in (1, 2)], names
    assert done["delivery"]["merged"] == git("rev-parse", "main") and f"Merged: #{n}." in said(done), said(done)
    order = steps(run)
    assert order.count("verify") == 1 and "review" not in order and order[-1] == "conclude", order
    assert done["delivery"]["rounds"][-1]["verified"]["criteria"], "tried live"
    pull, = pulls()
    assert all(f"Unit" in pull["body"] or title in pull["body"] for title in ("Second line", "Eighth line")), pull["body"]
    assert "line 8 of unit 2" in git("show", "main:shared.txt") and "<<<<" not in git("show", "main:shared.txt")
    assert sql(f"SELECT count(*) FROM branch_commits b JOIN pull_requests p ON p.run_id=b.run_id WHERE p.number={n}") == "1", "one push"
    assert sql("SELECT count(*) FROM pull_requests p JOIN runs r ON r.id=p.run_id WHERE r.sprint_run IS NOT NULL") == "0"
    browse("concluded", run)
    print("✓ Three units on one file: REV judges two together, DEV resolves the conflict. One pull request, pushed once,"
          " verified, merged by itself, then concluded. A restart in the middle goes on.", flush=True)

    # ---- Only observed, repairable failures go back. Flags are shown in the result.
    before = len(merged())
    run = sprint(unit("Used note", write={"used-note.txt": "u\n"}), unit("Other note", write={"other.txt": "o\n"}), says="VERIFY_FAIL")
    done = finished(run, 90)
    first, second, last = done["delivery"]["rounds"]
    title = "Search returns no results"
    assert first["findings"][1]["title"] == first["verified"]["criteria"][1]["criterion"] == title
    assert [c["result"] for c in first["verified"]["criteria"]] == ["seen", "failed", "flagged", "flagged", "noted"], first["verified"]
    assert second["verdict"] == "changes_requested"
    assert (second["findings"][0]["severity"], second["findings"][0]["title"]) == ("medium", title)
    assert [c["result"] for c in last["verified"]["criteria"]] == ["seen", "flagged"], last["verified"]
    assert last["verdict"] == "approved" and "search.txt" in notes()
    assert sql(f"SELECT count(*) FROM delivery_flags WHERE run_id='{run['id']}'") == "2"
    assert {f["title"] for f in done["delivery_flags"]} == {"Old time zone names are rejected", "The settings check requires a panel that cannot open here"}
    assert set(first["flags"]) == {f["id"] for f in done["delivery_flags"]}
    report = request("runs/" + run["id"] + "/report", raw=True)[1].decode()
    assert all(t in report for t in ("Note · The preview fits on one line", "The field meets the standard.", "Flagged"))
    assert len(merged()) == before + 1 and "used.txt" in notes()
    order = [s for s in steps(run) if s in ("review", "repair", "conclude")]
    assert order == ["review", "repair", "review", "repair", "review", "conclude"], order
    print("✓ Live and review failures under a settled title both reached DEV. A repeated public flag was filed once.", flush=True)

    run = sprint(unit("Flags only", write={"flagged-note.txt": "ok\n"}),
                 unit("Other flag note", write={"flagged-other.txt": "ok\n"}), says="VERIFY_FLAGS_ONLY")
    done = finished(run, 90)
    only, = done["delivery"]["rounds"]
    assert only["verdict"] == "approved" and "repair" not in steps(run)
    assert [c["result"] for c in only["verified"]["criteria"]] == ["flagged", "flagged"]
    assert set(only["flags"]) == {f["id"] for f in done["delivery_flags"]} and len(only["flags"]) == 2
    assert len(merged()) == before + 2 and "flagged-note.txt" in notes()
    print("✓ Two flags without an observed defect pass without a repair, and both flags are shown.", flush=True)

    # ---- It keeps failing: after five rounds the person is asked, and "stop" merges nothing
    before = len(merged())
    run = sprint(unit("Bad note", write={"bad.txt": "b\n"}), unit("Bad other", write={"bad2.txt": "b\n"}), says="VERIFY_NEVER")
    until(lambda: current(run)["delivery"]["stage"] == "escalated", "the question", timeout=180)
    row = current(run)
    assert len(row["delivery"]["rounds"]) == 5 and "Round 5 was approved, but it still fails when it is used" in row["question"], row["question"]
    assert "Nothing is merged." in row["question"] and len(merged()) == before
    assert "token" not in row["board"] and not row["board"]["history"]
    request("runs/" + run["id"] + "/history", {"token": "old", "history": True}, status=409)
    browse("failing", run)
    request("runs/" + run["id"] + "/escalation", {"choice": "stop", "round": 5})
    time.sleep(1)
    assert current(run)["progress"] == "You stopped after round 5. It still fails when it is used.", current(run)["progress"]
    assert len(merged()) == before and "bad.txt" not in notes()
    print("✓ Work that fails when it is used goes back to DEV. Nothing of it is merged, and after five rounds the person is asked.", flush=True)

    # ---- YOLO also reaches PLN at round eight when only the live check is failing.
    run = sprint(unit("Note format", write={"note-format.txt": "note\n"}),
                 unit("Other format", write={"other-format.txt": "other\n"}), says="VERIFY_RESPEC", yolo=True)
    done = finished(run, 180)
    record = done["delivery"]
    assert len(record["rounds"]) == 9 and all(r["verdict"] == "approved" for r in record["rounds"])
    sixth = record["rounds"][5]["verified"]["criteria"][-1]
    assert sixth["criterion"] == "Note 6 is missing" and sixth["result"] == "failed"
    assert steps(run).count("repair") == 8
    assert [(e["round"], e.get("corrected", False)) for e in record["escalations"]] == [(5, False), (8, True)]
    assert [r["round"] for r in record["respecs"]] == [8] and steps(run).count("respec") == 1
    print("✓ Eight live-check failures reach PLN under YOLO even though REV approved every round.", flush=True)

    # ---- REV marks nothing it saw, twice: one card, and the person goes on without it
    run = sprint(unit("Mute note", write={"mute.txt": "m\n"}), unit("Mute other", write={"mute2.txt": "m\n"}), says="VERIFY_MUTE")
    waits = until(lambda: (r := current(run))["status"] == "blocked" and r, "the card")
    last = waits["delivery"]["escalations"][-1]
    assert (last["step"], last["accept"]) == ("review", True) and "marked no result" in waits["question"], waits["question"]
    request("runs/" + run["id"] + "/escalation", {"choice": "accept", "round": last["round"]})
    done = finished(run)
    only, = done["delivery"]["rounds"]
    assert only["accepted"] and "verified" not in only, only
    assert "mute.txt" in notes()

    # ---- Merging deploys to a server: it waits for the click, through a restart and a moved default branch
    request(path + "/merge-settings", {"merge_deploys": True})
    before = len(merged())
    run = sprint(unit("Fifth line", replace={"shared.txt": ["line 5\n", "line 5 of the sprint\n"]}),
                 unit("Click note", write={"click.txt": "c\n"}), says="Do a live check.", merge_approved=True)
    stage(run, "merging")
    n = until(lambda: watch(run), "its pull request")["number"]
    until(lambda: current(run)["progress"] == f"Waits for you to merge #{n}", "what it waits for")
    until(lambda: watch(run)["checks"]["state"] == "green", "green")
    mine, = [m for m in request("check-in")["merges"] if m["number"] == n]
    assert mine["wait"] == "yours", mine
    assert "board" not in board(run)
    request("runs/" + run["id"] + "/history", {"token": "old", "history": True}, status=409)
    browse("waits", run)
    assert "conclude" not in steps(run)
    h.stop()
    h.launch()
    time.sleep(1.5)
    assert len(merged()) == before and current(run)["delivery"]["stage"] == "merging"
    # Someone changes the same file: judged and used again before the merge.
    commit("shared.txt", git("show", "main:shared.txt").replace("line 9", "line nine") + "\n")
    commit("outside.txt", "o\n")
    checkout = Path(current(run)["worktree"])
    keep = checkout / ".subfloor-outputs" / "keep"
    keep.parent.mkdir(exist_ok=True)
    keep.write_text("example.md\n")
    with (checkout / "shared.txt").open("a") as out:
        out.write("example later edit\n")
    allow(n)
    done = finished(run, 120)
    rounds = done["delivery"]["rounds"]
    assert len(rounds) == 2 and rounds[-1]["sync"]["both"] == ["shared.txt"] and rounds[-1]["verified"], rounds
    assert steps(run).count("review") == 2 and merged()[before:] == [n]
    shared = git("show", "main:shared.txt")
    assert "line 5 of the sprint" in shared and "line nine" in shared and "example later edit" not in shared, shared
    saved, = [item for item in done["leftovers"] if item["source"] == "sync"]
    assert saved["saved"] and [file["path"] for file in saved["files"]] == ["shared.txt"]
    _, patch = request(f"runs/{run['id']}/leftovers/{saved['id']}", raw=True)
    assert b"+example later edit" in patch
    assert keep.read_text() == "example.md\n" and b".subfloor-outputs" not in patch
    # GitHub wants the branch current and no file is in both: what passed still stands.
    ci = ci_file.read_text()
    run = sprint(unit("Strict note", write={"strict.txt": "s\n"}), unit("Strict other", write={"strict2.txt": "s\n"}))
    stage(run, "merging")
    n = until(lambda: watch(run), "its pull request")["number"]
    commit("meanwhile.txt", "m\n")
    ci_file.write_text(json.dumps({**json.loads(ci), "strict": True}))
    allow(n)
    first, kept = finished(run, 120)["delivery"]["rounds"]
    ci_file.write_text(ci)
    assert kept["sync"] == {"carried": 1, "checked": 1} and kept["check"] == "passed", kept
    assert kept["tree"] != first["tree"] and "Not run again" in kept["verification"], kept
    assert steps(run).count("check") == steps(run).count("review") == 1, steps(run)
    assert merged()[-1] == n and {"strict.txt", "strict2.txt", "meanwhile.txt"} <= set(notes())
    # Closed on GitHub instead: the person decides what now.
    run = sprint(unit("Closed note", write={"closed.txt": "c\n"}), unit("Closed other", write={"closed2.txt": "c\n"}))
    stage(run, "merging")
    # Nobody asked for a live check: reviewed work goes straight to its merge.
    assert "verified" not in current(run)["delivery"]["rounds"][-1]
    n = until(lambda: watch(run), "its pull request")["number"]
    listed = pulls()
    next(p for p in listed if p["number"] == n)["state"] = "closed"
    pulls_file.write_text(json.dumps(listed))
    sql(f"UPDATE pull_requests SET next_poll_at=now() WHERE number={n}")
    until(lambda: current(run)["status"] == "blocked", "the closed pull request", timeout=60)
    assert current(run)["progress"] == f"#{n} was closed without merging. Reply here to go on with it."

    # A flag DEV reports fixed in a mini-sprint closes with the merge, not before. Where a part is left it stays.
    def mini(name, says=""):
        flag = request(path + "/flags", {"title": name, "body": "Seen in the totals."})
        run = request(path + "/runs", {"kind": "build", "prompt": "Add a note WRITE " + json.dumps({name + ".txt": "n\n"}) + says, "selection": codex,
                                       "reviewer": claude, "planner": codex, "feature_id": card})
        stage(run, "merging")
        sql(f"""UPDATE flags SET reported='fixed' WHERE id='{flag['id']}';
            INSERT INTO run_record_writes(run_id,project_id,role,kind,item_id,action,title)
            VALUES('{run['id']}','{project['id']}','DEV','flag','{flag['id']}','reported','{name}')""")
        n = until(lambda: watch(run), "its pull request")["number"]
        until(lambda: watch(run)["checks"]["state"] == "green", "green")
        assert sql(f"SELECT resolved FROM flags WHERE id='{flag['id']}'") == "f"
        allow(n)
        done = finished(run)
        assert "conclude" not in steps(run) and done["delivery"]["stage"] == "concluded", steps(run)
        return n, sql(f"SELECT resolved,coalesce(reported,''),body FROM flags WHERE id='{flag['id']}'")

    card = request(path + "/features", {"title": "Totals", "status": "in_progress", "criteria": "Adds."})["id"]
    n, flag = mini("Totals subtract")
    assert flag.startswith("t||") and flag.endswith(f"Resolved: It is on the default branch, merged as pull request #{n}."), flag
    _, flag = mini("Totals subtract again", " REV_LEFT")
    assert flag.startswith("f|fixed|"), flag
    print("✓ The merge of a mini-sprint closes the flags DEV reported fixed, unless a part is left.", flush=True)
    request(path + "/merge-settings", {"merge_deploys": False})
    print("✓ Where merging deploys to a server, not even the launch allows it: it waits for the click, also after a restart."
          " A file that moved meanwhile is reviewed and used again. A closed one asks.", flush=True)

    # ---- Nobody has said whether merging deploys: started now, it merges by itself. Work that was
    #      waiting for that answer when the server was updated goes on. What the person kept, paused,
    #      took back or stopped does not.
    def unsaid(name, **extra):
        return sprint(unit(name.title() + " note", write={name + ".txt": "n\n"}),
                      unit(name.title() + " other", write={name + "2.txt": "n\n"}), **extra)

    def held_back(*runs):
        for run in runs:
            stage(run, "merging", 120)
            n = until(lambda: watch(run), "its pull request")["number"]
            until(lambda: current(run)["progress"] == f"Waits for you to merge #{n}", "the click it waits for")
            until(lambda: watch(run)["checks"]["state"] == "green", "green")

    sql(f"UPDATE projects SET merge_deploys=NULL WHERE id='{project['id']}'")
    before = len(merged())
    run = unsaid("fresh")
    assert request(f"runs/{run['id']}/merges")["grant"]["via"] == "launch"
    finished(run, 90)
    assert len(merged()) == before + 1 and "fresh.txt" in notes()
    before += 1
    names = ("asked", "kept", "paused", "taken", "stopped", "resting")
    asked, kept, paused, taken, stopped, resting = waiting = [unsaid(name, merge_approved=False) for name in names]
    held_back(*waiting)
    # As an older server left them: it noted which merges waited for the answer. Kept and paused ones did not.
    request("runs/" + resting["id"] + "/hold", {"paused": True})
    request("runs/" + stopped["id"] + "/cancel", {})
    h.stop()
    sql(f"""ALTER TABLE runs ADD COLUMN merge_asks boolean NOT NULL DEFAULT false;
        UPDATE runs SET merge_asks=true WHERE id IN ('{asked["id"]}','{taken["id"]}','{stopped["id"]}','{resting["id"]}');
        INSERT INTO merge_grants(project_id,kind,sprint_run_id,repository,granted_by,via,revoked_at,revoked_by)
            SELECT project_id,'sprint',run_id,repository,'local','button',now(),'local' FROM pull_requests WHERE run_id='{paused["id"]}';
        INSERT INTO merge_grants(project_id,kind,pr_id,repository,granted_by,via,revoked_at,revoked_by)
            SELECT project_id,'pr',id,repository,'local','button',now(),'local' FROM pull_requests WHERE run_id='{taken["id"]}';
        DELETE FROM _sqlx_migrations WHERE version=129""")
    h.launch()
    n = watch(asked)["number"]
    finished(asked, 90)
    assert merged()[before:] == [n] and "asked.txt" in notes()
    time.sleep(3)
    assert merged()[before:] == [n], merged()
    assert request(path + "/merge-settings")["merge_deploys"] is None
    for run in (kept, paused, taken, resting):
        assert current(run)["delivery"]["stage"] == "merging" and not request(f"runs/{run['id']}/merges")["allowed"], current(run)
    # An answer changes nothing for them either. Their word does.
    request(path + "/merge-settings", {"merge_deploys": False})
    time.sleep(1.5)
    assert merged()[before:] == [n], merged()
    request("runs/" + resting["id"] + "/hold", {"paused": False})
    for run in (kept, paused, taken, resting):
        request(f"runs/{run['id']}/merges", {"allow": True})
        finished(run, 90)
    assert len(merged()) == before + 5 and "stopped.txt" not in notes()
    print("✓ While nobody has said whether merging deploys, a sprint merges by itself, also one that waited for the answer"
          " before the update. Kept, paused, taken back and stopped work does not.", flush=True)

    # ---- Started while merging was safe, and it deploys by the time it is ready: what holds then
    #      is the project's answer. Only the click on the pull request merges it.
    before = len(merged())
    # Both verifications must overlap. A small team has only one REV.
    request(path + "/team", {"mode": "large"})
    late = sprint(unit("Late note", write={"late.txt": "l\n"}), unit("Late other", write={"late2.txt": "l\n"}), says="VERIFY_STAY:late", lane=1)
    deadline = time.monotonic() + 90
    until(lambda: started("late"), "the first verification", timeout=deadline - time.monotonic())
    back = sprint(unit("Back note", write={"back.txt": "b\n"}), unit("Back other", write={"back2.txt": "b\n"}), says="VERIFY_STAY:back", lane=2)
    until(lambda: started("late") and started("back"), "both verifications", timeout=deadline - time.monotonic())
    assert sql(f"""SELECT count(DISTINCT parent_run),count(DISTINCT lane) FROM runs
                   WHERE parent_run IN ('{late['id']}','{back['id']}') AND step='review'
                     AND seat='REV' AND status='running'""") == "2|2"
    assert all(request(f"runs/{r['id']}/merges")["allowed"] for r in (late, back))
    request(path + "/merge-settings", {"merge_deploys": True})
    assert request(f"runs/{late['id']}/merges") == {"allowed": False, "can_change": False, "grant": None}
    assert "Merge the pull request itself" in request(f"runs/{late['id']}/merges", {"allow": True}, status=409)["error"]
    let("late")
    let("back")
    asked = lambda: {m["number"] for m in request("check-in")["merges"]}
    for run in (late, back):
        stage(run, "merging")
        n = until(lambda: watch(run), "its pull request")["number"]
        until(lambda: current(run)["progress"] == f"Waits for you to merge #{n}", "the click it waits for")
        until(lambda: watch(run)["checks"]["state"] == "green", "green")
        assert watch(run)["merge"]["grant"] is None, watch(run)
        assert n in asked(), "Check in lists it"
    time.sleep(1.5)
    assert len(merged()) == before
    n = watch(late)["number"]
    allow(n)
    finished(late, 90)
    assert merged()[before:] == [n] and current(back)["delivery"]["stage"] == "merging"
    assert sql(f"SELECT g.kind FROM merges m JOIN merge_grants g ON g.id=m.grant_id JOIN pull_requests p ON p.id=m.pull_request"
               f" WHERE p.number={n}") == "pr"
    # Safe again: the word it was started with counts again.
    request(path + "/merge-settings", {"merge_deploys": False})
    finished(back, 90)
    request(path + "/team", {"mode": "small"})
    assert len(merged()) == before + 2
    print("✓ A sprint started while merging was safe waits for the click once merging deploys.", flush=True)

    # ---- PLN asked while it planned, and the person answers late. Units that start after that read
    #      it, and after REV's approval REV looks again. A new instruction file the task asked for
    #      goes all the way.
    def answered(run, words):
        """A question of the sprint's planner, and its answer."""
        qid = sql(f"""INSERT INTO questions(project_id,owner_login,role,conversation_id,run_id,position,topic,body,options)
            SELECT c.project_id,c.owner_login,c.role,c.id,r.id,1+(SELECT count(*) FROM questions WHERE run_id=r.id),'Colour','Which colour?','[]'
            FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id='{run["id"]}' RETURNING id""").splitlines()[0]
        request("questions/submit", {"id": str(uuid.uuid4()), "conversation": run["conversation_id"], "defer": [],
                                     "answers": [{"id": qid, "version": 1, "choice": None, "comment": words}]})
        return qid

    def told(home, *marks):
        lines = (Path(h.env[home]) / "posture.log").read_text().splitlines()
        return [p for p in (json.loads(line)["prompt"] for line in lines) if all(m in p for m in marks)]

    for home in ("CODEX_HOME", "CLAUDE_CONFIG_DIR"):
        (Path(h.env[home]) / "posture.log").touch()
    before = len(merged())
    run = sprint(unit("Guide note", "HOLD:g1", write={"guide.txt": "g\n", "docs/CLAUDE.md": "Asked for.\n",
                                                     ".subfloor-outputs/keep": "docs/CLAUDE.md\n"}),
                 unit("Look around", "Say what is there.", requires=[1], kind="report"),
                 unit("Colour note", requires=[1, 2], needs=["docs/CLAUDE.md"], write={"colour.txt": "c\n"}),
                 says="VERIFY_STAY:colours")
    until(lambda: started("g1"), "unit 1 at work")
    answered(run, "Use blue everywhere.")
    let("g1")
    until(lambda: started("colours"), "the verification", timeout=90)
    first, last = (unit_run(run, n) for n in (1, 3))
    since = "What the person answered since the sprint was planned."
    assert told("CODEX_HOME", since, "Use blue everywhere.", "Colour note\n"), "DEV of the later unit"
    reviews = told("CLAUDE_CONFIG_DIR", "Use blue everywhere.", "accepted_updates_in_order")
    assert sum("Role REV. Fresh independent review." in p for p in reviews) == 3, "REV of both units and of the whole"
    assert sum("sc check help says how" in p for p in reviews) == 1, "REV trying the whole"
    # Landed is done, whatever its row says yet.
    sql(f"UPDATE work_items SET state='active' WHERE run_id='{run['id']}' AND unit=1")
    request("runs/" + run["id"] + "/skip", {"unit": 1}, status=409)
    sql(f"UPDATE work_items SET state='done' WHERE run_id='{run['id']}' AND unit=1")
    request(path + "/merge-settings", {"merge_deploys": True})
    let("colours")
    stage(run, "merging")
    n = until(lambda: watch(run), "its pull request")["number"]
    checkout = Path(current(run)["worktree"])
    (checkout / "example-after-review.txt").write_text("example\n")
    qid = answered(run, "Green after all.")
    until(lambda: len(current(run)["delivery"]["rounds"]) == 2, "REV's second look")
    request(path + "/merge-settings", {"merge_deploys": False})
    done = finished(run, 90)
    again = done["delivery"]["rounds"][1]
    assert again["sync"] == {"answered": True} and again["verdict"] == "approved", again
    order = steps(run)
    assert order.count("review") == 2 and "repair" not in order, order
    seen = told("CLAUDE_CONFIG_DIR", "The person answered a question after your approval")
    assert len(seen) == 1 and "Green after all." in seen[0], len(seen)
    # What an answer does to finished work is for who asked, never a reason to approve.
    assert "Never throw away" not in seen[0]
    assert sql(f"SELECT place FROM question_answers WHERE '{qid}'=ANY(questions)") == "read"
    assert merged()[before:] == [n] and git("show", "main:docs/CLAUDE.md") == "Asked for."
    assert git("show", "main:example-after-review.txt") == "example"
    time.sleep(1)
    assert sql(f"SELECT count(*) FROM runs WHERE conversation_id='{run['conversation_id']}' AND parent_run IS NULL") == "1"
    # Its own check ran for the merge commit once PLN was done.
    check = until(lambda: sql(f"SELECT status||' '||commit_id FROM acceptance_checks WHERE run_id='{run['id']}' AND status IN ('passed','failed','blocked')"), "the check after the merge")
    assert check == "passed " + git("rev-parse", "main"), (check, sql("SELECT note,checkout FROM merges ORDER BY merged_at DESC LIMIT 1"))
    print("✓ A late answer to the planner reaches the units that start after it and REV, also once the work was approved."
          " An instruction file the task asked for is merged with the rest.", flush=True)

    # ---- The same file moved, and the work cannot be taken up again: nobody saw the two together,
    #      so the word for the whole sprint does not merge it. The click on the pull request does.
    before = len(merged())
    run = sprint(unit("Third line", replace={"shared.txt": ["line 3\n", "line 3 of the sprint\n"]}),
                 unit("Other line", write={"other-line.txt": "o\n"}), says="VERIFY_STAY:third")
    until(lambda: started("third"), "the verification", timeout=90)
    request(path + "/merge-settings", {"merge_deploys": True})
    let("third")
    stage(run, "merging")
    n = until(lambda: watch(run), "its pull request")["number"]
    until(lambda: watch(run)["checks"]["state"] == "green", "green")
    commit("shared.txt", git("show", "main:shared.txt").replace("line 7", "line seven") + "\n")
    request(path, {**project, "mode": "small", "verify": project["verify"] + "\ntrue"})
    request(path + "/merge-settings", {"merge_deploys": False})
    until(lambda: watch(run)["merge"]["wait"] == "overlaps", "the merge that waits")
    until(lambda: current(run)["progress"] == f"#{n} waits for you to merge it: the default branch changed the same files since the review", "why it waits")
    mine, = [m for m in request("check-in")["merges"] if m["number"] == n]
    assert mine["wait"] == "yours" and mine["why"] == "overlaps", mine
    browse("overlaps", run)
    time.sleep(1)
    assert len(merged()) == before and current(run)["delivery"]["stage"] == "merging"
    # A decision it was built on is replaced as well. What is merged still gets its conclusion.
    sql(f"""WITH d AS (INSERT INTO decisions(project_id,author,body,status) VALUES('{project["id"]}','local','Notes are short.','superseded') RETURNING id)
        UPDATE runs SET session_decisions=session_decisions||(SELECT id FROM d) WHERE id='{run["id"]}'""")
    allow(n)
    until(lambda: merged()[before:] == [n], "the click merges it")
    until(lambda: "line 3 of the sprint" in (shared := git("show", "main:shared.txt")) and "line seven" in shared, "both on main")
    assert finished(run, 90)["delivery"]["stage"] == "concluded"
    request(path, {**project, "mode": "small"})
    print("✓ Work that cannot follow a default branch with the same files waits for the click on its pull request, and PLN concludes it.", flush=True)

    # ---- A stuck unit does not hold the others, and the sprint can go on without it
    run = sprint(unit("Asking note", ask="Shall I use capitals?", write={"asking.txt": "a\n"}),
                 unit("Free note", write={"free.txt": "f\n"}),
                 unit("After asking", requires=[1], write={"after.txt": "x\n"}))
    until(lambda: (u := units(run)) and u[2]["state"] == "done" and u[1].get("question"), "the others done, one stuck")
    browse("stuck", run)
    assert request("runs/" + run["id"] + "/skip", {"unit": 1})["units"] == [1, 3]
    done = finished(run)
    assert "Left out: Asking note, After asking." in said(done) and "free.txt" in notes() and "asking.txt" not in notes()
    request("runs/" + run["id"] + "/skip", {"unit": 2}, status=409)
    print("✓ A stuck unit holds up no other. Without it and what needs it, the sprint ends and says so.", flush=True)

    # ---- The spec was wrong: a new sprint keeps the finished units
    old = sprint(unit("Kept note", write={"kept.txt": "k\n"}), unit("Wrong note", "HOLD:wrong", write={"wrong.txt": "w\n"}))
    until(lambda: (u := units(old)) and u[1]["state"] == "done" and started("wrong"), "one done, one running")
    stuck = unit_run(old, 2)
    number = current(old)["work_ref"]["number"]
    request(path + "/runs", {"prompt": "Fix", "kind": "build", "selection": codex, "continues": old["id"]}, status=400)
    new = sprint(unit("Right note", needs=["kept.txt"], without=["wrong.txt"], write={"right.txt": "r\n"}),
                 unit("Right other", needs=["kept.txt"], write={"right2.txt": "r\n"}), continues=old["id"])
    h.wait_for(old, "cancelled")
    h.wait_for(stuck, "cancelled")
    let("wrong")
    refused = sprint(unit("Twice", write={"t.txt": "t\n"}), continues=old["id"], status=409)
    assert "already goes on" in refused["error"], refused
    done = finished(new, 90)
    record = done["delivery"]
    assert record["linked"]["number"] == number and [u["title"] for u in record["linked"]["units"]] == ["Kept note"]
    assert "Kept Kept note. Files: " in record["plan"]["reason"] and "kept.txt" in record["plan"]["reason"], record["plan"]
    assert {"kept.txt", "right.txt", "right2.txt"} <= set(notes()) and "wrong.txt" not in notes()
    pull = pulls()[-1]
    assert f"Kept from Sprint \\#{number}" in pull["body"], pull["body"]
    nothing = sprint(unit("Late", write={"l.txt": "l\n"}), continues=new["id"], status=409)
    assert "no finished units" in nothing["error"], nothing
    print("✓ A sprint with a wrong spec stops, and a new one goes on from it with its finished units.", flush=True)

    row = finished(sprint(unit("Asked", "YOLO_ASK", write={"y1.txt": "y\n"}), unit("Told", "YOLO_ASK", write={"y2.txt": "y\n"}),
                          yolo=True), 90)
    assert h.sql(f"""SELECT count(*) FROM runs WHERE step='review' AND marks ? 'liberties'
                     AND parent_run IN (SELECT unit_run FROM work_items WHERE run_id='{row['id']}')""") == "0"
    taken = row["delivery"]["liberties"]
    assert taken["checked"] and sorted(i["by"][:6] for i in taken["items"] if i["by"].startswith("Unit")) == ["Unit 1", "Unit 2"], taken
    print("✓ In YOLO the review of the whole lists the liberties of every unit.", flush=True)

    for line in calls.read_text().splitlines():
        assert any(rule.fullmatch(line) for rule in draft_pr.ALLOWED), line
    assert all(ref == "refs/heads/main" or ref.startswith("refs/heads/sf/")
               for ref in git("for-each-ref", "--format=%(refname)").split())
    history(h, project, old, new, passed)
    print("✓ Only closed-list GitHub calls and sf/ branches. The sprint branch stays local.", flush=True)


def history(h, project, old, new, passed):
    """Private, reversible filing. The only writes below use the disposable fixture database."""
    sql, request = h.sql, h.request
    pid = project["id"]

    def state():
        return request("state?project=" + pid)["sprints"]

    def review(run):
        page = request("state?review=" + run)
        return next((r for r in page["runs"] if r["id"] == run), None) or page["linked_run"]

    def record(title, status="blocked", message="No saved check", check=""):
        row = sql(f"""WITH chat AS (
          INSERT INTO conversations(project_id,owner_login,title,role)
          VALUES('{pid}','local','{title}','DEV') RETURNING id)
          INSERT INTO runs(conversation_id,kind,prompt,status,progress,dev,verify,machine_id,environment_revision,
            created_at,finished_at,diff,verification,answer)
          SELECT chat.id,'sprint','{title}','{status}','{message}',p.dev,'{check}',p.machine_id,p.environment_revision-1,
            now()-interval '10 minutes',now(),E'diff --git a/note b/note\n--- a/note\n+++ b/note\n@@ -1 +1 @@\n-old\n+saved change',
            'Original check receipt','Preserved result'
          FROM chat,projects p WHERE p.id='{pid}' RETURNING id""")
        return row.splitlines()[0]

    previous = review(old["id"])
    successor = review(new["id"])
    assert previous["status"] == "cancelled" and previous["board"]["history"], previous.get("board")
    assert previous["board"]["replaced_by"] == {**new, "number": successor["work_ref"]["number"]}
    assert "board" not in successor
    original = "Configure a dev check and retry to verify the sprint."
    title = "Compare [signed] [invoice amounts](https://example.test/amounts) in order"
    held = record(title, message=original)
    failed = record("Compare [signed] [invoice amounts](https://example.test/" + "x" * 100 + ")", "failed", "Dev check failed.", "false")
    cancelled = record("Cancelled sibling", "cancelled", "Cancelled")
    complete = record("Inspect [unverified result](?tab=docs) [saved]", "complete", "Candidate ready for review · unverified")
    second = record("Compare [signed] [invoice amounts](?id=other) in order")
    assert review(cancelled)["board"] == {"root": cancelled, "history": True}
    assert not review(second)["board"]["history"] and "replaced_by" not in review(second)["board"]
    before = review(held)
    assert before["progress"] == original and before["verify"] == ""
    assert before["verification"] == "Original check receipt"
    assert "A saved check is configured now" in before["check_advice"] and "preserved candidate" in before["check_advice"]
    assert before["work_ref"]["title"] == before["prompt"] == title
    path = "runs/" + held + "/history"
    move = {"history": True, "token": before["board"]["token"]}
    restore = {**move, "history": False}
    request(path, move, remote=h.USER, status=404)
    request("state?review=" + held, remote=h.USER, status=404)
    request("runs/" + cancelled + "/history", move, status=409)
    request("runs/" + old["id"] + "/history", move, status=409)
    request(path, {**move, "token": "old"}, status=409)
    request(path, move)
    moved = review(held)
    assert moved["board"] == {**before["board"], "history": True}
    for key in ("status", "progress", "prompt", "answer", "diff", "verification", "machine_id", "verify", "environment_revision"):
        assert moved[key] == before[key], key
    assert not review(failed)["board"]["history"] and not review(second)["board"]["history"]
    request(path, move, status=409)
    request(path, restore, remote=h.USER, status=404)
    # A newly open question overrides the old filing even when another device still has the old page.
    sql(f"""INSERT INTO questions(project_id,owner_login,role,conversation_id,run_id,position,body)
        SELECT '{pid}','local','DEV',conversation_id,id,1,'When should the report open?' FROM runs WHERE id='{held}'""")
    assert review(held)["board"] == {"root": held, "history": False, "request": "question", "question_chat": before["conversation_id"]}
    request(path, restore, status=409)
    sql(f"UPDATE questions SET status='withdrawn',closed_at=now() WHERE run_id='{held}'")
    request(path, restore)
    assert review(held)["board"] == before["board"]
    # A resume followed by another stop is a distinct action, even with the same status.
    request(path, move)
    sql(f"UPDATE runs SET finished_at=clock_timestamp() WHERE id='{held}'")
    assert not review(held)["board"]["history"]
    request(path, move, status=409)
    for busy in ("on_hold=true", "resume_at=now()+interval '1 hour'", "question='Allow a command?'"):
        sql(f"UPDATE runs SET {busy} WHERE id='{held}'")
        assert "token" not in review(held)["board"]
        sql(f"UPDATE runs SET on_hold=false,resume_at=NULL,question=NULL WHERE id='{held}'")
    # A later turn settles the legacy prompt or reserve override, even
    # though the receipt still records it. Independent work stays visible.
    for flag, action in [("question='Confirm totals?'", "question"), ("reserve_held=true", "paused")]:
        result = sql(f"""BEGIN;
            UPDATE runs SET {flag} WHERE id='{held}';
            SELECT 'pending:'||(board_stop('{held}','{pid}','local')->>'request');
            INSERT INTO runs(conversation_id,kind,prompt,answer,status,dev,verify)
              SELECT conversation_id,'ask','Continue','Done','complete',dev,verify FROM runs WHERE id='{held}';
            SELECT 'movable:'||(board_stop('{held}','{pid}','local') ? 'token')::text;
            INSERT INTO questions(project_id,owner_login,role,conversation_id,run_id,position,body)
              SELECT '{pid}','local','DEV',conversation_id,id,2,'Which account?' FROM runs WHERE id='{held}';
            UPDATE runs SET on_hold=true,job_wake='pending' WHERE id='{held}';
            SELECT 'open:'||(board_stop('{held}','{pid}','local')->>'request');
            INSERT INTO question_answers(submission,owner_login,project_id,role,asked_run,conversation_id,title,body,items,questions)
              SELECT gen_random_uuid(),'local','{pid}','DEV',run_id,conversation_id,'Account','First','[]',ARRAY[id]
              FROM questions WHERE run_id='{held}' AND status='open';
            UPDATE questions SET status='withdrawn',closed_at=now() WHERE run_id='{held}' AND status='open';
            SELECT 'undelivered:'||(board_stop('{held}','{pid}','local')->>'request');
            DELETE FROM question_answers WHERE asked_run='{held}';
            SELECT 'pending_job:'||(board_stop('{held}','{pid}','local')->>'request');
            UPDATE runs SET job_wake='off' WHERE id='{held}';
            SELECT 'held:'||(board_stop('{held}','{pid}','local')->>'request');
            ROLLBACK;""").splitlines()
        assert [line for line in result if ':' in line] == [
            "pending:" + action, "movable:true", "open:question", "undelivered:answer",
            "pending_job:working", "held:paused"], result
    # Use an uncommitted follow-up so that no scheduler can dispatch it.
    assert "t" in sql(f"""BEGIN;
        INSERT INTO runs(conversation_id,kind,prompt,status,dev,verify,job_parent)
          SELECT conversation_id,kind,'Pending follow-up','queued',dev,verify,id FROM runs WHERE id='{held}';
        SELECT board_stop('{held}','{pid}','local') IS NULL; ROLLBACK;""").splitlines()
    assert not review(held)["board"]["history"]
    assert request("state?project=" + pid, remote=h.USER)["sprints"] == []
    print("✓ Private history writes recheck the stopped outcome, pending requests and membership, preserving the candidate and original receipt.", flush=True)

    if os.environ.get("SF_SCREENSHOTS"):
        subprocess.run(["node", "tests/sprint_branch.mjs", str(h.port), json.dumps(dict(
            project=pid, name="history", run=held, failed=failed, cancelled=cancelled, complete=complete,
            old=old["id"], new=new["id"], passed=passed, second=second))], check=True)

    # More than a page of stopped but filed failures must not crowd out an older
    # genuine blocker. An explicit Review still knows the off-page successor.
    sql(f"""INSERT INTO runs (conversation_id,kind,prompt,dev,verify,status,created_at,finished_at)
        SELECT conversation_id,'sprint','Archive sample '||n,dev,'','blocked',now(),now()
        FROM runs CROSS JOIN generate_series(1,55) n WHERE id='{held}';
        INSERT INTO work_history(run_id,login,token)
        SELECT id,'local',board_stop(id,'{pid}','local')->>'token' FROM runs WHERE prompt LIKE 'Archive sample %';""")
    page = state()
    ids = {r["id"] for r in page}
    assert len(page) == 50 and held in ids and failed in ids and second in ids
    assert new["id"] not in ids and old["id"] not in ids
    assert review(old["id"])["board"]["replaced_by"] == previous["board"]["replaced_by"]
    oldest = sql("SELECT id FROM runs WHERE prompt LIKE 'Archive sample %' ORDER BY id LIMIT 1")
    assert oldest not in ids
    link = review(oldest)["board"]
    request("runs/" + oldest + "/history", {"history": False, "token": link["token"]})
    assert oldest in {r["id"] for r in state()}
    print("✓ Active work and genuine blockers rank before filed stops. Older links still inspect and restore outside the bounded page.", flush=True)
