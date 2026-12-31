"""A role starts work from its reply: integration.py --launch-form.

The fake harnesses end their reply with a launch block on LAUNCH_FORM markers
(tests/fixture_launch.py). Every check reads what the host kept of the
proposal, what each turn's prompt said and what a launch then did."""
import base64
import json
from pathlib import Path
import time
import uuid

import attach

GUIDE = "Kinds: quick-fix (you build it, in one turn)"
PLANS = "You start new work once the person and you agree on its spec."
NOW = "You can start: "
WAITS = "Here the finished pull request waits for you to merge it."
SPRINT = {"kind": "sprint", "request": "Add tax to the total.", "criteria": "Totals include tax."}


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
    tax = api(path + "/features", {"title": "Show tax", "status": "near_term", "criteria": "Tax is listed."})["id"]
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
        body = {"kind": "ask", "prompt": prompt, "request_id": str(uuid.uuid4()), **extra}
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
                             "presets": {"DEV": "quick"}, "replaced": False, "seen": False}, dev["launch"]
    said = prompts()[-1]
    assert said["role"] == "DEV" and said["prompt"].count(GUIDE) == 1
    line = next(l for l in said["prompt"].splitlines() if l.startswith(NOW))
    assert line.startswith(NOW + "quick-fix, mini-sprint. Options: repair."), line
    assert "live_drive" not in line and "merge" not in line and "wake" not in line, line
    # A new chat has the open features where it reads how things stand.
    assert "Open features" not in line and "Old tax rates" not in said["prompt"], line
    assert "Other open features: #1 Line totals; #3 Show tax." in said["prompt"], said["prompt"]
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
        "REV: no model you can use now matches “huge”. Kept your default.", "A sprint has up to 10 DEV units.",
        "Live drive is not set up on this dev target. Left off.", "GitHub is not connected, so nothing merges.",
        "“turbo” is not a launch option."], kept["notes"]
    # The later proposal replaced the earlier, unanswered one.
    first, last = chat(plan["conversation_id"])
    assert first["launch"]["replaced"] is True and last["launch"]["replaced"] is False
    assert "replaced" in start(first, status=409, role="DEV", conversation_id=None)["error"]
    closed = turn("PLN", opening({"kind": "sprint", "request": "Recheck old rates.", "feature": "#2"}))
    assert closed["launch"]["notes"] == ["Feature #2 is shipped. Left unattached."]
    assert closed["answer"] == "The launch form is ready.", closed["answer"]
    print("✓ Unknown feature, seat, preset, option and an oversized unit count are corrected with notes", flush=True)

    # ---- A model the person named reaches the form. Several matches and none are said.
    named = turn("PLN", opening({**SPRINT, "seats": {"DEV": "codex custom-model high", "REV": "Claude sonnet", "PLN": "big"}}))
    assert named["launch"]["presets"] == {"PLN": "big"}, named["launch"]
    assert named["launch"]["models"]["REV"]["provider"] == "claude", named["launch"]
    assert named["launch"]["notes"] == ["DEV: no model you can use now matches “codex custom-model high”. Kept your default."]
    print("✓ A preset or a model the person named for a seat reaches the form", flush=True)

    # ---- Merging is part of a sprint: a role can only turn it off. Where merging deploys, it waits for a click.
    sql(f"INSERT INTO github_projects(project_id,revision,repository,ci,required) "
        f"VALUES('{pid}',1,'example/calculator','off','[]')")
    # Nobody has said whether merging deploys: as where it does not.
    unknown = api(path + "/merge-settings")
    assert unknown["merge_deploys"] is None and unknown["branch"] is None, unknown
    early = turn("PLN", "Add tax, as a sprint.\n" + opening({**SPRINT, "options": {"merge": True}}))
    assert unknown["merge_waits"] is False and early["launch"]["options"] == {"merge": True}, early["launch"]
    assert "Options: repair, merge." in prompts()[-1]["prompt"].replace("live_drive, ", "")
    assert "branch" not in api(path + "/merge-settings", {"merge_deploys": False})
    off = turn("PLN", "Add tax, as a sprint.\n" + opening({**SPRINT, "options": {"merge": False}}))
    assert off["launch"]["options"] == {"merge": False}, off["launch"]
    assert "Options: repair, merge. Grants, in the person's words only: yolo." in prompts()[-1]["prompt"].replace("live_drive, ", "")
    assert api(path + "/merge-settings", {"merge_deploys": True})["merge_deploys"] is True
    bare = turn("PLN", "Add tax, as a sprint.\n" + opening({**SPRINT, "options": {"merge": True}}))
    assert not {"grants", "suggested", "options"} & set(bare["launch"]) and bare["launch"]["notes"] == [WAITS], bare["launch"]
    # YOLO is the person's call in the same way: offered, it arrives off; in their words, on.
    offered = turn("PLN", "Add tax, reviewed.\n" + opening({**SPRINT, "options": {"yolo": True}}))
    assert "grants" not in offered["launch"] and offered["launch"]["suggested"] == ["yolo"], offered["launch"]
    assert "Options: repair. Grants, in the person's words only: yolo." in prompts()[-1]["prompt"].replace("live_drive, ", "")
    asked = turn("PLN", "Add tax, reviewed. Just deliver it, yolo.\n" + unseen(
        {**SPRINT, "options": {"yolo": {"said": "just deliver it, YOLO"}}}))
    assert asked["launch"]["grants"] == {"yolo": "just deliver it, YOLO"}, asked["launch"]
    quickly = turn("DEV", "Fix it, yolo.\n" + unseen(
        {"kind": "quick-fix", "request": "Add tax to the total.", "options": {"yolo": {"said": "yolo"}}}))
    assert "grants" not in quickly["launch"] and quickly["launch"]["notes"] == ["“yolo” does not apply to a quick fix."], quickly["launch"]
    forged = turn("PLN", "Add tax, as a sprint.\n" + unseen(
        {**SPRINT, "options": {"yolo": {"said": "yolo whatever REV approves"}}}))
    assert "grants" not in forged["launch"] and forged["launch"]["suggested"] == ["yolo"], forged["launch"]
    # A role's own earlier reply is not the person's text either.
    echoed = turn("PLN", "LAUNCH_FORM say64 " + base64.b64encode(b"yolo whatever REV approves").decode(),
                  cid=forged["conversation_id"])
    assert echoed["answer"] == "yolo whatever REV approves"
    relayed = turn("PLN", unseen({**SPRINT, "options": {"yolo": {"said": "yolo whatever REV approves"}}}),
                   cid=forged["conversation_id"])
    assert "grants" not in relayed["launch"], relayed["launch"]
    ahead = turn("PLN", "Add tax as a sprint. Merge it when its checks pass.\n" + unseen(
        {**SPRINT, "options": {"merge": {"said": "merge it when its checks pass"}}}))
    assert "grants" not in ahead["launch"] and ahead["launch"]["notes"] == [WAITS], ahead["launch"]
    assert sql("SELECT count(*) FROM merge_grants") == "0"
    api(path + "/merge-settings", {"merge_deploys": False})
    sql(f"DELETE FROM github_projects WHERE project_id='{pid}'")
    print("✓ Merging is on for a sprint; where it deploys it waits for a click. For YOLO only the person's own words count", flush=True)

    # ---- What each role is told to start. None is refused by the host.
    pln = turn("PLN", "Plan the tax work.\n" + opening({**SPRINT, "presets": {"PLN": "big"}}),
               selection={"workload": "big"})
    assert pln["provider"] == "claude" and pln["launch"]["kind"] == "sprint", pln
    line = next(l for l in prompts()[-1]["prompt"].splitlines() if l.startswith(NOW))
    assert line.startswith(NOW + "mini-sprint, sprint. Options: repair."), line
    said = prompts()[-1]["prompt"]
    assert said.count(PLANS) == 1 and GUIDE not in said
    nearest = turn("PLN", "LAUNCH_FORM say Fix it now.\n" + opening({"kind": "quick-fix", "request": "Fix it."}))
    assert nearest["launch"]["kind"] == "quick-fix" and "notes" not in nearest["launch"], nearest
    # REV judges work: it is told nothing about starting any.
    turn("REV", "Is the total right?\nLAUNCH_FORM say It is.")
    assert "Starting work. " not in prompts()[-1]["prompt"] and NOW not in prompts()[-1]["prompt"]
    pln = turn("PLN", opening({"kind": "sprint", "feature": 1}))
    assert pln["launch"]["feature"] == {"id": totals, "number": 1, "title": "Line totals"} and pln["launch"]["request"] == ""
    adm = turn("ADM", opening({"kind": "quick-fix", "request": "Repair the check."}))
    assert adm["launch"]["kind"] == "quick-fix" and "feature" not in adm["launch"], adm
    # A Solo project has no sprint.
    lone = turn("PLN", opening(SPRINT), project_id=solo)
    assert "launch" not in lone and lone["answer"].startswith(
        "Launch form not opened: sprints need a Team project. A mini-sprint works here.\n\n> "), lone["answer"]
    assert NOW + "mini-sprint." in prompts()[-1]["prompt"]
    alone = turn("ADM", opening({"kind": "quick-fix", "request": "Repair the check."}), project_id=solo)
    assert alone["launch"]["kind"] == "quick-fix", alone
    assert NOW + "quick-fix." in prompts()[-1]["prompt"]
    print("✓ Each role is told its own kinds; Solo has no sprint", flush=True)

    # ---- A form from a turn nobody watched waits in Check in until the person looks.
    sql("UPDATE launch_proposals SET seen_at=now()")
    before = api("state")["questions"]
    build = finished(api(path + "/runs", {"kind": "build", "role": "DEV", "prompt":
        "Fix addition.\n" + opening({"kind": "quick-fix", "request": "Correct the header too."})}), expect="verified", timeout=60)
    assert build["launch"]["kind"] == "quick-fix" and build["launch"]["seen"] is False, build
    waiting, = api("check-in")["launches"]
    assert waiting["run_id"] == build["id"] and waiting["role"] == "DEV"
    assert waiting["proposal"]["request"] == "Correct the header too." and api("state")["questions"] == before + 1
    api("runs/" + build["id"] + "/launch-seen", {}, remote=h.USER)
    assert api("check-in")["launches"], "another person cannot clear it"
    api("runs/" + build["id"] + "/launch-seen", {})
    assert "launches" not in api("check-in") and api("state")["questions"] == before
    assert chat(build["conversation_id"])[0]["launch"]["seen"] is True
    print("✓ A Build can open a form too; it waits in Check in until the person has looked", flush=True)

    # ---- Not a proposal: the format quoted back, a broken block, a question first.
    proposals = int(sql("SELECT count(*) FROM launch_proposals"))
    quoted = turn("DEV", "LAUNCH_FORM echo")
    assert "```subfloor-launch" in quoted["answer"] and "not opened" not in quoted["answer"], quoted["answer"]
    broken = turn("DEV", "LAUNCH_FORM say Hm.\nLAUNCH_FORM raw {\"kind\":")
    assert broken["answer"].startswith("Hm.\n") and '{"kind":' in broken["answer"], broken["answer"]
    assert broken["answer"].endswith("\n\nNothing started: use one JSON object with kind and request."), broken["answer"]
    vague = turn("DEV", opening({"kind": "epic", "request": "Everything."}))
    assert vague["answer"] == "Launch form not opened: choose quick-fix, mini-sprint or sprint.\n\n> Everything."
    asking = turn("DEV", opening({"kind": "quick-fix", "request": "Fix it."}) + "\nLAUNCH_FORM ask Which total?")
    assert asking["asked"] == {"count": 1, "open": 1} and asking["launch"]["request"] == "Fix it.", asking
    two = turn("DEV", opening({"kind": "quick-fix", "request": "First."}) + "\n"
               + opening({"kind": "quick-fix", "request": "Second."}))
    assert two["launch"]["request"] == "First." and two["answer"] == "One start a turn. Took the first."
    assert int(sql("SELECT count(*) FROM launch_proposals")) == proposals + 2
    print("✓ A quoted example, a broken block and an unknown kind open nothing; a question beside a form holds neither", flush=True)

    # ---- The person's launch names the proposal: it starts work once.
    assert count("kind<>'ask'") == 1
    assert "launch form" in start(two, kind="ask", status=400)["error"]
    assert "replaced" in start(two, status=409, proposal=str(uuid.uuid4()))["error"]
    # Entries the person records, replaces and retires while the form is open leave it as it is: it starts.
    rounding = api(path + "/decisions", {"body": "Totals round half up."})
    api(path + "/decisions", {"body": "Totals round half even.", "supersedes": rounding["id"]})
    api(f"entries/{api(path + '/decisions', {'body': 'Invoices show the tax line.'})['id']}/retire", {"revision": 1})
    built = start(two)
    row = next(r for r in chat(two["conversation_id"]) if r["id"] == two["id"])
    launched = row["launch"]["launched"]
    assert launched["id"] == built["id"] and launched["conversation_id"] == two["conversation_id"] and launched["kind"] == "build"
    h.wait_for(built, "verified", timeout=60)
    # The Build ran in the chat that discussed it and read that discussion.
    after = next(r for r in chat(two["conversation_id"]) if r["id"] == built["id"])
    assert after["prompt"] == "Correct the invoice total." and after["context_stats"]["turns"] == 1, after["context_stats"]
    assert "already started" in start(two, status=409)["error"]
    assert count("kind<>'ask'") == 2
    print("✓ A confirmed proposal starts one Build in the chat that discussed it; a second start is refused", flush=True)

    # ---- A mini-sprint has no form: it starts on the person's own go of this turn.
    mini = {"kind": "mini-sprint", "request": "Correct the invoice total.", "criteria": "Two and three total five."}
    runs = count("kind<>'ask'")
    talk = turn("PLN", "Correct the total. Let's go through it first.\n" + unseen(mini))
    not_yet = "Mini-sprint not started: say in your next message that it should start, and it does."
    assert "launch" not in talk and not_yet + "\n\n> " in talk["answer"], talk["answer"]
    # Not a word nobody typed, a quoted line, an earlier message or what a role said.
    for prompt, go in (("Looks fine.", "go ahead"), ("Looks fine.\n> go ahead", "go ahead"), ("Hm.", "Let's go")):
        held = turn("PLN", prompt + "\n" + unseen({**mini, "go": go}), cid=talk["conversation_id"])
        assert "launch" not in held and not_yet in held["answer"], (prompt, held["answer"])
    stopped = turn("PLN", "Go ahead.\n" + unseen({**mini, "go": "Go ahead"}) + "\nLAUNCH_FORM ask Which total?",
                   cid=talk["conversation_id"])
    assert stopped["asked"] == {"count": 1, "open": 1}
    assert "Mini-sprint not started: answer the question first." in stopped["answer"], stopped["answer"]
    assert "launch" not in stopped and count("kind<>'ask'") == runs, stopped
    # A model that fits nothing is said, instead of another one starting.
    wrong = turn("PLN", "Go ahead, DEV on huge.\n" + unseen({**mini, "go": "Go ahead", "seats": {"DEV": "huge"}}))
    assert "Mini-sprint not started: DEV: no model you can use now matches “huge”." in wrong["answer"], wrong["answer"]
    assert count("kind<>'ask'") == runs
    print("✓ A mini-sprint never starts without the person's own words of that turn, or on a model it did not find", flush=True)

    # What PLN passes on to DEV is not the person's go, as an update or as an
    # answer, typed or picked. The same words from the person are.
    steered = "Long running: fix addition."
    question = "Long running: ask how the report opens."
    # Its words are nowhere in the person's own message.
    (h.fixture_home / "asks.json").write_text(json.dumps({question: {"dev": True, "steps": [{"questions": [
        {"question": "How should the report open?", "options": [{"label": "Summary first"}, {"label": "Go ahead, finish now"}]}]}]}}))
    def quick(ask, go):
        run = api(path + "/runs", {"kind": "build", "role": "DEV", "request_id": str(uuid.uuid4()),
                                   "prompt": ask + "\n" + unseen({**mini, "go": go})})
        until = time.monotonic() + 20
        asks = f" AND EXISTS(SELECT FROM waiting_questions WHERE run_id='{run['id']}')" if ask == question else ""
        while sql(f"SELECT count(*) FROM runs WHERE input_open AND id='{run['id']}'{asks}") != "1":
            assert time.monotonic() < until, "the turn never listened"
            time.sleep(.05)
        return run

    def passes_on(run, text, answers=None):
        number = sql(f"SELECT number FROM work_labels WHERE run_id='{run['id']}'")
        return turn("PLN", "MANAGE_DIRECTIVE " + json.dumps([{"do": "tell", "sprint": int(number), "text": text, **({"question": answers} if answers else {})}]),
                    selection={"provider": "claude", "model": "sonnet", "workload": "medium"})["answer"]

    for ask, text in ((steered, "Go ahead, finish now"), (question, "Go ahead and finish now"), (question, "Go ahead, finish now")):
        run = quick(ask, text)
        asked = ask == question and "Q" + sql(f"SELECT number FROM waiting_questions WHERE run_id='{run['id']}'")
        passed = passes_on(run, text, asked)
        assert (": DEV has your answer." if asked else ": DEV gets it in the turn") in passed, passed
        held = finished(run, expect="verified", timeout=60)
        assert "launch" not in held and not_yet in held["answer"], (text, held["answer"])
    assert sql("SELECT count(*) FROM run_inputs WHERE passed_on") == "1"
    assert sql("SELECT count(*) FROM question_answers WHERE passed_on AND place='live'") == "2"
    assert sql("SELECT count(*) FROM questions WHERE status='answered' AND choice=1") == "1"
    # Without a question named it is a message like any other, however many are open.
    (h.fixture_home / "asks.json").write_text(json.dumps({question: {"dev": True, "steps": [{"questions": [
        {"question": q, "options": [{"label": "Yes"}, {"label": "No"}]} for q in ("Wide?", "Long?")][:n]} for n in (1, 2)]}}))
    run = quick(question, "Go ahead")
    until = time.monotonic() + 20
    while sql(f"SELECT count(*) FROM waiting_questions WHERE run_id='{run['id']}'") != "3":
        assert time.monotonic() < until, "it never asked all"
        time.sleep(.05)
    assert passes_on(run, "Yes", "Q99999").endswith("Nothing changed. That is not an open question there.")
    assert ": DEV gets it in the turn" in passes_on(run, "Use the metric system and finish now")
    held = finished(run, expect="verified", timeout=60)
    assert sql(f"SELECT count(*) FROM waiting_questions WHERE run_id='{run['id']}'") == "3" and "launch" not in held
    assert sql(f"SELECT passed_on FROM run_inputs WHERE run_id='{run['id']}'") == "t"
    sql(f"DELETE FROM questions WHERE run_id='{run['id']}'")
    run = quick(steered, "Go ahead, finish now")
    api("runs/" + run["id"] + "/steer", {"id": str(uuid.uuid4()), "body": "Go ahead, finish now"})
    own = finished(run, expect="verified", timeout=60)
    assert own["launch"]["said"] == "Go ahead, finish now", own["launch"]
    api("runs/" + own["launch"]["launched"]["id"] + "/cancel", {})
    # Nor do the host's words for a message without any.
    run = quick(steered, "Long running")
    sql(f"UPDATE runs SET unspoken=true WHERE id='{run['id']}'")
    api("runs/" + run["id"] + "/steer", {"id": str(uuid.uuid4()), "body": "finish now"})
    assert "launch" not in finished(run, expect="verified", timeout=60)
    run = quick(steered, "See the attached files")
    shot = attach.put(h, path + "/files?name=note.txt", b"A note.")
    api("runs/" + run["id"] + "/steer", {"id": str(uuid.uuid4()), "body": "", "files": [shot["id"]]})
    api("runs/" + run["id"] + "/steer", {"id": str(uuid.uuid4()), "body": "finish now"})
    held = finished(run, expect="verified", timeout=60)
    assert "launch" not in held and sql(f"SELECT bool_or(unspoken) FROM run_inputs WHERE run_id='{run['id']}'") == "t", held["answer"]
    print("✓ A go that PLN passed on to DEV starts nothing; the person's own does", flush=True)

    # A separate turn saved two specs on one feature. The feature header
    # isn't a build target, even when the quick fix passes its check.
    def save(title):
        doc = api(path + "/docs", dict(kind="spec", title=title, feature_id=tax, body=title))
        sql(f"""INSERT INTO run_record_writes(run_id,project_id,role,kind,item_id,action,title)
                VALUES ('{talk['id']}','{pid}','PLN','document','{doc["id"]}','saved','{title}')""")
        return int(sql(f"SELECT number FROM document_numbers WHERE document_id='{doc['id']}'"))

    def notices():
        return sql(f"""SELECT count(*),count(*) FILTER (WHERE NOT built) FROM unseen_results
                       WHERE run_id='{talk['id']}' AND kind='spec'""")

    first = save("Invoice total")
    assert sql(f"SELECT cardinality(launch_specs('{pid}','{tax}','Totals',NULL,'{talk['id']}',false))") == "1"
    second = save("Subtotal")
    for scope in ("Totals", f"Build Spec #{first} and Spec #{second}", f"Compare with Spec #{first}"):
        assert sql(f"SELECT launch_specs('{pid}','{tax}','{scope}',NULL,'{talk['id']}',false)") == "{}"
    fix = api(path + "/runs", dict(kind="build", role="DEV", feature_id=tax, prompt="Fix the heading."))
    h.wait_for(fix, "verified", timeout=60)
    assert notices() == "2|2"

    # PLN's: DEV, REV, then PLN concludes and saves the spec and the docs. No card.
    started = turn("PLN", "Yes, start it, with REV on sonnet.\n" + unseen(
        {**mini, "go": "yes, start it", "spec": first, "feature": 1, "seats": {"REV": "sonnet"}}))
    assert started["answer"] == "The mini-sprint has started.", started["answer"]
    shown = started["launch"]
    assert shown["said"] == "yes, start it" and "feature" not in shown, shown
    assert shown["launched"]["label"] == "Mini-sprint" and shown["launched"]["number"], shown
    assert [s["role"] for s in shown["launched"]["seats"]] == ["DEV", "REV", "PLN"], shown
    assert shown["launched"]["seats"][1]["provider"] == "claude", shown
    done = h.wait_for(shown["launched"], "verified", timeout=90)
    assert notices() == "2|1"
    assert sql(f"""SELECT n.number FROM unseen_results u JOIN document_numbers n ON n.document_id=u.source_id
                   WHERE u.run_id='{talk['id']}' AND NOT u.built""") == str(second)
    assert done["conversation_id"] != started["conversation_id"] and done["feature_id"] is None, done
    assert done["prompt"] == "Correct the invoice total.\n\nAcceptance criteria\nTwo and three total five."
    delivery = done["delivery"]
    assert len(delivery["rounds"]) == 1 and delivery["stage"] == "concluded" and delivery["agreed"] is True, delivery
    assert not delivery.get("plan") and delivery["conclusion"]["summary"], delivery
    records = sql(f"""SELECT string_agg(d.kind||':'||d.body,'|' ORDER BY d.kind DESC) FROM delivery_documents r
        JOIN documents d ON d.id IN (r.spec_id,r.doc_id) WHERE r.run_id='{done['id']}'""")
    assert records.startswith("spec:Correct the invoice total.") and "|doc:" in records, records
    assert "already started" in start(started, status=409, role="DEV", conversation_id=None)["error"]

    # All named developers and reviewers stay with their own chats. The
    # coordinator's result link reaches the separate mini checkout instead.
    api("server/turns", {"turns": 6})
    busy = []
    for role, lane in (("DEV", 1), ("DEV", 2), ("REV", 1)):
        occupied = api(path + "/runs", {"role": role, "lane": lane, "kind": "ask",
                                         "prompt": "Long running separate chat"})
        h.await_input(occupied)
        busy.append(occupied)
    original = api("state?project=" + pid)
    keep = {r["id"] for r in busy}
    histories = [a for a in original["agent_history"] if a["role"] in ("DEV", "REV")]
    inside = turn("PLN", "Go ahead. Use the usual models, including fixes.\n" + unseen(
        {**mini, "go": "Go ahead", "request": f"Build Spec #{second}. Correct the total. REV_REPAIR REV_SLOW HOLD:minicheck",
         "options": {"repair": True}}))
    linked = inside["launch"]["launched"]

    def observe(step):
        timeout = time.monotonic() + 30
        while time.monotonic() < timeout:
            if sql(f"SELECT count(*) FROM runs WHERE parent_run='{linked['id']}' AND step='{step}' AND subagent_live") == "1":
                break
            time.sleep(.08)
        else:
            raise AssertionError((step, sql(f"SELECT status,progress FROM runs WHERE id='{linked['id']}'")))
        now = api("state?conversation=" + inside["conversation_id"])
        assert [a for a in now["agent_history"] if a["role"] in ("DEV", "REV")] == histories
        names = [a for a in now["agent_work"] if a["role"] in ("DEV","REV")]
        assert {a["work"]["id"] for a in names} == keep and all(not a["queued"] for a in names), names
        assert next(c for c in now["conversations"] if c["id"] == inside["conversation_id"])["subagents"] == 1
        assert next(c for c in now["mini_sprints"] if c["id"] == linked["id"])["subagents"] == 1
        assert all(c["id"] != linked["conversation_id"] for c in now["conversations"])
        assert chat(linked["conversation_id"])[-1]["subagents"] == 1

    observe("develop")
    assert notices() == "2|1"
    sql(f"""INSERT INTO run_record_writes(run_id,project_id,role,kind,item_id,action,title)
            SELECT '{talk['id']}','{pid}','PLN','document',document_id,'revised','More rules'
            FROM document_numbers WHERE project_id='{pid}' AND number={second}""")
    for home in (h.fixture_home, Path(h.env["CLAUDE_CONFIG_DIR"])):
        (home / "holds").mkdir(exist_ok=True)
        (home / "holds" / "minicheck").touch()
    observe("review")
    done = h.wait_for(linked, "verified", timeout=70)
    assert notices() == "3|1"
    assert sql(f"""SELECT w.action FROM unseen_results u JOIN run_record_writes w ON w.id=u.receipt
                   WHERE u.run_id='{talk['id']}' AND NOT u.built""") == "revised"
    print("✓ Only the proposed or numbered spec clears on verification; later saves and unread receipts stay", flush=True)
    assert not done.get("subagents") and done["delivery"]["stage"] == "concluded"
    assert [r["verdict"] for r in done["delivery"]["rounds"]] == ["changes_requested", "approved"]
    assert "test_add.py" in done["diff"]
    steps = sql(f"""SELECT step,coalesce(lane,0),subagent_live FROM runs
        WHERE parent_run='{linked["id"]}' ORDER BY created_at,id""").splitlines()
    assert "conclude|1|f" in steps and "repair|0|f" in steps and steps.count("check|0|f") >= 2, steps
    assert all(s.endswith("|0|f") for s in steps if not s.startswith("conclude|")), steps
    for run in busy:
        api("runs/" + run["id"] + "/cancel", {})
        h.wait_for(run, "cancelled")
    api("server/turns", {"turns": None})
    print("✓ Busy DEV and REV seats and histories stayed put through the mini's build, check, independent review and repair. PLN concluded.", flush=True)

    # A read-only assignment can exhaust shared capacity. A mini started
    # directly by a numbered DEV then queues without occupying that DEV.
    from helpers import Workers
    h.stop()
    h.env["SF_MAX_SUBAGENTS"] = "1"
    h.launch()
    workers = Workers(h)
    held = workers.batch(project, "alongside", 1, role="PLN")
    workers.check(held, 1, 1, "alongside", 1)
    polish = turn("DEV", "Tidy the header. Go.\n" + unseen({"kind": "mini-sprint", "request": "Correct the header.", "go": "Go."}))
    assert [s["role"] for s in polish["launch"]["launched"]["seats"]] == ["DEV", "REV"], polish["launch"]
    waiting = polish["launch"]["launched"]["id"]
    until = time.monotonic() + 15
    while time.monotonic() < until:
        rows = sql(f"""SELECT a.state,coalesce(a.lane,0),b.running,b.outstanding
            FROM work_activity a JOIN subagent_activity b ON a.run_id=b.work_id
            WHERE a.run_id='{waiting}' AND a.stage='develop'""")
        if rows:
            break
        time.sleep(.1)
    assert rows == "queued|0|0|1", rows
    state = api("state?conversation=" + polish["conversation_id"])
    assert not next(m for m in state["mini_sprints"] if m["id"] == waiting).get("subagents")
    assert not any(a["queued"] or a.get("work") for a in state["agent_work"] if a["role"] == "DEV")
    workers.release("alongside0")
    h.wait_for(held, "complete")
    # DEV's: DEV and REV, no planner, no spec, no docs.
    docs = sql("SELECT count(*) FROM documents")
    done = h.wait_for(polish["launch"]["launched"], "verified", timeout=90)
    assert done["delivery"]["stage"] == "approved" and not done["delivery"].get("planner"), done["delivery"]
    assert done["delivery"]["agreed"] is True and sql("SELECT count(*) FROM documents") == docs
    print("✓ PLN's mini-sprint runs through review, spec and docs; DEV's ends with REV. Neither has a card", flush=True)

    # Merging is on for it, unless they keep it or merging deploys here.
    sql(f"INSERT INTO github_projects(project_id,revision,repository,ci,required) "
        f"VALUES('{pid}',2,'example/calculator','off','[]')")
    def grants(prompt, **block):
        row = turn("DEV", prompt + " Go.\n" + unseen({"kind": "mini-sprint", "request": "Correct it.", "go": "Go", **block}))
        run = row["launch"]["launched"]["id"]
        found = sql(f"SELECT count(*) FROM merge_grants WHERE sprint_run_id='{run}' AND via='launch'")
        api("runs/" + run + "/cancel", {})
        return found
    # Nobody said whether merging deploys: starting the work allows its merge,
    # as after "no". "Yes" leaves it to a click, also for work that runs.
    def waits(prompt="Fix it.", **block):
        row = turn("DEV", prompt + " Go.\n" + unseen({"kind": "mini-sprint", "request": "Correct it. REV_WAIT", "go": "Go", **block}))
        return row["launch"]["launched"]["id"]
    def allowed(run):
        return api("runs/" + run + "/merges")["allowed"]
    def stop_held(run):
        """Cancel work its REV_WAIT review still holds; when it ended by itself, say how."""
        try:
            api("runs/" + run + "/cancel", {})
        except AssertionError as error:
            raise AssertionError(f"{error}\nThe held mini-sprint ended by itself:\n" + sql(
                f"""SELECT jsonb_pretty(jsonb_agg(to_jsonb(r)-ARRAY['prompt','diff'] ORDER BY r.created_at))
                    FROM runs r WHERE '{run}' IN (r.id::text,r.parent_run::text)""") +
                "\nThe database's log:\n" + (h.state / "postgres.log").read_text(errors="replace")[-6000:]) from None
    for deploys in (True, False):
        sql(f"UPDATE projects SET merge_deploys=NULL WHERE id='{pid}'")
        asks, kept, said = waits(), waits("I merge myself.", options={"merge": False}), waits("Do merge it.", options={"merge": {"said": "merge it"}})
        assert [allowed(r) for r in (asks, kept, said)] == [True, False, True]
        api(path + "/merge-settings", {"merge_deploys": deploys}, remote=h.USER, status=403)
        api(path + "/merge-settings", {"merge_deploys": deploys})
        assert [allowed(r) for r in (asks, kept, said)] == [not deploys, False, not deploys], deploys
        for run in (asks, kept, said):
            stop_held(run)
    # Running work looks at its project twice a second. It must not end over an
    # answer saved at that moment: the trigger holds the save open, longer than
    # one such look.
    sql(f"UPDATE projects SET merge_deploys=NULL WHERE id='{pid}'")
    held = waits()
    until = time.monotonic() + 30
    while sql(f"SELECT count(*) FROM runs WHERE parent_run='{held}' AND step='review' AND status='running'") != "1":
        assert time.monotonic() < until, sql(f"SELECT status,progress FROM runs WHERE '{held}' IN (id::text,parent_run::text)")
        time.sleep(.1)
    sql("""CREATE FUNCTION slow_answer() RETURNS trigger LANGUAGE plpgsql AS
           $$ BEGIN PERFORM pg_sleep(.7); RETURN NULL; END $$;
           CREATE TRIGGER slow_answer AFTER UPDATE OF merge_deploys ON projects FOR EACH ROW EXECUTE FUNCTION slow_answer()""")
    api(path + "/merge-settings", {"merge_deploys": False})
    sql("DROP TRIGGER slow_answer ON projects; DROP FUNCTION slow_answer()")
    time.sleep(2)
    assert allowed(held)
    stop_held(held)
    print("✓ Work that runs while an admin answers goes on", flush=True)
    # Null leaves it to the project. A page from before alpha.15 sends nothing
    # for an unticked box: that never merges.
    def sprint(**merge):
        run = api(path + "/runs", {"kind": "build", "role": "DEV", "request_id": str(uuid.uuid4()), "prompt": "Correct it. REV_WAIT",
                                   "reviewer": {"workload": "medium"}, "planner": {"workload": "medium"}, "repairs": 1, **merge})["id"]
        found = allowed(run)
        stop_held(run)
        return found
    assert [sprint(), sprint(merge_approved=None), sprint(merge_approved=False), sprint(merge_approved=True)] == [False, True, False, True]
    sql(f"UPDATE projects SET merge_deploys=NULL WHERE id='{pid}'")
    assert [sprint(), sprint(merge_approved=None), sprint(merge_approved=False), sprint(merge_approved=True)] == [False, True, False, True]
    api(path + "/merge-settings", {"merge_deploys": False})
    print("✓ Until an admin says whether merging deploys, starting work allows its merge, unless the person keeps it", flush=True)

    assert grants("Fix it.") == "1"
    assert grants("Fix it, I merge myself.", options={"merge": False}) == "0"
    api(path + "/merge-settings", {"merge_deploys": True})
    assert grants("Fix it.") == "0" and grants("Fix it.", options={"merge": True}) == "0"
    assert grants("Fix it and merge it.", options={"merge": {"said": "merge it"}}) == "0"
    api(path + "/merge-settings", {"merge_deploys": False})
    refused = start(two, kind="build", status=400, proposal=None, merge_approved=True)
    assert "sprint or mini-sprint" in refused["error"], refused
    sql(f"DELETE FROM merge_grants WHERE project_id='{pid}'; DELETE FROM github_projects WHERE project_id='{pid}'")
    print("✓ Starting a mini-sprint allows its merges; a kept one, and a project that deploys on merge, do not", flush=True)

    # ---- PLN's sprint keeps its form.
    plan = turn("PLN", opening({**SPRINT, "units": 3, "feature": 1}), selection={"workload": "big"})
    assert plan["launch"]["units"] == 3
    scope = dict(title="Line totals", summary="", criteria="Two and three total five.", specs={}, blockers={})
    launch = dict(kind="sprint", role="DEV", request_id=str(uuid.uuid4()), proposal=plan["id"],
                  feature_id=totals, expected_scope=scope, prompt="Add tax to the total.")
    doc = api(path + "/docs", dict(kind="spec", title="Tax", feature_id=totals, body="Show the tax."))
    assert "Linked scope changed" in api(path + "/runs", launch, status=409)["error"]
    scope["specs"][doc["id"]] = doc["revision"]
    api(path + "/flags", dict(title="An unrelated concern", body=""))
    whole = api(path + "/runs", {**launch,
                                 "prompt": "Add tax to the total.\n\nAcceptance criteria\nTotals include tax.",
                                 "reviewer": {"workload": "big"}, "planner": {"workload": "big"}, "max_units": 3, "repairs": 1})
    assert whole["conversation_id"] != plan["conversation_id"]
    row = next(r for r in chat(plan["conversation_id"]) if r["id"] == plan["id"])
    assert row["launch"]["launched"]["id"] == whole["id"] and row["launch"]["launched"]["kind"] == "sprint"
    done = h.wait_for(whole, "verified", timeout=120)
    assert done["delivery"]["stage"] == "concluded" and done["delivery"]["max_units"] == 3, done["delivery"]
    print("✓ PLN's sprint, started from its form, runs through review to the end", flush=True)

    # The same two active specs belong to the sprint whether the proposing
    # turn saved both or just the second, and even if the scope cites them.
    def feature_sprint(prompt, separate=False, remaining=""):
        earlier = turn("PLN", "LAUNCH_FORM say First revision.") if separate else None
        proposal = turn("PLN", opening({**SPRINT, "feature": 3, "request": prompt}),
                        cid=earlier["conversation_id"] if earlier else None)
        writers = [(earlier or proposal)["id"], proposal["id"]]
        for writer, number in zip(writers, (first, second)):
            sql(f"""INSERT INTO run_record_writes(run_id,project_id,role,kind,item_id,action,title)
                    SELECT '{writer}','{pid}','PLN','document',document_id,'revised','Tax rules'
                    FROM document_numbers WHERE project_id='{pid}' AND number={number}""")
        receipts = f"""FROM unseen_results u JOIN document_numbers n ON n.document_id=u.source_id
                       WHERE u.run_id IN ('{writers[0]}','{writers[1]}') AND u.kind='spec'"""
        assert sql("SELECT count(*) " + receipts + " AND NOT u.built") == "2"
        sprint = start(proposal, kind="sprint", role="DEV", conversation_id=None, feature_id=tax, prompt=prompt)
        h.wait_for(sprint, "verified", timeout=60)
        assert sql("SELECT count(*) " + receipts) == "2"
        assert sql("SELECT n.number " + receipts + " AND NOT u.built") == remaining, prompt

    feature_sprint("Show tax.")
    feature_sprint("Show tax.", separate=True)
    feature_sprint(f"Show tax as described in Spec #{first} and Spec #{second}.")
    feature_sprint(f"Build Spec #{first}.", remaining=str(second))
    print("✓ Whole-feature sprints clear both saves, but a numbered heading narrows the sprint to one", flush=True)

    # PLN revises the first spec and launches the mini in the very same reply.
    # The second spec is still waiting, even when cited for its rounding rule.
    requests = (f"Correct the invoice total as described in Spec #{first}.",
                f"Build Spec #{first}. Keep the rounding of Spec #{second}.")
    for revision, request in enumerate(requests, 1):
        reply = turn("PLN", f"Go ahead. RECORDS_LAUNCH spec={first} revision={revision}\n" +
                     unseen({**mini, "go": "Go ahead", "request": request}),
                     selection={"provider": "codex", "workload": "medium"})
        h.wait_for(reply["launch"]["launched"], "verified", timeout=90)
        assert sql(f"SELECT built FROM unseen_results WHERE run_id='{reply['id']}' AND kind='spec'") == "t", request
        assert sql(f"""SELECT count(*) FROM unseen_results u JOIN document_numbers n ON n.document_id=u.source_id
                       WHERE n.project_id='{pid}' AND n.number={second} AND u.kind='spec' AND NOT u.built""") == "1"
    print("✓ Mini-sprints keep the saving turn's link despite prose references to the same or another spec", flush=True)
