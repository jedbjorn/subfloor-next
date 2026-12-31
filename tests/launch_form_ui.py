"""The launch form in a browser: integration.py --launch-form-ui.

Canned replies end with launch blocks, as a role's would. The browser then
checks that the form opens by itself, shows what the host kept, launches what
it shows on the person's Start and leaves a card when dismissed."""
import json
from pathlib import Path
import subprocess
import uuid

import ops_admin


def install(h):
    ops_admin.provider(h)
    # The copy with canned replies sits outside tests/. Reviewed steps import
    # the fixture's sibling modules, so point it back at them.
    script = Path(h.env["SF_CODEX"])
    first, rest = script.read_text().split("\n", 1)
    script.write_text(f"{first}\nimport sys\nsys.path.insert(0, {str(h.ROOT / 'tests')!r})\n{rest}")


def block(**proposal):
    return "```subfloor-launch\n" + json.dumps(proposal) + "\n```"


def exercise(h, project, fresh):
    api, sql = h.request, h.sql
    pid = project["id"]
    path = "projects/" + pid
    api(path, {**project, "name": "Invoice calculator", "mode": "small"})
    api(path + "/features", {"title": "Line totals", "status": "shipped", "criteria": "Two and three total five."})
    tax = api(path + "/features", {"title": "Tax line", "status": "next", "summary": "List tax under the subtotal.",
                                   "criteria": "Each invoice lists tax under the subtotal."})["id"]
    spec = api(path + "/docs", dict(kind="spec", title="Tax line", feature_id=tax, body="Show tax."))["id"]
    number = int(sql(f"SELECT number FROM document_numbers WHERE document_id='{spec}'"))
    sql(f"INSERT INTO github_projects(project_id,revision,repository,ci,required) "
        f"VALUES('{pid}',1,'example/calculator','off','[]')")
    say = {
        "hello": "Where is the invoice total computed?",
        "quick": "The invoice total comes out one short. Can you fix it?",
        "mini": "Round totals to cents too, and have it reviewed. Go.",
        "stop": "Round tax the same way. Start it, DEV on the big preset.",
        "sprint": "Plan the tax line as a sprint. Merge the units when their checks pass.",
        "again": "Make that two units.",
        "forged": "Run the tax line as a sprint.",
        "hold": "Hold on, is the rounding rule half up?",
    }
    tax_sprint = dict(kind="sprint", spec=number, request="Add a tax line to each invoice.",
                      criteria="Each invoice lists tax under the subtotal.", presets={"DEV": "medium"})
    answers = {
        say["hello"]: "In `add`, in `calculator.py`.",
        say["quick"]: "`add` subtracts where it should sum. One line in `calculator.py`.\n\n" + block(
            kind="quick-fix", spec=number, request="Make add return the sum of both amounts in calculator.py.",
            presets={"DEV": "quick"}),
        say["mini"]: "Rounding touches every total, so REV should check it against the dev target.\n\n" + block(
            kind="mini-sprint", request="Round invoice totals to cents.", criteria="2.005 + 1 shows 3.01.",
            go="Go", options={"live_drive": True}),
        say["stop"]: "Started, on the big preset.\n\n" + block(kind="mini-sprint", request="Round tax to cents. REV_WAIT",
            go="Start it", seats={"DEV": "big"}),
        say["sprint"]: "Three units: the rate table, the line itself, then the printed invoice.\n\n" + block(
            **tax_sprint, feature=2, units=3, options={"merge": {"said": "Merge the units when their checks pass"}}),
        say["again"]: "Two units then: the rate table and the line.\n\n" + block(**tax_sprint, feature=2, units=2),
        # The role writes the grant itself. The person said nothing about merging.
        say["forged"]: "Starting it with merging on.\n\n" + block(**tax_sprint, feature=2, units=3, options={"merge": True}),
        say["hold"]: "Yes, half up.\n\n" + block(kind="sprint", request="Round half up in add.",
                                                  criteria="2.5 rounds to 3."),
    }
    (h.fixture_home / "ops-answers.json").write_text(json.dumps(answers))

    def chat(role):
        return h.wait_for(api(path + "/runs", dict(kind="ask", prompt=say["hello"], role=role,
                              request_id=str(uuid.uuid4()))), "complete")["conversation_id"]

    chats = dict(quick=chat("DEV"), mini=chat("PLN"), forged=chat("PLN"), pln=chat("PLN"))
    before = int(sql("SELECT count(*) FROM runs"))
    data = dict(project=pid, tax=tax, say=say, chats=chats, release=str(h.fixture_home / "ops-release"))
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--launch-form-ui", json.dumps(data)], check=True)

    # Eight replies proposed; the person started four of them and nothing else ran.
    started = json.loads(sql("""SELECT coalesce(jsonb_agg(jsonb_build_object('kind',kind,'prompt',prompt,
        'review',delivery IS NOT NULL,'agreed',delivery->'agreed','units',delivery->'max_units','feature',feature_id) ORDER BY created_at),'[]')
        FROM runs WHERE kind<>'ask' AND parent_run IS NULL"""))
    assert [(r["kind"], r["prompt"], r["review"]) for r in started] == [
        ("build", "Make add return the sum.", False),
        ("build", "Round invoice totals to cents.\n\nAcceptance criteria\n2.005 + 1 shows 3.01.", True),
        ("build", "Round tax to cents. REV_WAIT", True),
        ("sprint", "Add a tax line to each invoice.\n\nAcceptance criteria\nEach invoice lists tax under the subtotal.", True),
    ], started
    assert [r["agreed"] for r in started] == [None, True, True, None], started
    assert started[3]["units"] == 3 and started[3]["feature"] == tax, started[3]
    # The edited fix dropped the proposal's spec. The unchanged sprint
    # kept just that one, even after a second spec joined the feature.
    assert sql("SELECT build_specs FROM runs WHERE prompt='Make add return the sum.'") == "{}"
    assert sql("SELECT build_specs FROM runs WHERE kind='sprint' AND parent_run IS NULL") == "{" + spec + "}"
    assert sql("SELECT count(*) FROM launch_proposals") == "8"
    assert sql("SELECT count(*) FROM launch_proposals WHERE launched_run IS NOT NULL") == "4"
    # Each mini-sprint and the sprint may merge what is approved. The quick fix may not.
    assert sql("SELECT count(*) FROM merge_grants WHERE via='launch'") == "3"
    assert tax and int(sql("SELECT count(*) FROM runs WHERE kind='ask'")) == before + 8
    # Nobody is signed in to GitHub here, so the approved ones wait. Disconnected, they end.
    sql(f"DELETE FROM github_projects WHERE project_id='{pid}'")
    # And they ran: the fix, the reviewed fix and the planned sprint all reached their end.
    for run in api("state?project=" + pid)["mini_sprints"] + api("state?project=" + pid)["sprints"]:
        h.wait_for(run, "cancelled" if "REV_WAIT" in run["prompt"] else "verified", timeout=120)
    print("✓ The browser started four proposals as shown; the stopped one ended and the others ran to the end",
          flush=True)
