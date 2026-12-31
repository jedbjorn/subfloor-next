"""Units of a sprint side by side, run via integration.py --parallel.

These are sprints from before one sprint had one branch (sprint_branch.py):
work that ran during that update ends the way it was started. Each unit that builds has its own chat, worktree, branch and draft pull
request. git_push.py's file:// repository and the gh fixture stand in for
GitHub; fixture_parallel.py is the models. Held turns (HOLD:name) show what
runs at the same time."""
import json
import os
import subprocess
import time
import uuid
from pathlib import Path

import draft_pr
import git_push
import merge

REPO = git_push.REPO
job = draft_pr.job


def exercise(h, project, fresh):
    request, root, sql, repo = h.request, h.state.parent, h.sql, h.repo
    remote = git_push.remote_root(h) / f"{REPO}.git"
    ci_file, pulls_file = root / "ci.json", root / "pulls.json"
    calls, merges_log = root / "github-calls.log", root / "merge-calls.log"
    codex_holds, claude_holds = Path(h.env["CODEX_HOME"]) / "holds", Path(h.env["CLAUDE_CONFIG_DIR"]) / "holds"
    for folder in (codex_holds, claude_holds):
        folder.mkdir(exist_ok=True)
    path = "projects/" + project["id"]
    git_push.expect(h, (root / "gh-login-token").read_text())
    codex = {"provider": "codex", "workload": "medium"}
    claude = {"provider": "claude", "model": "sonnet", "workload": "medium"}

    def until(check, timeout=30, what="condition"):
        try:
            return merge.pr_watch.until(check, timeout, 0.05, what)
        except AssertionError:
            print("\n".join((root / "daemon.log").read_text(errors="replace").splitlines()[-25:]))
            print(sql("SELECT run_id,unit,state,waits,unit_run FROM work_items ORDER BY id"))
            print(sql("SELECT id,kind,step,status,held,progress,delivery->>'stage',question FROM runs ORDER BY created_at DESC LIMIT 25"))
            print(sql("SELECT run_id,number,state,draft,approved_tree IS NOT NULL,ci_state,mergeable_state,merge_wait FROM pull_requests ORDER BY number"))
            print(sql("SELECT run_id,next_at,failures,note FROM draft_pulls"), flush=True)
            raise

    def finished(run, timeout=30):
        """The run, once it ended as approved."""
        def ended():
            row = current(run)
            assert row["status"] in ("queued", "running", "verified"), row
            return row["status"] == "verified" and row
        return until(ended, timeout, "the end of " + run["id"])

    def git(*args, **kwargs):
        return git_push.git("--git-dir", str(remote), *args, **kwargs)

    def write_ci(data):
        part = ci_file.with_suffix(".part")
        part.write_text(json.dumps({"commits": {}, "rounds": {}, "log": "E  broken\n", **data}))
        part.replace(ci_file)

    def text(units):
        """The request: what PLN returns, its markers kept from every other prompt."""
        for unit in units:
            for marker in ("HOLD:", "CUT:", "LIMIT_", "REV_"):
                unit["task"] = unit["task"].replace(marker, marker[:-1] + "~" + marker[-1:])
        return "Keep notes beside the calculator.\nPARALLEL " + json.dumps(units)

    def unit(title, task="", requires=(), kind="build", **work):
        return {"title": title, "kind": kind, "requires": list(requires),
                "task": (task + " DO " + json.dumps(work)) if work else task}

    def sprint(*units, expect=None, **extra):
        return request(path + "/runs", {"prompt": text(list(units)), "kind": "sprint", "selection": codex,
                                        "reviewer": claude, "planner": codex, "max_units": 5, "merge_approved": False, **extra}, **(expect or {}))

    def current(run):
        return next(r for r in request("state?conversation=" + run["conversation_id"])["runs"] if r["id"] == run["id"])

    def board(run):
        return next(r for r in request("state?project=" + project["id"])["sprints"] if r["id"] == run["id"])

    def units(run):
        return {u["unit"]: u for u in board(run).get("unit_runs") or []}

    def unit_run(run, n):
        u = until(lambda: (u := units(run).get(n)) and u.get("run") and u, what=f"unit {n} started")
        return {"id": u["run"], "conversation_id": u["conversation_id"]}

    def watch(run):
        return request(path + "/pull-requests")["pull_requests"].get(run["id"])

    def number(run):
        return until(lambda: watch(run), what="its pull request")["number"]

    def let(name, folder=None):
        for holds in ([folder] if folder else [codex_holds, claude_holds]):
            (holds / name).touch()

    def started(name, folder=codex_holds):
        file = folder / (name + ".started")
        return len(file.read_text().splitlines()) if file.exists() else 0

    def allow(n):
        return request(f"{path}/pull-requests/{n}/merge", {"via": "button", "request_id": str(uuid.uuid4())})

    def merged():
        return [json.loads(line)["number"] for line in merges_log.read_text().splitlines()] if merges_log.exists() else []

    def notes():
        return sorted(n for n in git("ls-tree", "--name-only", "main").split() if n.endswith(".txt"))

    def waits(run, n, words):
        return until(lambda: units(run)[n].get("waits") == words, what=f"unit {n}: {words}")

    def own_rounds(run):
        """Its rounds without the ones the default branch made."""
        return [r for r in current(run)["delivery"]["rounds"] if "sync" not in r]

    def commit(name, body):
        """Someone else's work lands on the default branch."""
        work = root / "someone"
        if not work.exists():
            subprocess.run(["git", "clone", "-q", str(remote), str(work)], check=True)
        merge.git(work, "pull", "-q", "origin", "main")
        (work / name).write_text(body)
        merge.git(work, "add", name)
        merge.git(work, "commit", "-qm", "Change " + name)
        # Around the push hook, which is for the server's own pushes.
        git("fetch", "-q", str(work), "HEAD:refs/heads/main")
        return git("rev-parse", "main")

    def browse(name, run, pull):
        subprocess.run(["node", "tests/parallel.mjs", str(h.port), json.dumps(
            {"project": project["id"], "run": run["id"], "name": name, "pull": pull})], check=True)

    h.earlier_flow()
    # The default branch starts working: the calculator is right already.
    if merge.git(repo, "symbolic-ref", "--short", "HEAD") != "main":
        merge.git(repo, "branch", "-m", "main")
    source = repo / "calculator.py"
    source.write_text(source.read_text().replace("a - b", "a + b"))
    (repo / "shared.txt").write_text("".join(f"line {n}\n" for n in range(1, 10)))
    merge.git(repo, "add", "calculator.py", "shared.txt")
    merge.git(repo, "commit", "-qm", "Correct addition")
    request(path, {**project, "mode": "small"})
    write_ci({"rounds": {str(n): [job("Tests")] for n in range(20)}})

    # ---- No GitHub connection: one unit after another, in one checkout
    run = sprint(unit("First note", "HOLD:old-one", write={"one.txt": "1\n"}), unit("Second note", write={"two.txt": "2\n"}))
    until(lambda: started("old-one"), what="the first unit")
    row = current(run)["delivery"]
    assert "parallel" not in row and [u["state"] for u in row["units"]] == ["active", "pending"], row
    assert "unit_runs" not in board(run) and sql("SELECT count(*) FROM runs WHERE sprint_run IS NOT NULL") == "0"
    # They have no pause of their own.
    request("runs/" + run["id"] + "/hold", {"paused": True, "unit": 2}, status=409)
    request("runs/" + run["id"] + "/cancel", {})
    let("old-one")
    h.wait_for(run, "cancelled")
    request("runs/" + run["id"] + "/hold", {"paused": False}, status=409)
    assert not calls.exists()
    print("✓ Without GitHub units share the sprint's checkout and run one after another, as before.", flush=True)

    base = merge.git(repo, "rev-parse", "HEAD")
    git("fetch", "-q", str(repo), base + ":refs/heads/main")
    request(path + "/github", {"repository": REPO, "ci": "required", "required": [merge.TESTS], "revision": 0})
    request(path + "/merge-settings", {"merge_deploys": False})

    # ---- Two at once, a dependent one after the merge, nothing merged when the person keeps that
    run = sprint(
        unit("Note one", "HOLD:a1", write={"one.txt": "1\n"}),
        unit("Note two", "HOLD:a2", write={"two.txt": "2\n"}),
        unit("Note three", "HOLD:a3", requires=[1], needs=["one.txt"], without=["two.txt"], write={"three.txt": "3\n"}))
    until(lambda: started("a1") and started("a2"), what="two DEV steps at once")
    one, two = unit_run(run, 1), unit_run(run, 2)
    now = units(run)
    assert [now[n]["state"] for n in (1, 2, 3)] == ["active", "active", "pending"], now
    assert {now[1]["seat"], now[2]["seat"]} == {"DEV"} and {now[1]["lane"], now[2]["lane"]} == {1, 2}, now
    assert now[3]["waits"] == "Starts after unit 1" and "run" not in now[3], now
    assert sql("SELECT count(*) FROM runs WHERE seat='DEV' AND status='running'") == "2"
    trees = [current(u)["worktree"] for u in (one, two)]
    assert len({*trees, current(run)["worktree"]}) == 3
    assert [r["id"] for r in request("state?project=" + project["id"])["mini_sprints"]] == [], "units are on the sprint's card"
    let("a1")
    row = finished(one)
    n1 = number(one)
    waits(run, 1, f"Waits for you to merge #{n1}")
    waits(run, 3, f"Starts when you merge #{n1}")
    until(lambda: current(run)["progress"] == f"0 of 3 units done · Merge #{n1} to start unit 3", what="the sprint's line")
    mine, = [m for m in request("check-in")["merges"] if m["number"] == n1]
    assert (mine["wait"], mine["unit"], mine["starts"]) == ("yours", 1, [3]), mine
    until(lambda: watch(one)["checks"]["state"] == "green", what="green")
    time.sleep(1)
    assert git("rev-parse", "main") == base and not merged() and started("a3") == 0
    assert units(run)[2]["state"] == "active", "an unrelated unit goes on"
    if os.environ.get("SF_SCREENSHOTS"):
        browse("running", run, n1)
    allow(n1)
    until(lambda: units(run)[1]["state"] == "done", what="unit 1 merged")
    tip = git("rev-parse", "main")
    until(lambda: started("a3"), what="unit 3")
    three = unit_run(run, 3)
    assert units(run)[2]["state"] == "active" and started("a2") == 1
    assert git_push.git("-C", current(three)["worktree"], "rev-parse", "HEAD") == tip
    let("a2")
    let("a3")
    for part in (two, three):
        finished(part)
    n2, n3 = number(two), number(three)
    assert len({n1, n2, n3}) == 3 and len(json.loads(pulls_file.read_text())) == 3
    waits(run, 2, f"Waits for you to merge #{n2}")
    assert merged() == [n1]
    allow(n2)
    until(lambda: units(run)[2]["state"] == "done", what="unit 2 merged")
    allow(n3)
    done = finished(run, 60)
    assert merged() == [n1, n2, n3] and notes() == ["one.txt", "shared.txt", "three.txt", "two.txt"]
    assert {(s["unit"], s["lane"]) for s in done["assignments"] if s["step"] == "develop" and s.get("unit") in (1, 2)} == {
        (1, now[1]["lane"]), (2, now[2]["lane"])}
    assert done["delivery"]["stage"] == "concluded" and done["delivery"]["merged"] == git("rev-parse", "main")
    assert f"All units are merged: #{n1} #{n2} #{n3}. Files: one.txt shared.txt three.txt two.txt." in done["answer"], done["answer"]
    report = request("runs/" + run["id"] + "/report", raw=True)[1].decode()
    assert "each unit in its own pull request" in report and f"{REPO}#{n3}" in report and "Unit 3 · Note three" in report
    assert not any(s["stage"] in ("checking", "review") for s in done["timing"]["steps"]) and not done["timing"]["initial"]
    label = json.loads(sql(f"SELECT work_ref FROM work_references WHERE run_id='{two['id']}'"))
    assert label["number"] == done["work_ref"]["number"] and label["unit"] == 2 and label["title"] == "Note two", label
    pull = next(p for p in json.loads(pulls_file.read_text()) if p["number"] == n2)
    assert "Note two" in pull["title"], pull["title"]
    print("✓ Two DEV seats at once, each with its own worktree and PR. The dependent unit starts from the merge;"
          " nothing merges without the person's word, and the sprint says which merge it waits for.", flush=True)

    # ---- Merges allowed at launch: by itself. A red unit holds up no other
    green = {"rounds": {str(n): [job("Tests")] for n in range(20)}}
    # Every unit's Live drive passes, so the sprint ships its card. No unit does.
    target = next(e for e in request(path + "/environments")["environments"] if e["id"] == project["machine_id"])
    request(path + "/environments", {"action": "configure", "id": target["id"], "revision": target["settings_revision"],
                                     "activate": True, "packs": [], "verify": target["verify"], "live_drive": "echo The result shows"})
    feature = request(path + "/features", {"title": "Notes", "status": "in_progress"})["id"]
    card = lambda: next(f for f in request(path + "/plan")["features"] if f["id"] == feature)["status"]
    # Unit 1 is red; its repair stays in CI until the test says so.
    write_ci({**green, "files": [["ci_ok.txt", "-", [job("Tests", None)]], ["red.txt", "-", [job("Tests", "failure")]]]})
    run = sprint(
        unit("Red note", write={"red.txt": "r\n"}),
        unit("Green note", "HOLD:b2", write={"green.txt": "g\n"}),
        unit("After red", requires=[1], needs=["red.txt", "ci_ok.txt"], write={"after-red.txt": "x\n"}),
        unit("After green", requires=[2], needs=["green.txt"], write={"after-green.txt": "x\n"}),
        merge_approved=True, feature_id=feature, live_drive=True)
    red = unit_run(run, 1)
    until(lambda: len(current(red)["delivery"]["rounds"]) == 2, what="the red unit's repair")
    let("b2")
    waits(run, 1, f"#{number(red)} merges when its checks pass")
    until(lambda: units(run)[4]["state"] == "done", timeout=60, what="the other branch of the plan done")
    assert units(run)[1]["state"] == "active" and units(run)[3]["state"] == "pending", units(run)
    assert units(run)[3]["waits"] == "Starts after unit 1"
    assert card() == "in_progress"
    write_ci(green)
    done = finished(run, 60)
    assert card() == "shipped" and done["card"]["state"] == "shipped"
    assert sql("SELECT run_id FROM delivery_cards") == run["id"]
    assert "Repaired the check." in current(red)["answer"] and len(own_rounds(red)) == 2
    assert {"after-red.txt", "after-green.txt", "ci_ok.txt"} <= set(notes()) and len(merged()) == 7
    print("✓ With merges allowed at launch each unit merges when approved and green. A red unit is repaired"
          " while the others go on and merge.", flush=True)

    # ---- The default branch moves under approved units
    write_ci({"rounds": {str(n): [job("Tests")] for n in range(20)}})
    before = len(merged())
    target = next(e for e in request(path + "/environments")["environments"] if e["id"] == project["machine_id"])
    request(path + "/environments", {"action": "configure", "id": target["id"], "revision": target["settings_revision"],
                                     "activate": True, "packs": [], "verify": target["verify"],
                                     "named_checks": [{"label": "Lint", "script": "true"}]})
    run = sprint(
        unit("First in", write={"sync-first.txt": "1\n"}),
        unit("Second line", replace={"shared.txt": ["line 2\n", "line 2 of unit 2\n"]}),
        unit("Eighth line", replace={"shared.txt": ["line 8\n", "line 8 of unit 3\n"]}))
    first, second, eighth = (unit_run(run, n) for n in (1, 2, 3))
    numbers = {}
    for n, part in ((1, first), (2, second), (3, eighth)):
        finished(part)
        numbers[n] = number(part)
        waits(run, n, f"Waits for you to merge #{numbers[n]}")

    def head(part):
        return sql(f"SELECT head_sha FROM pull_requests WHERE run_id='{part['id']}'")

    def settled(part, count):
        """Approved and pushed again, with this many rounds."""
        def there():
            row = current(part)
            rounds = row["delivery"]["rounds"]
            assert row["status"] in ("queued", "running", "verified") and len(rounds) <= count, row
            tree = sql(f"SELECT approved_tree FROM pull_requests WHERE run_id='{part['id']}'")
            return row["status"] == "verified" and len(rounds) == count and tree == rounds[-1]["tree"] and row
        return until(there, 60, f"{count} rounds")

    def ran(part, step):
        return int(sql(f"SELECT count(*) FROM runs WHERE parent_run='{part['id']}' AND step='{step}'"))

    heads = {n: [head(part)] for n, part in ((2, second), (3, eighth))}
    # A sibling is merged and nothing overlaps: nothing to do, so no CI run.
    allow(numbers[1])
    until(lambda: units(run)[1]["state"] == "done", what="unit 1 merged")
    # Nor for someone else's commit that touches none of its files.
    commit("outside.txt", "o\n")
    seen = f"SELECT min(seen_at)>clock_timestamp()-interval '1 second' FROM work_items WHERE run_id='{run['id']}' AND unit>1"
    time.sleep(1.5)
    until(lambda: sql(seen) == "t", 60, "a look at the default branch")
    assert all(len(current(p)["delivery"]["rounds"]) == 1 for p in (second, eighth))
    assert all(heads[n] == [head(part)] for n, part in ((2, second), (3, eighth)))
    # GitHub wants the branch current: it is, and what passed still stands.
    def current_again():
        sql(f"UPDATE pull_requests SET mergeable_state='behind' WHERE run_id='{second['id']}'")
        return len(current(second)["delivery"]["rounds"]) == 2
    until(current_again, 60, "the sync GitHub asks for")
    first_round, kept = settled(second, 2)["delivery"]["rounds"]
    assert kept["sync"] == {"carried": 1, "checked": 1} and kept["check"] == "passed", kept
    assert kept["tree"] != first_round["tree"] and kept["checks"] == first_round["checks"] and len(kept["checks"]) == 2, kept
    assert "Not run again" in kept["verification"] and kept["verification"].endswith(first_round["verification"]), kept
    assert ran(second, "check") == ran(second, "review") == 1
    heads[2].append(head(second))
    # The same file, another place: the check runs and REV looks at it again.
    commit("shared.txt", git("show", "main:shared.txt").replace("line 5", "line five") + "\n")
    for n, part, count in ((2, second, 3), (3, eighth, 2)):
        last = settled(part, count)["delivery"]["rounds"][-1]
        assert last["sync"] == {"both": ["shared.txt"]} and "Looked at the sync." in last["evidence"], last
        assert ran(part, "check") == ran(part, "review") == 2
        heads[n].append(head(part))
    # The same line: DEV resolves it, and REV looks. Not a review round.
    commit("shared.txt", git("show", "main:shared.txt").replace("line 2", "line two") + "\n")
    row = settled(second, 5)
    conflict, last = row["delivery"]["rounds"][-2:]
    assert conflict["sync"]["conflicts"] == ["shared.txt"] and conflict["check"] == "blocked", conflict
    assert last["sync"]["resolved"] and "Resolved the conflict in shared.txt." in row["answer"], last
    assert "Looked at the sync." in last["evidence"] and len(own_rounds(second)) == 1
    settled(eighth, 3)
    for n, part in ((2, second), (3, eighth)):
        heads[n].append(head(part))
    assert sql(f"SELECT count(*) FROM branch_commits WHERE tree='{conflict['tree']}'") == "0", "markers never leave"
    # Both allowed at once: the second waits for a look at the first's merge.
    allow(numbers[2])
    allow(numbers[3])
    done = finished(run, 90)
    assert merged()[before:] in ([numbers[1], numbers[2], numbers[3]], [numbers[1], numbers[3], numbers[2]]), merged()
    text_now = git("show", "main:shared.txt")
    assert all(words in text_now for words in ("line two", "line 2 of unit 2", "line five", "line 8 of unit 3")), text_now
    assert "<<<<" not in text_now
    later = second if merged()[-1] == numbers[2] else eighth
    assert current(later)["delivery"]["rounds"][-1]["sync"]["both"] == ["shared.txt"]
    # Every head GitHub ever had is still under the last one: never forced.
    for n, part in ((2, second), (3, eighth)):
        for earlier in heads[n]:
            git("merge-base", "--is-ancestor", earlier, head(part))
    print("✓ The default branch moves: other files repeat no check and no review, a file both sides changed goes to REV,"
          " a conflict to DEV, and none counts as a round. The branch only grows.", flush=True)

    # ---- Reports beside builds; REV's findings; an empty sprint grant stays its own
    write_ci({"rounds": {str(n): [job("Tests")] for n in range(20)}})
    run = sprint(
        unit("Look around", "Say what is there.", kind="report"),
        unit("Reviewed note", "REV_REPAIR", requires=[1], write={"reviewed.txt": "v\n"}),
        unit("Free note", write={"free.txt": "f\n"}),
        unit("Look again", "Say what is there now.", kind="report", requires=[2, 3]), merge_approved=True)
    done = finished(run, 60)
    reviewed = unit_run(run, 2)
    assert len(own_rounds(reviewed)) == 2 and len(own_rounds(unit_run(run, 3))) == 1
    told = [json.loads(line) for line in sql(
        f"SELECT to_jsonb(summary) FROM work_items WHERE run_id='{run['id']}' AND kind='report' ORDER BY position").splitlines()]
    assert "free.txt" not in told[0] and "green.txt" in told[0], told
    assert "free.txt" in told[1] and "note-2.txt" in told[1], told
    print("✓ Reports run in the sprint's own checkout, from what is merged by then. Review rounds are the unit's own.", flush=True)

    # ---- A restart with two units running: both go on
    run = sprint(
        unit("Cut one", "CUT:c1", write={"cut1.txt": "1\n"}),
        unit("Cut two", "CUT:c2", write={"cut2.txt": "2\n"}), merge_approved=True)
    until(lambda: started("c1") and started("c2"), what="two running")
    h.stop()
    h.launch()
    until(lambda: started("c1") == started("c2") == 2, what="both back")
    let("c1")
    let("c2")
    done = finished(run, 90)
    cut = [unit_run(run, n) for n in (1, 2)]
    assert sql(f"SELECT count(*) FROM runs WHERE sprint_run='{run['id']}'") == "2"
    assert sql(f"SELECT count(*) FROM runs WHERE restarts>0 AND parent_run IN ('{cut[0]['id']}','{cut[1]['id']}')") == "2"
    assert {"cut1.txt", "cut2.txt", "partial.txt"} <= set(notes()), notes()
    print("✓ After a restart both running units go on from their worktrees, in the same runs.", flush=True)

    # ---- A usage limit on one unit; the model picked on the sprint goes on
    run = sprint(
        unit("Limited note", "LIMIT_DEV_CODEX_START", write={"limited.txt": "l\n"}),
        unit("Other note", write={"other.txt": "o\n"}), merge_approved=True)
    paused = unit_run(run, 1)
    until(lambda: current(paused)["delivery"]["stage"] == "limited", what="the pause")
    waits(run, 1, "Paused at a usage limit")
    until(lambda: units(run)[2]["state"] == "done", what="the other unit")
    assert current(run)["status"] == "running" and units(run)[1]["state"] == "active"
    request("runs/" + run["id"] + "/route", {"role": "DEV", "unit": 1, "provider": "claude", "model": "sonnet", "effort": None})
    done = finished(run, 60)
    assert current(paused)["delivery"]["rounds"][0]["developer"]["provider"] == "claude"
    assert "limited.txt" in notes() and "other.txt" in notes()
    print("✓ A usage limit pauses its own unit only. A model picked for it on the sprint lets it go on.", flush=True)

    # ---- A question, a stop and the person going on in the unit's chat
    run = sprint(
        unit("Asking note", ask="Shall I use capitals?", write={"asking.txt": "a\n"}),
        unit("Free note", write={"free2.txt": "f\n"}), merge_approved=True)
    asking = unit_run(run, 1)
    waits(run, 1, "Waits for your answer")
    until(lambda: units(run)[2]["state"] == "done", what="the other unit")
    assert current(run)["progress"].endswith("Unit 1 waits for your answer"), current(run)["progress"]
    reply = request(path + "/runs", {
        "conversation_id": asking["conversation_id"], "prompt": "Yes, please.", "kind": "build",
        "selection": codex, "reviewer": claude})
    finished(reply)
    assert unit_run(run, 1)["id"] == reply["id"], units(run)
    n = number(reply)
    waits(run, 1, f"Waits for you to merge #{n}")
    until(lambda: watch(reply)["checks"]["state"] == "green", what="green")
    time.sleep(1)
    assert n not in merged(), "the sprint's grant covers what the sprint launched, nothing else"
    allow(n)
    finished(run, 60)
    print("✓ A unit's question waits for the person alone. Their own turn in its chat takes the unit over and"
          " merges on their word only.", flush=True)

    # ---- The planner runs it on the person's word
    def pln(*acts):
        """What the host says of each: done above PLN's words, refused in them."""
        said = request(path + "/runs", {"kind": "ask", "role": "PLN", "selection": claude,
                                        "prompt": "MANAGE_DIRECTIVE " + json.dumps(acts)})
        return h.wait_for(said, "complete")["answer"].removesuffix("\n\nDone.")

    run = sprint(*(unit(f"Task {n}", f"HOLD:p{n}", write={f"p{n}.txt": "p\n"}) for n in range(1, 5)), merge_approved=True)
    until(lambda: started("p1") and started("p2"), what="two running")
    until(lambda: "run" in units(run)[4], what="the others in the queue")
    no = current(run)["work_ref"]["number"]
    assert pln({"do": "order", "sprint": no, "units": [4]}) == f"Next in Sprint #{no}: unit 4, then 3."
    assert pln({"do": "order", "sprint": no, "units": [1]}) == \
        "Nothing changed. Only units that have not started can change places."
    assert "Nothing was done. See sc sprint help." in pln({"do": "merge", "sprint": no})
    assert pln({"do": "pause", "sprint": 999}) == \
        "Nothing changed. #999 is not active work of yours in this project."
    let("p1")
    until(lambda: started("p4"), what="unit 4 before unit 3")
    assert not started("p3")
    paused = "is paused. A step that runs now finishes first. Merges you allowed still go through."
    assert pln({"do": "pause", "sprint": no, "unit": 3}, {"do": "pause", "sprint": no}) == \
        f"Unit 3 of Sprint #{no} {paused}\nSprint #{no} {paused}"
    until(lambda: (current(run)["progress"] or "").startswith("Paused · "), what="the sprint's line")
    let("p2")
    until(lambda: current(unit_run(run, 2))["progress"] == "Paused", what="unit 2 between steps")
    time.sleep(1.5)
    assert not started("p3") and board(run)["on_hold"] and units(run)[3]["paused"]
    if os.environ.get("SF_SCREENSHOTS"):
        browse("paused", run, 0)
    assert pln({"do": "resume", "sprint": no}) == f"Sprint #{no} goes on."
    let("p4")
    until(lambda: units(run)[2]["state"] == units(run)[4]["state"] == "done", 60, "the others done")
    assert not started("p3"), "paused on its own"
    assert request("runs/" + run["id"] + "/hold", {"paused": False, "unit": 3})["ok"]
    let("p3")
    finished(run, 60)
    # It passes the person's answer on; the merge stays theirs.
    run = sprint(unit("Asking again", ask="Which currency?", write={"again.txt": "a\n"}), unit("Later", requires=[1], write={"later.txt": "l\n"}))
    asked = unit_run(run, 1)["id"]
    waits(run, 1, "Waits for your answer")
    no = current(run)["work_ref"]["number"]
    assert pln({"do": "tell", "sprint": no, "unit": 2, "text": "Hello"}) == "Nothing changed. That unit has not started."
    assert pln({"do": "tell", "sprint": no, "unit": 1, "text": "Euro."}) == \
        f"Unit 1 of Sprint #{no}: DEV goes on with it in its chat. Its merge waits for your own word.\n\n> Euro."
    until(lambda: unit_run(run, 1)["id"] != asked, what="the unit taken over")
    reply = unit_run(run, 1)
    prompt = current(reply)["prompt"]
    assert prompt.startswith("Euro.") and "Passed on by PLN" in prompt, prompt
    finished(reply)
    waits(run, 1, f"Waits for you to merge #{number(reply)}")
    request("runs/" + run["id"] + "/cancel", {})
    h.wait_for(run, "cancelled")
    # A mini-sprint and a quick fix are its to manage in the same way.
    mini = request(path + "/runs", {"kind": "build", "role": "DEV", "prompt": "Fix addition.\n\nHOLD:mini", "selection": codex,
                                    "reviewer": codex, "planner": codex})
    no = current(mini)["work_ref"]["number"]
    assert pln({"do": "pause", "sprint": no}) == f"Mini-sprint #{no} {paused}"
    assert pln({"do": "resume", "sprint": no}) == f"Mini-sprint #{no} goes on."
    kept = "What it built so far stays in its chat."
    said = pln({"do": "cancel", "sprint": no})
    assert said == f"Mini-sprint #{no} is cancelled. {kept}", said
    h.wait_for(mini, "cancelled")
    ended = no
    quick = request(path + "/runs", {"kind": "build", "role": "DEV", "prompt": "Long running", "selection": codex})
    no = current(quick)["work_ref"]["number"]
    assert pln({"do": "pause", "sprint": no}).startswith(f"Nothing changed. Quick fix #{no} is one turn without review.")
    assert pln({"do": "cancel", "sprint": ended}) == \
        f"Nothing changed. #{ended} is not active work of yours in this project."
    assert pln({"do": "cancel", "sprint": no}) == f"Quick fix #{no} is cancelled. {kept}"
    h.wait_for(quick, "cancelled")
    print("✓ On the person's word PLN pauses, resumes or cancels work, holds a unit, changes what starts first and passes"
          " an answer to DEV. It cannot merge.", flush=True)

    # ---- Cancel ends the units too
    run = sprint(unit("Long one", "HOLD:d1", write={"d1.txt": "1\n"}), unit("Long two", "HOLD:d2", write={"d2.txt": "2\n"}),
                 merge_approved=True)
    until(lambda: started("d1") and started("d2"), what="two running")
    no = current(run)["work_ref"]["number"]
    assert pln({"do": "cancel", "sprint": no}) == f"Sprint #{no} is cancelled. {kept}"
    h.wait_for(run, "cancelled")
    for n in (1, 2):
        h.wait_for(unit_run(run, n), "cancelled")
    let("d1")
    let("d2")
    assert sql(f"SELECT count(*) FROM pull_requests p JOIN runs r ON r.id=p.run_id WHERE r.sprint_run='{run['id']}'") == "0"
    print("✓ Cancelling the sprint stops every unit.", flush=True)

    # ---- What the person sees
    run = sprint(
        unit("Import the rates", write={"rates.txt": "1\n"}),
        unit("Show the totals", write={"totals.txt": "2\n"}),
        unit("Check the currency", ask="Which currency is the default?", write={"currency.txt": "3\n"}),
        unit("Export the report", requires=[2], write={"export.txt": "4\n"}))
    rates, totals = unit_run(run, 1), unit_run(run, 2)
    finished(rates)
    allow(number(rates))
    until(lambda: units(run)[1]["state"] == "done", what="unit 1 merged")
    settled(totals, 1)
    waits(run, 4, f"Starts when you merge #{number(totals)}")
    waits(run, 3, "Waits for your answer")
    browse("waits", run, number(totals))
    request("runs/" + run["id"] + "/cancel", {})
    h.wait_for(run, "cancelled")

    # Every gh call was on the closed list; only sf/ branches and merges moved.
    for line in calls.read_text().splitlines():
        assert any(rule.fullmatch(line) for rule in draft_pr.ALLOWED), line
    assert all(ref == "refs/heads/main" or ref.startswith("refs/heads/sf/")
               for ref in git("for-each-ref", "--format=%(refname)").split())
    print("✓ Only closed-list GitHub calls and sf/ branches.", flush=True)
