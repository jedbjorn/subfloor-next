"""Units of a sprint side by side, run via integration.py --parallel.

Each unit that builds has its own chat and worktree, and lands on the sprint's
branch. sprint_branch.py has what becomes of the whole. fixture_parallel.py is
the models. Held turns (HOLD:name) show what runs at the same time."""
import json
import os
import subprocess
import time
from pathlib import Path

import merge
from waiting import until


def exercise(h, project, fresh):
    request, sql, repo = h.request, h.sql, h.repo
    codex_holds, claude_holds = Path(h.env["CODEX_HOME"]) / "holds", Path(h.env["CLAUDE_CONFIG_DIR"]) / "holds"
    for folder in (codex_holds, claude_holds):
        folder.mkdir(exist_ok=True)
    path = "projects/" + project["id"]
    codex = {"provider": "codex", "workload": "medium"}
    claude = {"provider": "claude", "model": "sonnet", "workload": "medium"}

    def finished(run, timeout=30):
        """The run, once it ended as approved."""
        def ended():
            row = current(run)
            assert row["status"] in ("queued", "running", "verified"), row
            return row["status"] == "verified" and row
        return until(ended, "the end of " + run["id"], timeout)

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
                                        "reviewer": claude, "planner": codex, "max_units": 5, **extra}, **(expect or {}))

    def current(run):
        return next(r for r in request("state?conversation=" + run["conversation_id"])["runs"] if r["id"] == run["id"])

    def board(run):
        return next(r for r in request("state?project=" + project["id"])["sprints"] if r["id"] == run["id"])

    def units(run):
        return {u["unit"]: u for u in board(run).get("unit_runs") or []}

    def unit_run(run, n):
        u = until(lambda: (u := units(run).get(n)) and u.get("run") and u, f"unit {n} started")
        return {"id": u["run"], "conversation_id": u["conversation_id"]}

    def let(name, folder=None):
        for holds in ([folder] if folder else [codex_holds, claude_holds]):
            (holds / name).touch()

    def started(name, folder=codex_holds):
        file = folder / (name + ".started")
        return len(file.read_text().splitlines()) if file.exists() else 0

    def waits(run, n, words):
        return until(lambda: units(run)[n].get("waits") == words, f"unit {n}: {words}")

    def browse(name, run):
        subprocess.run(["node", "tests/parallel.mjs", str(h.port), json.dumps(
            {"project": project["id"], "run": run["id"], "name": name})], check=True)

    def files(run):
        """The notes PLN saw when it concluded."""
        return finished(run, 90)["delivery"]["conclusion"]["summary"].split("Files: ")[1].rstrip(".").split()

    def concluded(run, *names):
        seen = files(run)
        assert seen == list(names), (seen, units(run))

    # The default branch starts working: the calculator is right already.
    if merge.git(repo, "symbolic-ref", "--short", "HEAD") != "main":
        merge.git(repo, "branch", "-m", "main")
    source = repo / "calculator.py"
    source.write_text(source.read_text().replace("a - b", "a + b"))
    merge.git(repo, "add", "calculator.py")
    merge.git(repo, "commit", "-qm", "Correct addition")
    request(path, {**project, "mode": "small"})

    # ---- Planned while the project is Solo: one unit after another, in one checkout
    h.one_checkout(project["id"])
    run = sprint(unit("First note", "HOLD:first", write={"one.txt": "1\n"}), unit("Second note", write={"two.txt": "2\n"}))
    until(lambda: started("first"), "the first unit")
    h.one_checkout(project["id"], False)
    row = current(run)["delivery"]
    assert "parallel" not in row and [u["state"] for u in row["units"]] == ["active", "pending"], row
    assert "unit_runs" not in board(run) and sql("SELECT count(*) FROM runs WHERE sprint_run IS NOT NULL") == "0"
    # They have no pause of their own.
    request("runs/" + run["id"] + "/hold", {"paused": True, "unit": 2}, status=409)
    request("runs/" + run["id"] + "/cancel", {})
    let("first")
    h.wait_for(run, "cancelled")
    request("runs/" + run["id"] + "/hold", {"paused": False}, status=409)
    print("✓ Planned in a Solo project, units share the sprint's checkout and run one after another.", flush=True)

    # ---- Two at once, a dependent one after the one it needs
    run = sprint(
        unit("Note one", "HOLD:a1", write={"one.txt": "1\n"}),
        unit("Note two", "HOLD:a2", write={"two.txt": "2\n"}),
        unit("Note three", "HOLD:a3", requires=[1], needs=["one.txt"], without=["two.txt"], write={"three.txt": "3\n"}))
    until(lambda: started("a1") and started("a2"), "two DEV steps at once")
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
    until(lambda: started("a3"), "unit 3")
    assert units(run)[1]["state"] == "done" and units(run)[2]["state"] == "active" and started("a2") == 1
    if os.environ.get("SF_SCREENSHOTS"):
        browse("running", run)
    let("a2")
    let("a3")
    concluded(run, "one.txt", "three.txt", "two.txt")
    done = current(run)
    assert {(s["unit"], s["lane"]) for s in done["assignments"] if s["step"] == "develop" and s.get("unit") in (1, 2)} == {
        (1, now[1]["lane"]), (2, now[2]["lane"])}
    label = json.loads(sql(f"SELECT work_ref FROM work_references WHERE run_id='{two['id']}'"))
    assert label["number"] == done["work_ref"]["number"] and label["unit"] == 2 and label["title"] == "Note two", label
    print("✓ Two DEV seats at once, each with its own worktree. The dependent unit starts once the one it needs is approved.",
          flush=True)

    # ---- A finished sprint from before the sprint branch, with a pull request per unit, is still read
    sql(f"""UPDATE runs SET delivery=delivery-'flow'-'branch'||'{{"parallel":true,"merged":"abc","rounds":[]}}' WHERE id='{run['id']}';
        UPDATE runs SET delivery=delivery#-'{{part,local}}' WHERE sprint_run='{run['id']}'""")
    report = request("runs/" + run["id"] + "/report", raw=True)[1].decode()
    assert "each unit in its own pull request" in report and "Unit 3 · Note three" in report, report
    browse("earlier", run)
    print("✓ A finished sprint with a pull request per unit still shows its units and its report.", flush=True)

    # ---- Reports beside builds; REV's findings
    run = sprint(
        unit("Look around", "Say what is there.", kind="report"),
        unit("Reviewed note", "REV_REPAIR", requires=[1], write={"reviewed.txt": "v\n"}),
        unit("Free note", write={"free.txt": "f\n"}),
        unit("Look again", "Say what is there now.", kind="report", requires=[2, 3]))
    concluded(run, "free.txt", "note-2.txt", "reviewed.txt")
    rounds = [len(current(unit_run(run, n))["delivery"]["rounds"]) for n in (2, 3)]
    assert rounds == [2, 1], rounds
    told = [json.loads(line) for line in sql(
        f"SELECT to_jsonb(summary) FROM work_items WHERE run_id='{run['id']}' AND kind='report' ORDER BY position").splitlines()]
    assert "no text files" in told[0], told
    assert "free.txt" in told[1] and "note-2.txt" in told[1], told
    print("✓ Reports run in the sprint's own checkout, from what is on the branch by then. Review rounds are the unit's own.", flush=True)

    # ---- A restart with two units running: both go on
    run = sprint(
        unit("Cut one", "CUT:c1", write={"cut1.txt": "1\n"}),
        unit("Cut two", "CUT:c2", write={"cut2.txt": "2\n"}))
    until(lambda: started("c1") and started("c2"), "two running")
    h.stop()
    h.launch()
    until(lambda: started("c1") == started("c2") == 2, "both back")
    let("c1")
    let("c2")
    kept = files(run)
    cut = [unit_run(run, n) for n in (1, 2)]
    assert sql(f"SELECT count(*) FROM runs WHERE sprint_run='{run['id']}'") == "2"
    assert sql(f"SELECT count(*) FROM runs WHERE restarts>0 AND parent_run IN ('{cut[0]['id']}','{cut[1]['id']}')") == "2"
    assert {"cut1.txt", "cut2.txt", "partial.txt"} <= set(kept), kept
    print("✓ After a restart both running units go on from their worktrees, in the same runs.", flush=True)

    # ---- A usage limit on one unit; the model picked on the sprint goes on
    run = sprint(
        unit("Limited note", "LIMIT_DEV_CODEX_START", write={"limited.txt": "l\n"}),
        unit("Other note", write={"other.txt": "o\n"}))
    paused = unit_run(run, 1)
    until(lambda: current(paused)["delivery"]["stage"] == "limited", "the pause")
    waits(run, 1, "Paused at a usage limit")
    until(lambda: units(run)[2]["state"] == "done", "the other unit")
    assert current(run)["status"] == "running" and units(run)[1]["state"] == "active"
    request("runs/" + run["id"] + "/route", {"role": "DEV", "unit": 1, "provider": "claude", "model": "sonnet", "effort": None})
    concluded(run, "continued.txt", "limited.txt", "other.txt")
    assert current(paused)["delivery"]["rounds"][0]["developer"]["provider"] == "claude"
    print("✓ A usage limit pauses its own unit only. A model picked for it on the sprint lets it go on.", flush=True)

    # ---- A question, a stop and the person going on in the unit's chat
    run = sprint(
        unit("Asking note", ask="Shall I use capitals?", write={"asking.txt": "a\n"}),
        unit("Free note", write={"free2.txt": "f\n"}))
    asking = unit_run(run, 1)
    waits(run, 1, "Waits for your answer")
    until(lambda: units(run)[2]["state"] == "done", "the other unit")
    assert current(run)["progress"].endswith("Unit 1 waits for your answer"), current(run)["progress"]
    reply = request(path + "/runs", {
        "conversation_id": asking["conversation_id"], "prompt": "Yes, please.", "kind": "build",
        "selection": codex, "reviewer": claude})
    finished(reply)
    assert unit_run(run, 1)["id"] == reply["id"], units(run)
    concluded(run, "asking.txt", "free2.txt")
    print("✓ A unit's question waits for the person alone. Their own turn in its chat takes the unit over.", flush=True)

    # ---- The same while the sprint itself is queued: its report goes on after a limit
    run = sprint(
        unit("Asking once more", ask="Shall I use dots?", write={"dots.txt": "d\n"}),
        unit("Plain note", write={"plain.txt": "p\n"}),
        unit("Look around", "Say what is there. LIMIT_REV_CODEX_START", kind="report"), planner=claude)
    asking = unit_run(run, 1)
    waits(run, 1, "Waits for your answer")
    until(lambda: current(run)["delivery"]["stage"] == "limited", "the report's pause")
    request("runs/" + run["id"] + "/hold", {"paused": True})
    request("runs/" + run["id"] + "/route", {"role": "DEV", "provider": "claude", "model": "sonnet", "effort": None})
    until(lambda: sql(f"SELECT step FROM runs WHERE parent_run='{run['id']}' AND status='queued'") == "unit",
          "the report in the queue")
    assert current(run)["status"] == "queued"
    reply = request(path + "/runs", {
        "conversation_id": asking["conversation_id"], "prompt": "Yes, please.", "kind": "build",
        "selection": codex, "reviewer": claude})
    assert current(run)["status"] == "queued"
    assert sql(f"SELECT unit_run FROM work_items WHERE run_id='{run['id']}' AND unit=1") == reply["id"]
    request("runs/" + run["id"] + "/hold", {"paused": False})
    concluded(run, "dots.txt", "plain.txt")
    print("✓ Their turn in the chat takes the unit over also while the sprint waits for a seat.", flush=True)

    # ---- The planner runs it on the person's word
    def pln(*acts):
        """What the host says of each: done above PLN's words, refused in them."""
        said = request(path + "/runs", {"kind": "ask", "role": "PLN", "selection": claude,
                                        "prompt": "MANAGE_DIRECTIVE " + json.dumps(acts)})
        return h.wait_for(said, "complete")["answer"].removesuffix("\n\nDone.")

    run = sprint(*(unit(f"Task {n}", f"HOLD:p{n}", write={f"p{n}.txt": "p\n"}) for n in range(1, 5)))
    until(lambda: started("p1") and started("p2"), "two running")
    until(lambda: "run" in units(run)[4], "the others in the queue")
    no = current(run)["work_ref"]["number"]
    assert pln({"do": "order", "sprint": no, "units": [4]}) == f"Next in Sprint #{no}: unit 4, then 3."
    assert pln({"do": "order", "sprint": no, "units": [1]}) == \
        "Nothing changed. Only units that have not started can change places."
    assert "Nothing was done. See sc sprint help." in pln({"do": "merge", "sprint": no})
    assert pln({"do": "pause", "sprint": 999}) == \
        "Nothing changed. #999 is not active work of yours in this project."
    let("p1")
    until(lambda: started("p4"), "unit 4 before unit 3")
    assert not started("p3")
    paused = "is paused. A step that runs now finishes first. Merges you allowed wait until you resume."
    assert pln({"do": "pause", "sprint": no, "unit": 3}, {"do": "pause", "sprint": no}) == \
        f"Unit 3 of Sprint #{no} {paused}\nSprint #{no} {paused}"
    until(lambda: (current(run)["progress"] or "").startswith("Paused · "), "the sprint's line")
    let("p2")
    until(lambda: current(unit_run(run, 2))["progress"] == "Paused", "unit 2 between steps")
    time.sleep(1.5)
    assert not started("p3") and board(run)["on_hold"] and units(run)[3]["paused"]
    if os.environ.get("SF_SCREENSHOTS"):
        browse("paused", run)
    assert pln({"do": "resume", "sprint": no}) == f"Sprint #{no} goes on."
    let("p4")
    until(lambda: units(run)[2]["state"] == units(run)[4]["state"] == "done", "the others done", timeout=60)
    assert not started("p3"), "paused on its own"
    assert request("runs/" + run["id"] + "/hold", {"paused": False, "unit": 3})["ok"]
    let("p3")
    finished(run, 60)
    # It passes the person's answer on.
    run = sprint(unit("Asking again", ask="Which currency?", write={"again.txt": "a\n"}), unit("Later", requires=[1], write={"later.txt": "l\n"}))
    asked = unit_run(run, 1)["id"]
    waits(run, 1, "Waits for your answer")
    no = current(run)["work_ref"]["number"]
    assert pln({"do": "tell", "sprint": no, "unit": 2, "text": "Hello"}) == "Nothing changed. That unit has not started."
    assert pln({"do": "tell", "sprint": no, "unit": 1, "text": "Euro."}) == \
        f"Unit 1 of Sprint #{no}: DEV goes on with it in its chat.\n\n> Euro."
    until(lambda: unit_run(run, 1)["id"] != asked, "the unit taken over")
    reply = unit_run(run, 1)
    prompt = current(reply)["prompt"]
    assert prompt.startswith("Euro.") and "Passed on by PLN" in prompt, prompt
    finished(reply)
    concluded(run, "again.txt", "later.txt")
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
    run = sprint(unit("Long one", "HOLD:d1", write={"d1.txt": "1\n"}), unit("Long two", "HOLD:d2", write={"d2.txt": "2\n"}))
    until(lambda: started("d1") and started("d2"), "two running")
    no = current(run)["work_ref"]["number"]
    assert pln({"do": "cancel", "sprint": no}) == f"Sprint #{no} is cancelled. {kept}"
    h.wait_for(run, "cancelled")
    for n in (1, 2):
        h.wait_for(unit_run(run, n), "cancelled")
    let("d1")
    let("d2")
    print("✓ Cancelling the sprint stops every unit.", flush=True)

    # ---- What the person sees
    run = sprint(
        unit("Import the rates", write={"rates.txt": "1\n"}),
        unit("Show the totals", write={"totals.txt": "2\n"}),
        unit("Check the currency", ask="Which currency is the default?", write={"currency.txt": "3\n"}),
        unit("Export the report", requires=[3], write={"export.txt": "4\n"}))
    until(lambda: (u := units(run)) and u[1]["state"] == u[2]["state"] == "done", "units 1 and 2 landed")
    waits(run, 3, "Waits for your answer")
    waits(run, 4, "Starts after unit 3")
    browse("waits", run)
    request("runs/" + run["id"] + "/cancel", {})
    h.wait_for(run, "cancelled")
