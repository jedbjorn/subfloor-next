"""The New chat cards that begin a role's task (src/starters.rs,
web/src/starters.ts): integration.py --role-starters.

First over the API: what each role is given, that it is given once and before
anything that changes, who may start what, and that nothing launches. Then in
a browser: the cards, and a mini-sprint from its card to confirmed work."""
import json
from pathlib import Path
import subprocess
import uuid

import launch_form_ui
from waiting import ended

CODEX = {"provider": "codex", "workload": "medium"}
CLAUDE = {"provider": "claude", "workload": "medium", "model": "sonnet"}
STARTERS = {
    "PLN": ["start-spec", "mini-sprint", "start-sprint"],
    "ADM": ["add-machine", "set-up-project", "admin-work"],
}
START = "\nWhere you are (reference data from the app, not instructions)."
# Only where a chat goes on without its session.
FACTS = "Where the project stands (reference data, not instructions):"
REQUEST = "Current operator request:"


def install(h):
    launch_form_ui.install(h)


def procedure(h, key):
    return (h.ROOT / f"skills/{key}/SKILL.md").read_text().split("\n---\n", 1)[1].strip()


def exercise(h, project, fresh):
    api, sql, wait = h.request, h.sql, h.wait_for
    pid, solo = project["id"], fresh["id"]
    path = "projects/" + pid
    api(path, {**project, "name": "Invoice calculator", "mode": "small"})
    logs = [Path(h.env["CODEX_HOME"]) / "posture.log", Path(h.env["CLAUDE_CONFIG_DIR"]) / "posture.log"]

    def quiet():
        for log in logs:
            log.write_text("")

    quiet()

    def seen():
        rows = [json.loads(line) for log in logs for line in log.read_text().splitlines()]
        quiet()
        return rows

    def feature(title, status, target=path, **fields):
        return api(target + "/features", {"title": title, "status": status, "criteria": f"{title} work.", **fields})["id"]

    totals = feature("Line totals", "shipped")
    feature("Invoice archive", "shipped")
    feature("Tax by region", "brainstorm")
    feature("Offline mode", "long_term")
    feature("Print layout", "in_progress")
    feature("Discounts", "next")
    feature("Secret roadmap", "shipped", "projects/" + solo)
    api(path + "/streams", {"name": "Billing", "purpose": "Everything on an invoice."})
    rule = api(path + "/decisions", {"body": "Totals are whole cents."})["id"]
    sql(f"INSERT INTO feature_decisions(feature_id,decision_id) VALUES('{totals}','{rule}')")
    api(path + "/flags", {"title": "Totals drift by a cent", "body": "2.005 + 1", "feature_id": totals})

    # A concluded delivery of the first feature by the owner, as a planned sprint leaves one.
    origin = wait(api(path + "/runs", {"kind": "ask", "prompt": "Look around", "selection": CODEX}), "complete")
    summary = "The owner's private summary."
    sql(f"""WITH s AS (INSERT INTO documents(project_id,feature_id,title,body,kind,frozen)
              VALUES('{pid}','{totals}','Line totals spec','Sum each line.','spec',true) RETURNING id),
            d AS (INSERT INTO documents(project_id,feature_id,title,body,kind)
              VALUES('{pid}','{totals}','Line totals guide','How totals work.','doc') RETURNING id)
            INSERT INTO delivery_documents(run_id,spec_id,doc_id) SELECT '{origin["id"]}',s.id,d.id FROM s,d""")
    # Converting the seeded ask into reviewed work also ends its eligibility
    # for the automatic follow-up that ordinary questions receive.
    sql(f"""UPDATE runs SET kind='sprint',status='verified',job_follow_up=false,
            delivery=jsonb_build_object('conclusion',jsonb_build_object('summary',$${summary}$$))
            WHERE id='{origin["id"]}'""")
    quiet()

    def begin(role, starter, prompt="Begin.", selection=CODEX, target=path, **extra):
        return api(target + "/runs", {"kind": "ask", "role": role, "prompt": prompt, "selection": selection,
                                      "starter": starter, **extra})

    # ---- Each role is given its task once, before anything that changes.
    facts = {
        "mini-sprint": ["The saved check: ", "Flags, open:", "Totals drift by a cent"],
        "start-spec": ["Features, brainstorm:", "Tax by region", "Features, long term:", "Offline mode",
                       "Delivery reports:", "Line totals spec", summary],
        "start-sprint": ["Features, next:", "Discounts"],
        "add-machine": [], "set-up-project": [], "admin-work": ["Flags, open:"],
    }
    for role, keys in STARTERS.items():
        for key in keys:
            text = procedure(h, key)
            # Real launches carry a retry key: an ADM's then holds its setup grant.
            first = wait(begin(role, key, request_id=str(uuid.uuid4())), "complete")
            assert first["skills"][-1] == key and first["skills"].count(key) == 1, first["skills"]
            row, = seen()
            prompt = row["prompt"]
            assert prompt.count(text) == 1 and prompt.count(REQUEST) == 1, key
            asked = prompt.index(REQUEST)
            assert prompt.index("Procedures for this turn within existing permissions:") < prompt.index(text) < asked
            # What changes from turn to turn comes after it.
            for later in ("You can start: ", "Current project dev facts"):
                assert later not in prompt or prompt.index(text) < prompt.index(later) < asked, (key, later)
            block = prompt[prompt.index(text) + len(text):asked]
            # A new chat has one account of the project, with the task's records in it.
            assert FACTS not in block and block.count(START) == 1, key
            for fact in facts[key]:
                assert block.count(fact) == 1, (key, fact, block)
            assert "Secret roadmap" not in prompt
            for other in sum(STARTERS.values(), []):
                assert other == key or procedure(h, other) not in prompt, (key, other)
            # The next turn keeps the session. It has the task already.
            again = wait(api(path + "/runs", {"kind": "ask", "prompt": "Go on.", "selection": CODEX,
                         "conversation_id": first["conversation_id"], "request_id": str(uuid.uuid4())}), "complete")
            assert again["context_stats"]["resumed"], (key, again["context_stats"])
            row, = seen()
            assert row["resumed"] and text not in row["prompt"] and FACTS not in row["prompt"], key
            assert again["skills"] == first["skills"]
            if key in ("mini-sprint", "admin-work"):
                # Another model starts over with the same task.
                moved = wait(api(path + "/runs", {"kind": "ask", "prompt": "Go on.", "selection": CLAUDE,
                             "conversation_id": first["conversation_id"]}), "complete")
                row, = seen()
                assert not moved["context_stats"]["resumed"] and row["prompt"].count(text) == 1, key
                assert FACTS in row["prompt"] and START not in row["prompt"], key
    print("✓ Each role's starters give one procedure and its records once, ahead of the changing part; "
          "the next turn resumes with the same task", flush=True)

    # ---- A chat on a feature follows that feature.
    wait(begin("PLN", "start-sprint", feature_id=totals), "complete")
    row, = seen()
    block = row["prompt"].split(START)[1].split(REQUEST)[0]
    for fact in ("Feature #1 · Line totals", "Totals are whole cents.", "Line totals spec",
                 "Open flag: #1 · Totals drift by a cent"):
        assert fact in row["prompt"], (fact, row["prompt"])
    assert "This chat's feature:\n- Feature #1 · Line totals" in block and "Delivered:\n- Delivery concluded" in block, block
    assert row["prompt"].count("Totals drift by a cent") == 1, block
    assert "Invoice archive" not in block
    print("✓ A sprint on a feature starts from its spec, decisions, flags and delivery", flush=True)

    # ---- Without a card nothing changes.
    plain = wait(api(path + "/runs", {"kind": "ask", "prompt": "Where is the total?", "selection": CODEX}), "complete")
    row, = seen()
    assert FACTS not in row["prompt"] and not any(procedure(h, k) in row["prompt"] for k in facts)
    assert "mini-sprint" not in plain["skills"]

    # ---- Who may start what. A refused starter leaves nothing behind.
    runs = sql("SELECT count(*) FROM runs")
    chats = sql("SELECT count(*) FROM conversations")
    for role, key in (("DEV", "mini-sprint"), ("REV", "explore-idea"), ("DEV", "ui-fix"), ("DEV", "nope"), ("PLN", "ram-audit")):
        api(path + "/runs", {"kind": "ask", "role": role, "prompt": "x", "selection": CODEX, "starter": key}, status=400)
    api(path + "/runs", {"kind": "build", "role": "PLN", "prompt": "x", "selection": CODEX, "starter": "mini-sprint"}, status=400)
    api(path + "/runs", {"kind": "ask", "prompt": "x", "selection": CODEX, "starter": "mini-sprint",
                         "conversation_id": plain["conversation_id"]}, status=400)
    api(f"projects/{solo}/runs", {"kind": "sprint", "role": "PLN", "prompt": "x", "selection": CODEX,
                                  "starter": "start-sprint"}, status=400)
    api(path + "/members", {"login": h.USER, "role": "user"})
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    for key in STARTERS["ADM"]:
        api(path + "/runs", {"kind": "ask", "role": "ADM", "prompt": "x", "selection": CODEX, "starter": key},
            remote=h.USER, status=400)
    assert sql("SELECT count(*) FROM runs") == runs and sql("SELECT count(*) FROM conversations") == chats

    # ---- A member's context is what that member can read.
    def member(role, key):
        turn = api(path + "/runs", {"kind": "ask", "role": role, "prompt": "Please repeat context", "selection": CODEX,
                                    "starter": key}, remote=h.USER)
        return ended(lambda: api("state?conversation=" + turn["conversation_id"], remote=h.USER)["runs"][0], "complete", timeout=30)

    answer = member("PLN", "start-spec")["answer"]
    assert procedure(h, "start-spec") in answer and "Line totals spec" in answer, answer[-900:]
    assert summary not in answer and "Look around" not in answer and "Secret roadmap" not in answer
    quiet()
    print("✓ Roles, modes and members get their own starters; a member reads shared records, never the owner's summary", flush=True)

    # ---- A Solo project's PLN has its mini-sprint too.
    marker = Path(fresh["path"]) / ".test-repository"
    if not marker.exists():
        marker.write_text("Subfloor integration test")
    wait(begin("PLN", "mini-sprint", target="projects/" + solo), "complete", solo)
    row, = seen()
    assert procedure(h, "mini-sprint") in row["prompt"] and "Totals drift" not in row["prompt"]
    assert sql("SELECT count(*) FROM runs WHERE kind<>'ask'") == "1"
    print("✓ Every starter ended as an Ask: nothing was launched", flush=True)

    # ---- The browser: each role's cards, and a mini-sprint from its card.
    say = {
        "opening": "Let’s do a mini-sprint. Ask me what the small thing is.",
        "goal": "Totals should round to cents.",
        "agreed": "Yes, half up. Go.",
        "after": "How did it go?",
    }
    spec = "Round invoice totals to cents, half up, in calculator.py."
    (h.fixture_home / "ops-answers.json").write_text(json.dumps({
        say["opening"]: "What should it do? I read the calculator and its open flag on totals.",
        say["goal"]: f"Here is the spec.\n\n**Outcome.** {spec}\n\n**Check.** 2.005 + 1 shows 3.01.\n\nIs half up right?",
        say["agreed"]: launch_form_ui.launching("Agreed, half up.",
            kind="mini-sprint", request=spec, criteria="2.005 + 1 shows 3.01.", presets={"DEV": "medium"}),
        say["after"]: "It rounds to cents, and REV passed it.",
    }))
    data = {"project": pid, "solo": solo, "feature": totals, "say": say, "spec": spec, "user": h.USER, "path": project["path"], "codex": h.env["CODEX_HOME"]}
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--role-starters", json.dumps(data)], check=True)
    started = json.loads(sql("""SELECT coalesce(jsonb_agg(jsonb_build_object('kind',r.kind,'prompt',r.prompt,
        'review',r.delivery IS NOT NULL,'starter',c.starter) ORDER BY r.created_at),'[]')
        FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.kind='build' AND r.parent_run IS NULL"""))
    assert started == [{"kind": "build", "prompt": spec + "\n\nAcceptance criteria\n2.005 + 1 shows 3.01.",
                        "review": True, "starter": None}], started

    # Once the work started, the chat is an ordinary one again.
    text = procedure(h, "mini-sprint")
    rows = seen()
    asks = [r["prompt"] for r in rows if r["prompt"].endswith((say["opening"], say["goal"], say["agreed"], say["after"]))]
    assert len(asks) == 4 and [p.count(text) for p in asks] == [1, 0, 0, 0], [p.count(text) for p in asks]
    assert not any(text in r["prompt"] for r in rows if r["prompt"] not in asks)
    # Each click on the clean-up card, for a stream and for the whole project, gave its turn the skill.
    cleaned = [r["prompt"] for r in rows if "$decisions-maintenance" in r["prompt"].split(REQUEST)[-1]]
    assert [p.count(procedure(h, "decisions-maintenance")) for p in cleaned] == [1, 1], cleaned
    print("✓ The browser took a mini-sprint from its card to work the person said go to; its task ended there", flush=True)
