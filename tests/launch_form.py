"""A role starts work with sc launch: integration.py --launch-form.

The fake harnesses run the command on LAUNCH_FORM markers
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
FORM = "The launch form is ready, filled in. It starts from there."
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
        """A launch whose words are nowhere in the person's message."""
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

    # ---- DEV proposes a quick fix: the values stay on the turn.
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
    print("✓ DEV opens a quick fix: values saved, nothing launched", flush=True)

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

    # ---- What does not fit is refused in the turn, so nothing is corrected silently.
    def refused(role, proposal, why, before="", **extra):
        row = turn(role, before + "\n" + opening(proposal), **extra)
        assert "launch" not in row and why in row["answer"], (proposal, row["answer"])
        return row

    plan = turn("PLN", opening({"kind": "sprint", "request": "Add tax."}))
    for wrong, why in (
        ({"feature": 99}, "No feature #99 here."), ({"feature": "#2"}, "Feature #2 is shipped."),
        ({"presets": {"ADM": "big"}}, "A sprint has no ADM seat."),
        ({"presets": {"REV": "huge"}}, "REV: no model you can use now matches “huge”."),
        ({"seats": {"DEV": "codex custom-model high"}}, "DEV: no model you can use now matches “codex custom-model high”."),
        ({"units": 40}, "A sprint has 1 to 10 DEV units."),
        ({"options": {"live_drive": True}}, "Live drive is not set up on this dev target."),
        ({"options": {"merge": True}}, "GitHub is not connected, so nothing merges.")):
        refused("PLN", {**SPRINT, **wrong}, "Launch form not opened: " + why, cid=plan["conversation_id"])
    refused("PLN", {**SPRINT, "options": {"turbo": True}}, "Nothing was done. See sc launch help.", cid=plan["conversation_id"])
    kept = turn("PLN", opening({**SPRINT, "presets": {"dev": "Quick fix"}, "units": 4, "options": {"repair": False}}),
                cid=plan["conversation_id"])
    assert kept["answer"] == FORM, kept["answer"]
    values = kept["launch"]
    assert values["presets"] == {"DEV": "quick"} and values["units"] == 4 and values["options"] == {"repair": False}, values
    # The later proposal replaced the earlier, unanswered one.
    first, *_, last = chat(plan["conversation_id"])
    assert first["launch"]["replaced"] is True and last["launch"]["replaced"] is False
    assert "replaced" in start(first, status=409, role="DEV", conversation_id=None)["error"]
    print("✓ Unknown feature, seat, preset, option and an oversized unit count are refused, each with its reason", flush=True)

    # ---- A model the person named reaches the form.
    named = turn("PLN", opening({**SPRINT, "seats": {"REV": "Claude sonnet", "PLN": "big"}}))
    assert named["launch"]["presets"] == {"PLN": "big"}, named["launch"]
    assert named["launch"]["models"]["REV"]["provider"] == "claude", named["launch"]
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
    assert "Options: repair, merge. Only when the person grants it: yolo." in prompts()[-1]["prompt"].replace("live_drive, ", "")
    assert api(path + "/merge-settings", {"merge_deploys": True})["merge_deploys"] is True
    refused("PLN", {**SPRINT, "options": {"merge": True}}, "Here the finished pull request waits for the person.")
    assert "Merges wait for the person here." in prompts()[-1]["prompt"]
    # YOLO is the person's call: PLN says that they gave it, or leaves it out.
    bare = turn("PLN", "Add tax, reviewed.\n" + opening(SPRINT))
    assert not {"grants", "options"} & set(bare["launch"]), bare["launch"]
    assert "Options: repair. Only when the person grants it: yolo." in prompts()[-1]["prompt"].replace("live_drive, ", "")
    asked = turn("PLN", "Add tax, reviewed. Just deliver it, yolo.\n" + unseen({**SPRINT, "options": {"yolo": True}}))
    assert asked["launch"]["grants"] == {"yolo": True}, asked["launch"]
    refused("DEV", {"kind": "quick-fix", "request": "Add tax to the total.", "options": {"yolo": True}},
            "--yolo does not apply to a quick fix.")
    assert sql("SELECT count(*) FROM merge_grants") == "0"
    api(path + "/merge-settings", {"merge_deploys": False})
    sql(f"DELETE FROM github_projects WHERE project_id='{pid}'")
    print("✓ Merging is on for a sprint; where it deploys it waits for a click. YOLO reaches the form as the person's grant", flush=True)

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
    refused("PLN", SPRINT, "Launch form not opened: Sprints need a Team project. A mini-sprint works here.", project_id=solo)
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

    # ---- Not a proposal: the command as words. One turn has one form, its last.
    proposals = int(sql("SELECT count(*) FROM launch_proposals"))
    words = 'sc launch quick-fix "Fix it."'
    quoted = turn("DEV", "LAUNCH_FORM say " + words)
    assert quoted["answer"] == words and "launch" not in quoted, quoted
    refused("DEV", {"kind": "epic", "request": "Everything."}, "“epic” is not quick-fix, mini-sprint or sprint.")
    asking = turn("DEV", opening({"kind": "quick-fix", "request": "Fix it."}) + "\nLAUNCH_FORM ask Which total?")
    assert asking["asked"] == {"count": 1, "open": 1} and asking["launch"]["request"] == "Fix it.", asking
    two = turn("DEV", opening({"kind": "quick-fix", "request": "First."}) + "\n"
               + opening({"kind": "quick-fix", "request": "Second."}))
    assert two["launch"]["request"] == "Second.", two
    assert int(sql("SELECT count(*) FROM launch_proposals")) == proposals + 2
    print("✓ A command in a message and an unknown kind open nothing; a question beside a form holds neither", flush=True)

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

    # ---- A mini-sprint has no form: it starts at once, in a turn the person began.
    mini = {"kind": "mini-sprint", "request": "Correct the invoice total.", "criteria": "Two and three total five."}
    runs = count("kind<>'ask'")
    talk = turn("PLN", "Correct the total. Let's go through it first.\nLAUNCH_FORM say sc launch mini-sprint")
    held = refused("PLN", mini, "Mini-sprint not started: your question to the person is still open.",
                   "Go ahead.\nLAUNCH_FORM ask Which total?", cid=talk["conversation_id"])
    assert held["asked"] == {"count": 1, "open": 1}, held
    # A model that fits nothing is said, instead of another one starting.
    refused("PLN", {**mini, "seats": {"DEV": "huge"}}, "Mini-sprint not started: DEV: no model you can use now matches “huge”.")
    refused("PLN", {**mini, "feature": 1}, "Mini-sprint not started: A mini-sprint has no Roadmap card.")
    # A role's message is not the person's go.
    message = sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
          VALUES ('{pid}','local','Asks for work','DEV') RETURNING id)
        INSERT INTO role_messages(thread_id,subject,hops,from_project,from_role,from_conversation,
          to_project,to_role,owner_login,kind,body,wake)
        SELECT gen_random_uuid(),'Work',1,'{pid}','DEV',id,'{pid}','ADM','local','request','Go ahead.
{unseen(mini)}',true FROM c RETURNING id""").splitlines()[0]
    until = time.monotonic() + 40
    while (woken := sql(f"SELECT status FROM runs WHERE role_message='{message}'")) in ("", "queued", "running"):
        assert time.monotonic() < until, woken
        time.sleep(.1)
    said = sql(f"SELECT answer FROM runs WHERE role_message='{message}'")
    assert "Mini-sprint not started: only in a turn the person's own message began. Ask them." in said, said
    assert count("kind<>'ask'") == runs
    print("✓ A mini-sprint starts only in the person's own turn, with no question open and on models it finds", flush=True)

    # What PLN passes on to DEV reaches it as an update or as an answer, typed
    # or picked, and is kept apart from the person's own words.
    steered = "Long running: fix addition."
    question = "Long running: ask how the report opens."
    (h.fixture_home / "asks.json").write_text(json.dumps({question: {"dev": True, "steps": [{"questions": [
        {"question": "How should the report open?", "options": [{"label": "Summary first"}, {"label": "Go ahead, finish now"}]}]}]}}))
    def quick(ask):
        run = api(path + "/runs", {"kind": "build", "role": "DEV", "request_id": str(uuid.uuid4()), "prompt": ask})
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
        run = quick(ask)
        asked = ask == question and "Q" + sql(f"SELECT number FROM waiting_questions WHERE run_id='{run['id']}'")
        passed = passes_on(run, text, asked)
        assert (": DEV has your answer." if asked else ": DEV gets it in the turn") in passed, passed
        finished(run, expect="verified", timeout=60)
    assert sql("SELECT count(*) FROM run_inputs WHERE passed_on") == "1"
    assert sql("SELECT count(*) FROM question_answers WHERE passed_on AND place='live'") == "2"
    assert sql("SELECT count(*) FROM questions WHERE status='answered' AND choice=1") == "1"
    # Without a question named it is a message like any other, however many are open.
    (h.fixture_home / "asks.json").write_text(json.dumps({question: {"dev": True, "steps": [{"questions": [
        {"question": q, "options": [{"label": "Yes"}, {"label": "No"}]} for q in ("Wide?", "Long?")][:n]} for n in (1, 2)]}}))
    run = quick(question)
    until = time.monotonic() + 20
    while sql(f"SELECT count(*) FROM waiting_questions WHERE run_id='{run['id']}'") != "3":
        assert time.monotonic() < until, "it never asked all"
        time.sleep(.05)
    unknown = passes_on(run, "Yes", "Q99999")
    assert "That is not an open question there." in unknown, unknown
    assert ": DEV gets it in the turn" in passes_on(run, "Use the metric system and finish now")
    finished(run, expect="verified", timeout=60)
    assert sql(f"SELECT count(*) FROM waiting_questions WHERE run_id='{run['id']}'") == "3"
    assert sql(f"SELECT passed_on FROM run_inputs WHERE run_id='{run['id']}'") == "t"
    sql(f"DELETE FROM questions WHERE run_id='{run['id']}'")
    print("✓ What PLN passes on reaches DEV in its turn, marked as passed on", flush=True)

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
    for scope in ("Totals", f"Build Spec #{first}", f"Compare with Spec #{first}"):
        assert sql(f"SELECT launch_specs('{pid}','{tax}','{scope}',NULL,'{talk['id']}',false)") == "{}"
    assert sql(f"SELECT cardinality(launch_specs('{pid}','{tax}','Totals',{first},'{talk['id']}',false))") == "1"
    fix = api(path + "/runs", dict(kind="build", role="DEV", feature_id=tax, prompt="Fix the heading."))
    h.wait_for(fix, "verified", timeout=60)
    assert notices() == "2|2"

    # PLN's: DEV, REV, then PLN concludes and saves the spec and the docs. No card.
    started = turn("PLN", "Yes, start it, with REV on sonnet.\n" + unseen(
        {**mini, "spec": first, "seats": {"REV": "sonnet"}}))
    assert started["answer"] == "The mini-sprint has started. The chat shows it with Cancel.", started["answer"]
    shown = started["launch"]
    assert "feature" not in shown, shown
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
        {**mini, "spec": second, "request": "Correct the total. REV_REPAIR REV_SLOW HOLD:minicheck",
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
    print("✓ Only the spec the launch names clears on verification; later saves and unread receipts stay", flush=True)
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
    polish = turn("DEV", "Tidy the header. Go.\n" + unseen({"kind": "mini-sprint", "request": "Correct the header."}))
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
        row = turn("DEV", prompt + " Go.\n" + unseen({"kind": "mini-sprint", "request": "Correct it.", **block}))
        run = row["launch"]["launched"]["id"]
        found = sql(f"SELECT count(*) FROM merge_grants WHERE sprint_run_id='{run}' AND via='launch'")
        api("runs/" + run + "/cancel", {})
        return found
    # Nobody said whether merging deploys: starting the work allows its merge,
    # as after "no". "Yes" leaves it to a click, also for work that runs.
    def waits(prompt="Fix it.", **block):
        row = turn("DEV", prompt + " Go.\n" + unseen({"kind": "mini-sprint", "request": "Correct it. REV_WAIT", **block}))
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
        asks, kept, said = waits(), waits("I merge myself.", options={"merge": False}), waits("Do merge it.", options={"merge": True})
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
    assert grants("Fix it.") == "0"
    refused("DEV", {"kind": "mini-sprint", "request": "Correct it.", "options": {"merge": True}},
            "Mini-sprint not started: Here the finished pull request waits for the person.", "Fix it and merge it.")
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
    def feature_sprint(prompt, separate=False, remaining="", **named):
        earlier = turn("PLN", "LAUNCH_FORM say First revision.") if separate else None
        proposal = turn("PLN", opening({**SPRINT, "feature": 3, "request": prompt, **named}),
                        cid=earlier["conversation_id"] if earlier else None)
        writers = [(earlier or proposal)["id"], proposal["id"]]
        for writer, number in zip(writers, (first, second)):
            sql(f"""INSERT INTO run_record_writes(run_id,project_id,role,kind,item_id,action,title)
                    SELECT '{writer}','{pid}','PLN','document',document_id,'revised','Tax rules'
                    FROM document_numbers WHERE project_id='{pid}' AND number={number}""")
        receipts = f"""FROM unseen_results u JOIN document_numbers n ON n.document_id=u.source_id
                       WHERE u.run_id IN ('{writers[0]}','{writers[1]}') AND u.kind='spec'"""
        assert sql("SELECT count(*) " + receipts + " AND NOT u.built") == "2"
        sprint = start(proposal, kind="sprint", role="DEV", conversation_id=None, feature_id=tax, prompt=prompt, **named)
        h.wait_for(sprint, "verified", timeout=60)
        assert sql("SELECT count(*) " + receipts) == "2"
        assert sql("SELECT n.number " + receipts + " AND NOT u.built") == remaining, prompt

    feature_sprint("Show tax.")
    feature_sprint("Show tax.", separate=True)
    feature_sprint(f"Show tax as described in Spec #{first} and Spec #{second}.")
    feature_sprint(f"Build Spec #{first}.")
    feature_sprint("Show tax.", remaining=str(second), spec=first)
    print("✓ Whole-feature sprints clear both saves, but --spec narrows the sprint to one", flush=True)

    # PLN revises the first spec and launches the mini in the very same reply.
    # The second spec is still waiting, even when cited for its rounding rule.
    requests = (f"Correct the invoice total as described in Spec #{first}.",
                f"Build Spec #{first}. Keep the rounding of Spec #{second}.")
    for revision, request in enumerate(requests, 1):
        reply = turn("PLN", f"Go ahead. RECORDS_LAUNCH spec={first} revision={revision}\n" +
                     unseen({**mini, "request": request}),
                     selection={"provider": "codex", "workload": "medium"})
        h.wait_for(reply["launch"]["launched"], "verified", timeout=90)
        assert sql(f"SELECT built FROM unseen_results WHERE run_id='{reply['id']}' AND kind='spec'") == "t", request
        assert sql(f"""SELECT count(*) FROM unseen_results u JOIN document_numbers n ON n.document_id=u.source_id
                       WHERE n.project_id='{pid}' AND n.number={second} AND u.kind='spec' AND NOT u.built""") == "1"
    print("✓ Mini-sprints keep the saving turn's link despite prose references to the same or another spec", flush=True)
