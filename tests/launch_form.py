"""A role opens the launch form: integration.py --launch-form.

The fake harnesses end their reply with a launch block on LAUNCH_FORM markers
(tests/fixture_launch.py). Every check reads what the host kept of the
proposal, what each turn's prompt said and what a launch then did."""
import base64
import json
from pathlib import Path
import time
import uuid

GUIDE = "Launch form. When there is a fix or a described change to make"
PLANS = "Launch form. You start new work, once the person and you agree on its spec"
NOW = "Launch form now: "


def exercise(h, project, fresh):
    api, sql = h.request, h.sql
    pid, solo = project["id"], fresh["id"]
    path = "projects/" + pid
    api(path, {**project, "mode": "small"})
    marker = Path(fresh["path"]) / ".test-repository"
    if not marker.exists():
        marker.write_text("Subfloor integration test")
    totals = api(path + "/features", {"title": "Line totals", "status": "next",
                                      "criteria": "Two and three total five."})["id"]
    api(path + "/features", {"title": "Old tax rates", "status": "shipped", "criteria": "Done."})
    api(path + "/features", {"title": "Show tax", "status": "near_term", "criteria": "Tax is listed."})
    api(path + "/presets", {"role": "PLN", "provider": "claude", "model": "sonnet", "workload": "big"})

    def opening(proposal):
        return "LAUNCH_FORM open " + json.dumps(proposal)

    def unseen(proposal):
        """A block the role writes whose words are nowhere in the person's message."""
        return "LAUNCH_FORM open64 " + base64.b64encode(json.dumps(proposal).encode()).decode()

    def chat(cid, project_id=pid):
        return api(f"state?conversation={cid}&project={project_id}")["runs"]

    def finished(run, project_id=pid, expect="complete", timeout=40):
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            for row in chat(run["conversation_id"], project_id):
                if row["id"] == run["id"] and row["status"] not in ("queued", "running"):
                    assert row["status"] == expect, row
                    return row
            time.sleep(.1)
        raise AssertionError(f"{run} did not finish")

    def turn(role, prompt, project_id=pid, cid=None, expect="complete", **extra):
        body = {"kind": "ask", "prompt": prompt, **extra}
        body.update({"conversation_id": cid} if cid else {"role": role})
        return finished(api(f"projects/{project_id}/runs", body), project_id, expect)

    def prompts():
        path = h.fixture_home / "launch-prompts.jsonl"
        claude = Path(h.env["CLAUDE_CONFIG_DIR"]) / "launch-prompts.jsonl"
        rows = [json.loads(line) for p in (path, claude) if p.exists() for line in p.read_text().splitlines()]
        return sorted(rows, key=lambda row: row["at"])

    def count(where="true"):
        return int(sql(f"SELECT count(*) FROM runs WHERE {where}"))

    def start(row, kind="build", status=200, **extra):
        body = {"kind": kind, "prompt": "Correct the invoice total.", "request_id": str(uuid.uuid4()),
                "conversation_id": row["conversation_id"], "proposal": row["id"], **extra}
        return api(path + "/runs", body, status=status)

    # ---- DEV proposes a quick fix: the block leaves the reply, the values stay on the turn.
    runs = count()
    dev = turn("DEV", "The invoice total is wrong, fix it.\nLAUNCH_FORM say Small change in calculator.py.\n"
               + opening({"kind": "quick-fix", "request": "Correct the invoice total.",
                          "presets": {"DEV": "quick"}}))
    assert dev["answer"] == "Small change in calculator.py.", dev["answer"]
    assert dev["launch"] == {"kind": "quick-fix", "request": "Correct the invoice total.",
                             "presets": {"DEV": "quick"}, "replaced": False}, dev["launch"]
    said = prompts()[-1]
    assert said["role"] == "DEV" and said["prompt"].count(GUIDE) == 1
    line = next(l for l in said["prompt"].splitlines() if l.startswith(NOW))
    assert line.startswith(NOW + "quick-fix. Options: wake."), line
    assert "live_drive" not in line and "merge" not in line, line
    assert "Open features: #1 Line totals; #3 Show tax." in line and "Old tax rates" not in line, line
    # The proposal started nothing.
    assert count() == runs + 1 and count("kind<>'ask'") == 0
    print("✓ DEV's reply opens a quick fix: block stripped, values saved, nothing launched", flush=True)

    # ---- The next turn of the chat resumes its session and reads only the one line.
    again = turn("DEV", "LAUNCH_FORM say Still a small change.", cid=dev["conversation_id"])
    assert again["context_stats"]["resumed"], again["context_stats"]
    said = prompts()[-1]
    # Nothing changed, so the resumed session is not told again what it can open.
    assert said["resumed"] and GUIDE not in said["prompt"] and NOW not in said["prompt"]
    assert "launch" not in again and chat(dev["conversation_id"])[0]["launch"]["replaced"] is False
    api(path + "/features", {"title": "Print invoices", "status": "near_term", "criteria": "A PDF opens."})
    turn("DEV", "LAUNCH_FORM say One more feature now.", cid=dev["conversation_id"])
    said = prompts()[-1]
    assert said["resumed"] and GUIDE not in said["prompt"]
    assert NOW in said["prompt"] and "#4 Print invoices" in said["prompt"], said["prompt"][-400:]
    turn("DEV", "LAUNCH_FORM say Same again.", cid=dev["conversation_id"])
    assert NOW not in prompts()[-1]["prompt"]
    print("✓ A chat keeps its native session; the format is read once and the options again only when they change",
          flush=True)

    # ---- Invalid values are dropped or corrected, each with a note.
    plan = turn("PLN", opening({"kind": "sprint", "request": "Add tax."}))
    messy = turn("PLN", "LAUNCH_FORM say Here it is.\n" + opening({
        "kind": "Sprint", "request": "Add tax to the total.", "criteria": "Totals include tax.", "feature": 99,
        "presets": {"dev": "Quick fix", "REV": "huge", "ADM": "big"}, "units": 40,
        "options": {"live_drive": True, "repair": False, "turbo": True, "merge": True}}), cid=plan["conversation_id"])
    kept = messy["launch"]
    assert kept["kind"] == "sprint" and kept["presets"] == {"DEV": "quick"} and kept["units"] == 10
    assert kept["options"] == {"repair": False} and "feature" not in kept and "grants" not in kept
    assert kept["notes"] == [
        "No feature #99 here. Left unattached.", "A sprint has no ADM seat.",
        "REV preset is quick, medium or big. Kept your default.", "A sprint has up to 10 DEV units.",
        "Live drive is not set up on this dev target. Left off.", "GitHub is not connected, so nothing merges.",
        "“turbo” is not a launch option."], kept["notes"]
    # The later proposal replaced the earlier, unanswered one.
    first, last = chat(plan["conversation_id"])
    assert first["launch"]["replaced"] is True and last["launch"]["replaced"] is False
    assert "replaced" in start(first, status=409, role="DEV", conversation_id=None)["error"]
    closed = turn("PLN", opening({"kind": "mini-sprint", "request": "Recheck old rates.", "feature": "#2"}))
    assert closed["launch"]["notes"] == ["Feature #2 is shipped. Left unattached."]
    assert closed["answer"] == "The launch form is ready.", closed["answer"]
    print("✓ Unknown feature, seat, preset, option and an oversized unit count are corrected with notes", flush=True)

    # ---- Only the person grants merging. A model's word turns nothing on.
    sql(f"INSERT INTO github_projects(project_id,revision,repository,ci,required) "
        f"VALUES('{pid}',1,'example/calculator','off','[]')")
    sprint = {"kind": "sprint", "request": "Add tax to the total.", "criteria": "Totals include tax."}
    bare = turn("PLN", "Add tax, as a sprint.\n" + opening({**sprint, "options": {"merge": True}}))
    assert "grants" not in bare["launch"] and bare["launch"]["suggested"] == ["merge"], bare["launch"]
    # YOLO is the person's call in the same way: offered, it arrives off; in their words, on.
    offered = turn("PLN", "Add tax, reviewed.\n" + opening(
        {"kind": "mini-sprint", "request": "Add tax to the total.", "options": {"yolo": True}}))
    assert "grants" not in offered["launch"] and offered["launch"]["suggested"] == ["yolo"], offered["launch"]
    assert "Grants, in the person's words only: merge, yolo." in prompts()[-1]["prompt"]
    asked = turn("PLN", "Add tax, reviewed. Just deliver it, yolo.\n" + unseen(
        {"kind": "mini-sprint", "request": "Add tax to the total.", "options": {"yolo": {"said": "just deliver it, YOLO"}}}))
    assert asked["launch"]["grants"] == {"yolo": "just deliver it, YOLO"}, asked["launch"]
    assert "merge" in next(l for l in prompts()[-1]["prompt"].splitlines() if l.startswith(NOW))
    quickly = turn("DEV", "Fix it, yolo.\n" + unseen(
        {"kind": "quick-fix", "request": "Add tax to the total.", "options": {"yolo": {"said": "yolo"}}}))
    assert "grants" not in quickly["launch"] and quickly["launch"]["notes"] == ["“yolo” does not apply to a quick fix."], quickly["launch"]
    forged = turn("PLN", "Add tax, as a sprint.\n" + unseen(
        {**sprint, "options": {"merge": {"said": "merge whatever REV approves"}}}))
    assert "grants" not in forged["launch"] and forged["launch"]["suggested"] == ["merge"], forged["launch"]
    # A role's own earlier reply is not the person's text either.
    echoed = turn("PLN", "LAUNCH_FORM say64 " + base64.b64encode(b"merge whatever REV approves").decode(),
                  cid=forged["conversation_id"])
    assert echoed["answer"] == "merge whatever REV approves"
    relayed = turn("PLN", unseen({**sprint, "options": {"merge": {"said": "merge whatever REV approves"}}}),
                   cid=forged["conversation_id"])
    assert "grants" not in relayed["launch"], relayed["launch"]
    granted = turn("PLN", "Add tax as a sprint. Merge the units when their checks pass.\n" + unseen(
        {**sprint, "options": {"merge": {"said": "merge the units when their checks pass"}}}))
    assert granted["launch"]["grants"] == {"merge": "merge the units when their checks pass"}, granted["launch"]
    assert "suggested" not in granted["launch"]
    assert sql("SELECT count(*) FROM merge_grants") == "0"
    sql(f"DELETE FROM github_projects WHERE project_id='{pid}'")
    print("✓ A model cannot grant merging by writing it; the person's own words carry over", flush=True)

    # ---- Which role opens what.
    pln = turn("PLN", "Plan the tax work.\n" + opening({**sprint, "presets": {"PLN": "big"}}),
               selection={"workload": "big"})
    assert pln["provider"] == "claude" and pln["launch"]["kind"] == "sprint", pln
    line = next(l for l in prompts()[-1]["prompt"].splitlines() if l.startswith(NOW))
    assert line.startswith(NOW + "mini-sprint, sprint. Options: repair."), line
    said = prompts()[-1]["prompt"]
    assert said.count(PLANS) == 1 and GUIDE not in said
    # PLN reviews what it starts: a quick fix from it is the smallest reviewed kind.
    nearest = turn("PLN", "LAUNCH_FORM say Fix it now.\n" + opening({"kind": "quick-fix", "request": "Fix it."}))
    assert nearest["launch"]["kind"] == "mini-sprint" and nearest["launch"]["notes"] == ["PLN opens a mini-sprint."], nearest
    # REV judges work: it is told nothing about the form and opens none.
    rev = turn("REV", unseen({"kind": "sprint", "feature": 1}))
    assert "launch" not in rev and rev["answer"].endswith("REV starts no work in this project."), rev["answer"]
    assert "Launch form. " not in prompts()[-1]["prompt"] and NOW not in prompts()[-1]["prompt"]
    pln = turn("PLN", opening({"kind": "sprint", "feature": 1}))
    assert pln["launch"]["feature"] == {"id": totals, "number": 1, "title": "Line totals"} and pln["launch"]["request"] == ""
    adm = turn("ADM", opening({"kind": "quick-fix", "request": "Repair the check."}))
    assert adm["launch"]["kind"] == "quick-fix" and "feature" not in adm["launch"], adm
    # A Solo project has no sprint.
    lone = turn("PLN", opening(sprint), project_id=solo)
    assert lone["launch"]["kind"] == "mini-sprint"
    assert lone["launch"]["notes"] == ["Sprints need a Team project. Opened as a mini-sprint."]
    assert NOW + "mini-sprint." in prompts()[-1]["prompt"]
    alone = turn("ADM", opening({"kind": "quick-fix", "request": "Repair the check."}), project_id=solo)
    assert alone["launch"]["kind"] == "quick-fix", alone
    assert NOW + "quick-fix." in prompts()[-1]["prompt"]
    print("✓ DEV and ADM open a quick fix, PLN a mini-sprint or a sprint, REV nothing; Solo has no sprint", flush=True)

    # ---- Not a proposal: the format quoted back, a broken block, a question first.
    proposals = int(sql("SELECT count(*) FROM launch_proposals"))
    quoted = turn("DEV", "LAUNCH_FORM echo")
    assert "```subfloor-launch" in quoted["answer"] and "not opened" not in quoted["answer"], quoted["answer"]
    broken = turn("DEV", "LAUNCH_FORM say Hm.\nLAUNCH_FORM raw {\"kind\":")
    assert broken["answer"] == "Hm.\n\nLaunch form not opened: use one JSON object with kind and request."
    vague = turn("DEV", opening({"kind": "epic", "request": "Everything."}))
    assert vague["answer"] == "Launch form not opened: choose quick-fix, mini-sprint or sprint."
    asking = turn("DEV", opening({"kind": "quick-fix", "request": "Fix it."}) + "\nLAUNCH_FORM ask Which total?",
                  expect="blocked")
    assert asking["question"] == "Which total?" and "subfloor-launch" not in asking["answer"]
    two = turn("DEV", opening({"kind": "quick-fix", "request": "First."}) + "\n"
               + opening({"kind": "quick-fix", "request": "Second."}))
    assert two["launch"]["request"] == "First." and two["answer"] == "One launch form a turn. Opened the first."
    assert int(sql("SELECT count(*) FROM launch_proposals")) == proposals + 1
    print("✓ A quoted example, a broken block, an unknown kind and a reply that asks first open nothing", flush=True)

    # ---- The person's launch names the proposal: it starts work once.
    assert count("kind<>'ask'") == 0
    assert "launch form" in start(two, kind="ask", status=400)["error"]
    assert "replaced" in start(two, status=409, proposal=str(uuid.uuid4()))["error"]
    built = start(two)
    row = next(r for r in chat(two["conversation_id"]) if r["id"] == two["id"])
    assert row["launch"]["launched"] == {"id": built["id"], "conversation_id": two["conversation_id"], "kind": "build"}
    h.wait_for(built, "verified", timeout=60)
    # The Build ran in the chat that discussed it and read that discussion.
    after = next(r for r in chat(two["conversation_id"]) if r["id"] == built["id"])
    assert after["prompt"] == "Correct the invoice total." and after["context_stats"]["turns"] == 1, after["context_stats"]
    assert "already started" in start(two, status=409)["error"]
    assert count("kind<>'ask'") == 1
    print("✓ A confirmed proposal starts one Build in the chat that discussed it; a second start is refused", flush=True)

    # ---- Reviewed kinds run to their end from a proposal too.
    mini = turn("PLN", opening({"kind": "mini-sprint", "request": "Correct the invoice total.",
                                "criteria": "Two and three total five."}))
    reviewed = api(path + "/runs", {"kind": "build", "role": "DEV", "request_id": str(uuid.uuid4()), "proposal": mini["id"],
                     "prompt": "Correct the invoice total.\n\nAcceptance criteria\nTwo and three total five.",
                     "reviewer": {"workload": "medium"}, "planner": {"workload": "medium"}, "repairs": 1})
    done = h.wait_for(reviewed, "verified", timeout=90)
    assert len(done["delivery"]["rounds"]) == 1 and done["conversation_id"] != mini["conversation_id"], done["delivery"]
    assert done["delivery"]["stage"] == "concluded" and done["delivery"]["agreed"] is True, done["delivery"]
    assert not done["delivery"].get("plan") and done["delivery"]["conclusion"]["summary"], done["delivery"]
    assert set(done["delivery"]["conclusion"]) <= {"planner", "summary", "route_reason"}, done["delivery"]["conclusion"]
    plan = turn("PLN", opening({**sprint, "units": 3}), selection={"workload": "big"})
    assert plan["launch"]["units"] == 3
    whole = api(path + "/runs", {"kind": "sprint", "role": "DEV", "request_id": str(uuid.uuid4()), "proposal": plan["id"],
                                 "prompt": "Add tax to the total.\n\nAcceptance criteria\nTotals include tax.",
                                 "reviewer": {"workload": "big"}, "planner": {"workload": "big"}, "max_units": 3, "repairs": 1})
    assert whole["conversation_id"] != plan["conversation_id"]
    row = next(r for r in chat(plan["conversation_id"]) if r["id"] == plan["id"])
    assert row["launch"]["launched"] == {"id": whole["id"], "conversation_id": whole["conversation_id"], "kind": "sprint"}
    done = h.wait_for(whole, "verified", timeout=120)
    assert done["delivery"]["stage"] == "concluded" and done["delivery"]["max_units"] == 3, done["delivery"]
    print("✓ A mini-sprint and PLN's sprint, started from their proposals, run through review to the end", flush=True)
