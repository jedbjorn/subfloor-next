"""YOLO sprints and mini-sprints, from integration.py --yolo.

A sprint or mini-sprint launched with yolo delivers without stopping to ask:
a step that would ask decides and declares a liberty, review check-ins
continue on their own, PLN corrects the spec at most three times and then
stops for the person, a needed key still goes to Check in, and REV marks each
liberty against the code in its review.
Markers: tests/fixture_yolo.py.
"""
import json
import os
from pathlib import Path
import subprocess
import time
from waiting import until


def exercise(h, project):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs = url + "/runs"
    request(url, {**project, "mode": "small"})
    codex = {"provider": "codex", "workload": "big", "model": "standard"}
    claude = {"provider": "claude", "workload": "medium", "model": "sonnet", "effort": "high"}
    holds = [Path(h.env["CODEX_HOME"]) / "holds", Path(h.env["CLAUDE_CONFIG_DIR"]) / "holds"]
    screenshots = os.environ.get("SF_SCREENSHOTS")

    def sprint(prompt, **extra):
        return request(runs, {"kind": "sprint", "prompt": prompt, "selection": codex, "reviewer": codex,
                              "planner": claude, "yolo": True, **extra})

    def mini(prompt, **extra):
        return request(runs, {"kind": "build", "prompt": prompt, "selection": codex, "reviewer": codex,
                              "repairs": 1, "yolo": True, **extra})

    def steps(row):
        return sql(f"SELECT string_agg(step||':'||status,',' ORDER BY created_at,id) FROM runs WHERE parent_run='{row['id']}'")

    def marks(row):
        return [(i["mark"], i["by"]) for i in row["delivery"]["liberties"]["items"]]

    # Validation: only a reviewed sprint or mini-sprint takes it.
    request(runs, {"kind": "build", "prompt": "No review", "selection": codex, "yolo": True}, status=400)
    request(runs, {"kind": "ask", "prompt": "Ask", "selection": codex, "reviewer": codex, "yolo": True}, status=400)

    # 1. A mini-sprint: the step that would ask decides, declares it, and the
    # work goes on; REV marks each in its one review, and cannot approve before.
    done = wait(mini("Fix the totals YOLO_ASK YOLO_MISSING YOLO_UNDECLARED YOLO_HASTY"), "verified", timeout=120)
    d = done["delivery"]
    assert d["yolo"] is True and not done.get("question"), done
    assert steps(done) == "develop:complete,check:complete,review:complete", steps(done)
    report = d["liberties"]
    assert report["checked"] and report["checker"] == d["rounds"][0]["reviewer"], report
    assert marks(done) == [("confirmed", "DEV development"), ("not_found", "DEV development"),
                           ("undeclared", "Found in the code")], marks(done)
    assert report["items"][2]["where"] == "undeclared_helper.py"
    assert "```liberties" not in done["answer"] and "Rounded totals" not in done["answer"]
    usage = sql(f"SELECT string_agg(step,',' ORDER BY recorded_at) FROM model_usage WHERE run_id='{done['id']}'")
    assert usage == "lead,review", usage
    stored = json.loads(sql(f"SELECT liberties FROM runs WHERE parent_run='{done['id']}' AND step='develop'"))
    assert [i["where"] for i in stored] == ["calculator.py", "money.py"], stored
    first = done
    print("✓ A YOLO mini-sprint decided instead of asking, and its review marked a confirmed, "
          "a not-found and an undeclared liberty", flush=True)

    # 2. Without YOLO the same work stops to ask, as it always has.
    off = request(runs, {"kind": "build", "prompt": "Fix the totals again YOLO_ASK", "selection": codex,
                         "reviewer": codex, "repairs": 1})
    off = wait(off, "blocked", timeout=90)
    assert "yolo" not in off["delivery"] and "liberties" not in off["delivery"]
    assert off["question"] == "Which rounding should totals use?", off["question"]
    print("✓ With YOLO off the same work stopped for the question", flush=True)

    # 3. A planned sprint: liberties from PLN and DEV both reach REV,
    # whose review runs again after a restart in the middle; then PLN concludes.
    work = sprint("Add the invoice amounts YOLO_ASK YOLO_CHECK_HOLD")
    until(lambda: any((d / "yolo-check.started").exists() for d in holds), "REV never came to the liberties", 120)
    assert sql(f"SELECT status FROM runs WHERE parent_run='{work['id']}' AND step='review'") == "running"
    h.stop()
    h.launch()
    for d in holds:
        d.mkdir(exist_ok=True)
        (d / "yolo-check").touch()
    done = wait(work, "verified", timeout=120)
    assert done["delivery"]["stage"] == "concluded"
    assert sql(f"SELECT restarts FROM runs WHERE parent_run='{work['id']}' AND step='review'") == "1"
    assert marks(done) == [("confirmed", "PLN planning"), ("confirmed", "DEV development")], marks(done)
    assert steps(done).endswith("review:complete,conclude:complete"), steps(done)
    usage = sql(f"SELECT count(*) FROM model_usage WHERE run_id='{work['id']}' AND step='review'")
    assert usage == "1"
    if screenshots:
        subprocess.run(["node", "tests/yolo.mjs", str(h.port), pid, first["id"]], check=True)
    print("✓ A YOLO sprint carried PLN and DEV liberties to its review, ran that again after a restart and concluded",
          flush=True)

    # 4. A repair adds its own: the later review gets only what has no mark yet.
    done = wait(mini("Fix the totals once more YOLO_ASK REV_REPAIR"), "verified", timeout=120)
    assert len(done["delivery"]["rounds"]) == 2 and done["delivery"]["liberties"]["checked"], done["delivery"]
    assert all(mark == "confirmed" for mark, _ in marks(done)), marks(done)
    print("✓ After a repair every liberty still has its mark", flush=True)

    # 5. A key only the person can enter still goes to Check in.
    asked = wait(mini("Wire the payment check YOLO_CRED"), "blocked", timeout=90)
    assert asked["question"].startswith("Enter the payment sandbox key"), asked["question"]
    assert any(i["id"] == asked["id"] for i in request("check-in")["questions"])
    print("✓ Under YOLO a needed key still stopped at Check in", flush=True)

    # 6. Review check-ins: round 5 continues on its own and is a liberty;
    # seven rounds conclude without asking.
    h.ask_after(pid, 5)
    done = wait(mini("Cover additions. REV_ROUNDS"), "verified", timeout=180)
    d = done["delivery"]
    assert len(d["rounds"]) == 7 and d["escalations"] == [
        {"round": 5, "objections": d["escalations"][0]["objections"], "rewrite": False, "choice": "go", "auto": True}]
    assert marks(done) == [("host", "Host")], marks(done)
    print("✓ Under YOLO the round-5 check-in continued by itself and was listed as a liberty", flush=True)

    # 7. Round 8, where the spec is the likely problem: PLN corrects it and the
    # work goes on, with DEV's mini-sprint (no planner) and with a sprint.
    for started in (mini, sprint):
        done = wait(started("Never approved as written. REV_REJECT"), "verified", timeout=400)
        d = done["delivery"]
        assert len(d["rounds"]) == 9, len(d["rounds"])
        assert [(e["round"], e.get("corrected", False)) for e in d["escalations"]] == [(5, False), (8, True)]
        assert [r["round"] for r in d["respecs"]] == [8] and "respec:complete" in steps(done), steps(done)
        noted, = [i for i in d["liberties"]["items"] if i["what"].startswith("PLN corrected the spec after round 8")]
        assert noted["why"].startswith("One regression test is enough"), noted
        assert not done.get("question")
    assert "SPEC_FIXED" in d["plan"]["spec"] and done["git_handoff"]
    published = sql(f"SELECT body FROM documents WHERE id='{d['conclusion']['spec_id']}'")
    assert "SPEC_FIXED" in published, published
    print("✓ Under YOLO PLN corrected the spec at round 8 and the work went on to approval, spec published", flush=True)

    # 8. When no spec can help, it stops and asks as before.
    row = wait(mini("Never approved. REV_REJECT SPEC_HOPELESS"), "blocked", timeout=240)
    d = row["delivery"]
    assert d["stage"] == "escalated" and len(d["rounds"]) == 8, d["stage"]
    assert [e.get("auto", False) for e in d["escalations"]] == [True, False]
    assert row["question"].startswith("Round 8 of review ended without approval.")
    request(f"runs/{row['id']}/escalation", {"choice": "stop", "round": 8})
    stopped = wait(row, "blocked")
    kept = stopped["delivery"]["liberties"]
    assert kept["checked"] and "skipped" not in kept and {i["mark"] for i in kept["items"]} == {"host"}, kept
    print("✓ When PLN could not help either, round 8 stopped for the operator; stopping kept the list REV had checked", flush=True)

    # 9. Flag #60: REV always asks for changes and PLN always returns a usable
    # correction. Three corrections are allowed (rounds 8, 11, 14); the next
    # escalation point (round 17) ends the loop with a Check in card saying
    # what REV still objects to. A restart after two corrections keeps the count.
    h.ask_after(pid, 5)
    loop = mini("Never approved. SPEC_LOOP")
    until(lambda: int(sql(f"SELECT coalesce(jsonb_array_length(delivery->'respecs'),0) FROM runs WHERE id='{loop['id']}'") or "0") >= 2,
          "two spec corrections saved", timeout=300)
    h.stop()
    h.launch()
    loop = wait(loop, "blocked", timeout=500)
    d = loop["delivery"]
    assert d["stage"] == "escalated" and len(d["rounds"]) == 17, (d["stage"], len(d["rounds"]))
    assert [r["round"] for r in d["respecs"]] == [8, 11, 14], [r["round"] for r in d["respecs"]]
    assert [(e["round"], e.get("auto", False), e.get("corrected", False)) for e in d["escalations"]] == [
        (5, True, False), (8, True, True), (11, True, True), (14, True, True), (17, False, False)], d["escalations"]
    assert all("choice" in e for e in d["escalations"][:4]) and "choice" not in d["escalations"][-1]
    assert sql(f"SELECT count(*) FROM runs WHERE parent_run='{loop['id']}' AND step='respec' AND status='complete'") == "3"
    assert "Round 17 of review" in loop["question"] and "REV still objects: Credit note rule uncovered" in loop["question"], \
        loop["question"]
    assert loop["progress"] == "Waiting for you after round 17 of review."
    cards = [i for i in request("check-in")["questions"] if i["id"] == loop["id"]]
    assert len(cards) == 1 and cards[0]["question"] == loop["question"] and cards[0]["escalation"]["round"] == 17, cards
    # It starts nothing more by itself.
    time.sleep(3)
    assert sql(f"SELECT status || ':' || (delivery->>'stage') || ':' || jsonb_array_length(delivery->'respecs') "
               f"FROM runs WHERE id='{loop['id']}'") == "blocked:escalated:3"
    assert sql(f"SELECT count(*) FROM runs WHERE parent_run='{loop['id']}' AND step='respec'") == "3"
    print("✓ Under YOLO three usable spec corrections are the most, also across a restart: round 17 stopped by itself "
          "with REV's objections in Check in", flush=True)
