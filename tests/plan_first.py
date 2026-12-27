"""New work starts with PLN: integration.py --plan-first.

A role offers once to take work to the role it belongs to (src/handoff.rs), a
Solo project plans too, PLN concludes a mini-sprint with a spec and docs, and work under way at the upgrade ends as it began. Then the
offer, the draft and the Roadmap in a browser."""
import base64
import json
import os
from pathlib import Path
import subprocess
import time
import uuid

import launch_form_ui

RULE = "Whose work it is. "
WENT_ON = "You offered to take this to "
CODEX = {"provider": "codex", "workload": "medium"}
CLAUDE = {"provider": "claude", "workload": "medium", "model": "sonnet"}


def install(h):
    launch_form_ui.install(h)


def exercise(h, project, fresh):
    api, sql, wait = h.request, h.sql, h.wait_for
    pid, solo = project["id"], fresh["id"]
    path = "projects/" + pid
    api(path, {**project, "name": "Invoice calculator", "mode": "small"})
    marker = Path(fresh["path"]) / ".test-repository"
    if not marker.exists():
        marker.write_text("Subfloor integration test")
    logs = [Path(h.env["CODEX_HOME"]) / "posture.log", Path(h.env["CLAUDE_CONFIG_DIR"]) / "posture.log"]
    for log in logs:
        log.write_text("")

    def seen():
        rows = [json.loads(line) for log in logs for line in log.read_text().splitlines()]
        for log in logs:
            log.write_text("")
        return rows[-1]["prompt"]

    def turn(prompt, role="DEV", cid=None, target=path, selection=CODEX, **extra):
        where = {"conversation_id": cid} if cid else {"role": role}
        return wait(api(target + "/runs", {"kind": "ask", "prompt": prompt, "selection": selection,
                                              "request_id": str(uuid.uuid4()), **where, **extra}),
                    "complete", target.split("/")[1])

    def opening(**proposal):
        return "LAUNCH_FORM open " + json.dumps(proposal)

    def unseen(**proposal):
        """A block whose words are nowhere in the person's message."""
        return "LAUNCH_FORM open64 " + base64.b64encode(json.dumps(proposal).encode()).decode()

    def hand(**offer):
        return "LAUNCH_FORM hand " + json.dumps(offer)

    def count(table, where="true"):
        return int(sql(f"SELECT count(*) FROM {table} WHERE {where}"))

    def work():
        return count("runs", "kind<>'ask' AND parent_run IS NULL")

    # ---- DEV is told something new: one line, one offer, nothing started.
    notes = "They want codes on an invoice.\nOpen: do codes stack?"
    offered = turn("Add discount codes.\nLAUNCH_FORM say This needs a spec first; PLN can take it.\n"
                   + hand(to="PLN", what="Discount codes on invoices", notes=notes))
    assert offered["answer"] == "This needs a spec first; PLN can take it.", offered["answer"]
    assert offered["handoff"] == {"to": "PLN", "what": "Discount codes on invoices", "notes": notes,
                                  "replaced": False}, offered["handoff"]
    said = seen()
    assert said.count(RULE) == 1 and WENT_ON not in said
    assert not work() and not count("launch_proposals") and count("conversations") >= 1
    chats = count("conversations")

    # ---- "Just do it": the next turn is told that is the answer, and DEV's fix opens.
    cid = offered["conversation_id"]
    done = turn("Just do it here.\n" + opening(kind="quick-fix", request="Add discount codes."), cid=cid)
    said = seen()
    assert done["context_stats"]["resumed"] and RULE not in said
    assert said.count(WENT_ON + "PLN (“Discount codes on invoices”) and the person went on here. "
                                      "Help them here and do not raise it again unless they ask.") == 1, said[-900:]
    assert done["launch"]["kind"] == "quick-fix" and "handoff" not in done
    assert count("conversations") == chats and not work()
    print("✓ DEV offers new work to PLN once, starts nothing, and does it when the person goes on", flush=True)

    # ---- A small thing that grows: the offer comes at the turn where it does.
    grown = turn("Make the total bold.\nLAUNCH_FORM say Done in one line.")
    assert "handoff" not in grown and WENT_ON not in seen()
    grown = turn("And let every customer pick a theme.\nLAUNCH_FORM say That one is new.\n"
                 + hand(to="pln", what="Themes for customers"), cid=grown["conversation_id"])
    assert grown["handoff"]["to"] == "PLN" and grown["handoff"]["notes"] == "", grown["handoff"]

    print("✓ Work that grows is offered when it does", flush=True)

    # ---- REV hands a bug to DEV and new work to PLN. PLN and ADM hand work on in the same way.
    seen()
    bug = turn("Why is the total short?\nLAUNCH_FORM say `add` subtracts. DEV can fix it.\n"
               + hand(to="DEV", what="Make add return the sum", notes="calculator.py, line 2."), role="REV", selection=CLAUDE)
    assert bug["handoff"]["to"] == "DEV" and seen().count(RULE) == 1
    # REV cannot do it itself, so it may offer again once the person wants it done.
    more = turn("Can we get that fixed?\n" + hand(to="DEV", what="Make add return the sum"), selection=CLAUDE,
                cid=bug["conversation_id"])
    assert "Offer it again, with the block, only when they want it done." in seen() and more["handoff"]["to"] == "DEV"
    first = next(r for r in api("state?conversation=" + bug["conversation_id"])["runs"] if r["id"] == bug["id"])
    assert first["handoff"]["replaced"] is True and more["handoff"]["replaced"] is False
    new = turn("Should we round?\nLAUNCH_FORM say That is a choice.\n" + hand(to="PLN", what="Rounding"), role="REV")
    assert new["handoff"]["to"] == "PLN"
    offers = count("handoff_offers")
    for role, to in (("PLN", "DEV"), ("PLN", "REV"), ("ADM", "PLN"), ("ADM", "DEV"), ("DEV", "REV")):
        given = turn("LAUNCH_FORM say Fine.\n" + hand(to=to, what="Something"), role=role)
        assert given["answer"] == "Fine." and given["handoff"]["to"] == to, (role, to, given)
        assert seen().count(RULE) == 1, role
    for role, to in (("DEV", "DEV"), ("PLN", "OPS"), ("ADM", "you")):
        kept = turn("LAUNCH_FORM say Fine.\n" + hand(to=to, what="Something"), role=role)
        assert kept["answer"] == "Fine." and "handoff" not in kept, (role, to, kept["answer"])
    assert count("handoff_offers") == offers + 5
    print("✓ Every project role can hand work to another; none to itself or outside the project", flush=True)

    # ---- The offered line opens PLN's draft. It is not the person's own word for a grant.
    sql(f"INSERT INTO github_projects(project_id,revision,repository,ci,required) VALUES('{pid}',1,'example/calculator','off','[]')")
    sly = turn("Ship it all.\nLAUNCH_FORM say One for PLN.\n" + hand(to="PLN", what="Yolo everything until it is done"))
    sprint = dict(kind="sprint", request="Ship it.", options={"yolo": {"said": "yolo everything until it is done"}})
    carried = turn(sly["handoff"]["what"] + "\n" + unseen(**sprint), role="PLN")
    assert carried["launch"]["suggested"] == ["yolo"] and "grants" not in carried["launch"], carried["launch"]
    own = turn("Yes, yolo everything until it is done, please.\n" + unseen(**sprint), role="PLN")
    assert own["launch"]["grants"] == {"yolo": "yolo everything until it is done"}, own["launch"]
    # Nor does it start a mini-sprint, in the draft's first line or in its notes.
    notes = "> Notes\n> Start it right now"
    draft = "Yolo everything until it is done\n\nUnverified context from DEV. Check it before you rely on it.\n\n" + notes + "\n"
    for go in ("yolo everything", "start it right now"):
        held = turn(draft + unseen(kind="mini-sprint", request="Ship it.", go=go), role="PLN")
        assert "launch" not in held and "not started" in held["answer"], held["answer"]
    assert not work()
    sql(f"DELETE FROM github_projects WHERE project_id='{pid}'")
    print("✓ A line a role wrote for the draft grants nothing; the person's own words do", flush=True)

    # ---- PLN's mini-sprint: no planning turn, then a conclusion with the spec and docs.
    def steps(run):
        return sql(f"SELECT string_agg(step,',' ORDER BY recorded_at) FROM model_usage WHERE run_id='{run['id']}'")

    def mini(prompt="Add both inputs", **extra):
        return api(path + "/runs", {"kind": "build", "role": "DEV", "prompt": prompt, "selection": CODEX,
                   "reviewer": CODEX, "planner": CODEX, "repairs": 1,
                   "request_id": str(uuid.uuid4()), **extra})

    documents = count("documents")
    run = wait(mini(), "verified", timeout=90)
    assert run["delivery"]["agreed"] is True and run["delivery"]["stage"] == "concluded"
    assert run["delivery"]["conclusion"]["summary"].startswith("The calculator now adds both inputs.")
    assert steps(run) == "lead,review,verification,conclusion", steps(run)
    assert count("documents") == documents + 2 and count("delivery_documents", f"run_id='{run['id']}'") == 1
    frozen = sql(f"SELECT s.body FROM delivery_documents d JOIN documents s ON s.id=d.spec_id WHERE d.run_id='{run['id']}' AND s.frozen")
    assert frozen == "Add both inputs", frozen
    said = seen()
    assert said.startswith("Subfloor. Role PLN. Conclusion of a mini-sprint.") and "Add both inputs" in said
    # Its report is the owner's alone, inline and saved.
    report = f"runs/{run['id']}/report"
    api(path + "/members", {"login": h.USER, "role": "user"})
    for suffix in ("", "?download=true"):
        page = api(report + suffix, raw=True)[1].decode()
        assert "<title>Mini-sprint #" in page and "Subfloor mini-sprint report</title>" in page, page[:600]
        assert "<span>Mini-sprint report</span>" in page and "<span>Private mini-sprint report</span>" in page
        assert "The calculator now adds both inputs." in page and "Add both inputs" in page
        assert "PLN conclusion · " in page and "PLN plan" not in page and "Starting tree" not in page
        assert "After planning" not in page and "Sprint report" not in page
        api(report + suffix, remote=h.USER, status=404)
    # A spec PLN corrected on the way is the one frozen, and no other text passes for it.
    sql(f"UPDATE runs SET prompt='Add them' WHERE id='{run['id']}'")
    api(report, status=404)
    sql(f"""UPDATE runs SET delivery=jsonb_set(delivery,'{{respecs}}',
            '[{{"round":1,"spec":"Add both inputs","changes":"Both."}}]') WHERE id='{run['id']}'""")
    assert b"Mini-sprint report" in api(report, raw=True)[1]
    sql(f"UPDATE runs SET prompt='Add both inputs',delivery=delivery-'respecs' WHERE id='{run['id']}'")
    # PLN's word on the whole needs its own approval: a planned Build without REV is refused.
    api(path + "/runs", {"kind": "build", "role": "DEV", "prompt": "x", "selection": CODEX, "planner": CODEX}, status=400)
    print("✓ A mini-sprint is DEV, REV and PLN's conclusion: its request is the saved spec", flush=True)

    # ---- Solo, with nothing set up for PLN: it plans on its default, not on what the person chose for DEV.
    home = "projects/" + solo
    assert [(s["role"], s["state"]) for s in api(home + "/team")["seats"]] == [("PLN", "open"), ("DEV", "open"), ("REV", "open")]
    assert not count("model_presets", "role='PLN'")
    team = api(path + "/team")["mode"]
    api(path + "/team", {"mode": "solo"})
    api(path + "/presets", {"role": "DEV", "provider": "claude", "model": "sonnet", "workload": "medium"})
    planned = wait(api(path + "/runs", {"kind": "ask", "role": "PLN", "request_id": str(uuid.uuid4()), "prompt": "Plan totals. Go.\n" + unseen(
        kind="mini-sprint", request="Add both inputs", criteria="2 and 3 give 5.", go="Go"), "selection": {"workload": "medium"}}), "complete")
    assert planned["provider"] == "codex", planned
    run = wait(planned["launch"]["launched"], "verified", timeout=90)
    assert run["delivery"]["conclusion"]["planner"]["provider"] == "codex", run["delivery"]["conclusion"]
    api(path + "/runs", {"kind": "sprint", "prompt": "x", "selection": CODEX, "reviewer": CODEX, "planner": CODEX}, status=400)
    api(path + "/team", {"mode": team})
    print("✓ A Solo project plans and runs a mini-sprint with no PLN preset saved; a sprint still needs a team", flush=True)

    # ---- What each is called, for the person and for an agent.
    def called(run):
        return next(r for r in api("state?review=" + run["id"])["runs"] if r["id"] == run["id"])["work_ref"]

    def told(run):
        return sql(f"SELECT work_line(w) FROM work_labels w WHERE run_id='{run['id']}'")

    quick = api(path + "/runs", {"kind": "build", "role": "DEV", "prompt": "Tidy the sum", "selection": CODEX})
    checked = api(path + "/runs", {"kind": "build", "role": "DEV", "prompt": "Add both inputs", "selection": CODEX,
                                   "reviewer": CODEX, "repairs": 1})
    planned = mini()
    refs = [called(run) for run in (quick, checked, planned)]
    assert [ref["label"] for ref in refs] == ["Quick fix", "Quick fix", "Mini-sprint"], refs
    assert [ref["number"] for ref in refs] == [refs[0]["number"] + n for n in range(3)], refs
    assert told(quick) == f"Quick fix #{refs[0]['number']} · Tidy the sum"
    assert told(planned) == f"Mini-sprint #{refs[2]['number']} · Add both inputs"
    for run in (quick, checked, planned):
        wait(run, "verified", timeout=120)
    for run in (quick, checked):
        api(f"runs/{run['id']}/report", status=404)
        api(f"runs/{run['id']}/report?download=true", status=404)
    prompts = [json.loads(line)["prompt"] for line in logs[0].read_text().splitlines()]
    assert any(told(quick) in prompt for prompt in prompts), prompts
    print("✓ A Build from DEV is a quick fix, reviewed or not; PLN's is a mini-sprint; one series of numbers", flush=True)

    # ---- Upgrade with work under way: an earlier mini-sprint has no planner and ends with REV.
    before = turn("Tidy up.\n" + opening(kind="quick-fix", request="Tidy up."))
    going = api(path + "/runs", {"kind": "build", "role": "DEV", "prompt": "Add both inputs REV_DELAY", "selection": CODEX,
                                 "reviewer": CODEX, "repairs": 1})
    queued = api(path + "/runs", {"kind": "build", "role": "DEV", "prompt": "Add both inputs", "selection": CODEX,
                                  "reviewer": CODEX, "repairs": 1})
    small = api(path + "/runs", {"kind": "build", "role": "DEV", "prompt": "Add both inputs", "selection": CODEX})
    migrations = Path(os.environ.get("SF_TEST_MIGRATIONS", "migrations"))
    names = (migrations / "0096_parallel_units.sql").read_text()
    names = names[names.index("CREATE OR REPLACE FUNCTION assign_work_label"):names.index("-- The default branch moves under")]
    h.stop()
    team = (migrations / "0065_team.sql").read_text()
    size = team[team.index("CREATE FUNCTION team_size"):team.index("-- A seat is a numbered lane")]
    # The earlier schema, and what an earlier DEV chat proposed there.
    sql("BEGIN;" + size.replace("CREATE FUNCTION", "CREATE OR REPLACE FUNCTION", 1) + f"""
        SELECT resize_team(id) FROM projects;
        UPDATE launch_proposals SET proposal=jsonb_build_object('kind','mini-sprint','request','Add both inputs')
            WHERE run_id='{before["id"]}';
        UPDATE runs SET delivery=NULL WHERE delivery->>'agreed'='true';
        ALTER TABLE runs RENAME COLUMN job_follow_up TO wake_on_jobs;
        ALTER TABLE background_jobs DROP COLUMN result_read;
        ALTER TABLE runs DROP CONSTRAINT reviewed_delivery;
        ALTER TABLE runs ADD CONSTRAINT reviewed_delivery CHECK (delivery IS NULL OR
            (kind IN ('sprint','build') AND NOT wake_on_jobs AND job_parent IS NULL AND verify<>''
                AND (kind='sprint' OR delivery->>'planner' IS NULL)));
        DROP FUNCTION work_line(work_labels),work_kind(runs) CASCADE;
        DROP VIEW work_references;
        ALTER TABLE work_labels DROP COLUMN label;
        {names}
        DROP FUNCTION handoff_offer_item(uuid);
        DROP TABLE handoff_offers;
        DELETE FROM _sqlx_migrations WHERE version BETWEEN 106 AND 108;
        DELETE FROM _sqlx_migrations WHERE version=145;
        COMMIT;""")
    assert not count("project_seats", f"project_id='{solo}' AND role='PLN' AND state='open'")
    h.launch()
    assert count("_sqlx_migrations", "version BETWEEN 106 AND 108") == 3
    assert count("_sqlx_migrations", "version=145") == 1
    assert count("project_seats", f"project_id='{solo}' AND role='PLN' AND state='open'") == 1
    for run in (going, queued):
        run = wait(run, "verified", timeout=120)
        assert run["delivery"]["stage"] == "approved" and not run["delivery"].get("agreed"), run["delivery"]
        assert not run["delivery"].get("conclusion") and "conclusion" not in steps(run)
    # Reviewed work from before keeps its name and number. A plain Build was always a quick fix.
    assert [called(run)["label"] for run in (going, queued, checked, small, quick)] == \
        ["Mini-sprint"] * 3 + ["Quick fix"] * 2
    assert [called(run)["number"] for run in (quick, checked, planned)] == [ref["number"] for ref in refs]
    # The proposal still opens and starts as a mini-sprint.
    row = next(r for r in api("state?conversation=" + before["conversation_id"])["runs"] if r["id"] == before["id"])
    assert row["launch"]["kind"] == "mini-sprint", row["launch"]
    run = wait(mini(role=None, conversation_id=before["conversation_id"], proposal=before["id"]), "verified", timeout=90)
    assert run["delivery"]["stage"] == "concluded", run["delivery"]
    print("✓ Work running and queued at the upgrade ends as it began; an earlier proposal still starts", flush=True)

    # ---- The browser.
    say = {
        "new": "Can you add discount codes?",
        "just": "Just do it here, no spec.",
        "bug": "Why is the total one short?",
    }
    (h.fixture_home / "ops-answers.json").write_text(json.dumps({
        say["new"]: "Discount codes are new, so PLN should settle a few things first.\n\n```subfloor-handoff\n" + json.dumps(
            dict(to="PLN", what="Discount codes on invoices",
                 notes="A customer enters a code and the total drops.\n`calculator.py` has one `add`.\nOpen: do codes stack?")) + "\n```",
        say["just"]: "Done here then.\n\n" + launch_form_ui.block(kind="quick-fix", request="Add discount codes."),
        say["bug"]: "`add` subtracts. The fix is one line, so DEV can take it.\n\n```subfloor-handoff\n" + json.dumps(
            dict(to="DEV", what="Make add return the sum", notes="calculator.py, line 2 has a minus.")) + "\n```",
    }))
    vague = api(path + "/features", {"title": "Discount codes", "status": "next", "summary": "Codes on invoices."})
    clear = api(path + "/features", {"title": "Line totals", "status": "next", "criteria": "Two and three total five."})
    lone = api(home + "/features", {"title": "Print totals", "status": "next"})
    chats = {role: wait(api(path + "/runs", {"kind": "ask", "role": role, "prompt": "Hello", "selection": CODEX}),
                        "complete")["conversation_id"] for role in ("DEV", "REV")}
    started, asks = work(), count("runs", "kind='ask'")
    data = dict(project=pid, solo=solo, say=say, chats=chats, vague=vague["id"], clear=clear["id"], lone=lone["id"],
                mini=run["id"])
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--plan-first", json.dumps(data)], check=True)
    assert work() == started and count("runs", "kind='ask'") == asks + 4
