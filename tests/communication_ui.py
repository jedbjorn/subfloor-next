"""Real local checks and canned replies in integration.py's temporary project."""
import json
from pathlib import Path
import subprocess
import tempfile
import uuid

import ops_admin


def install(h):
    ops_admin.provider(h)
    script = Path(h.env["SF_CODEX"])
    # The fixture performs both arithmetic checks before publishing its report.
    ops_admin.private_copy(script, script, 'reply(frame, turn={"id":turn})', r'''
if request == "Check the reversed pair.":
    assert readonly
    for text in ("Checking **both** orders in `add`. [Notes](/help/admin.html#live-drive)",
                 "*Comparing* the two results.\n\n```\nadd(3, 2)\n\n[Partial](/help/admin.ht"):
        emit("item/completed", item={"type":"agentMessage","phase":"commentary","text":text})
        reply(receive("turn/steer"), turnId=turn)
    emit("item/completed", item={"type":"agentMessage","phase":"final_answer","text":"The pair is `3 + 2`."})
    emit("turn/completed", turn={"id":turn,"status":"completed"})
    sys.exit(0)
if not readonly:
    def totals():
        return subprocess.check_output([sys.executable, "-B", "-c",
            "from calculator import add; print(add(2, 3), add(3, 2))"], text=True).strip()
    assert totals() == "-1 1"
    path = Path("calculator.py")
    path.write_text(path.read_text().replace("a - b", "a + b"))
    assert totals() == "5 5"
    with tempfile.TemporaryDirectory() as made:
        report = Path(made, "totals.md")
        report.write_text("# Calculation results\n\nBoth orders return **5**.")
        subprocess.run(["sc", "output", "publish", report], stdout=subprocess.PIPE, check=True)
    answer = Path(__file__).with_name("result.md").read_text()
    emit("item/completed", item={"type":"agentMessage","phase":"final_answer","text":answer})
    emit("turn/completed", turn={"id":turn,"status":"completed"})
    sys.exit(0)
''')


def exercise(h, project, fresh):
    api = h.request
    pid = project["id"]
    path = "projects/" + pid
    api(path, {**project, "name": "Invoice calculator", "mode": "small"})
    feature = api(path + "/features", dict(title="Line totals", status="next",
                  criteria="Two and three must total five in either order."))["id"]
    doc = api(path + "/docs", dict(kind="spec", title="Invoice totals", feature_id=feature,
              body="# Sum the amounts\n\nCount each item once."))["id"]
    unrelated = api("projects/" + fresh["id"] + "/docs", dict(kind="doc", title="Another project",
                    body="Unrelated."))["id"]
    plan = api(path + "/plan")
    item, = plan["features"]
    spec, = plan["docs"]
    result = f"""**Fixed the total.** Both orders returned `5` on Local.

[Feature #{item['number']} · {item['title']}](?tab=roadmap&feature={feature}) · [Spec #{spec['number']} · {spec['title']} · revision {spec['revision']}](?tab=docs&doc={doc})

| Amounts | Before | Now |
| --- | --- | --- |
| 2 + 3 | −1 | **5** |
| 3 + 2 | 1 | **5** |

[Calculation results](totals.md) · [How to inspect the change](/help/delivery.html#inspect-and-close)"""
    (h.fixture_home / "result.md").write_text(result)
    prompt = "Fix the invoice total and check both orders."
    advice = "How do I reproduce the original error?"
    receipt = "Check the committed code on Local.\n$subfloor-docs delivery#read-the-result-of-each-dev-check"
    question = "Which file handles the total?"
    literal = "Show [this](https://example.invalid) as **text**."
    answers = {
        question: "The `add` function is in `calculator.py`.",
        advice: "The *committed* code returns `-1` for `2 + 3`.\n\n1. Open the project directory.\n"
                "2. Run this check before applying the fix.\n\n```sh\n"
                "python3 -B -c 'from calculator import add; print(add(2, 3))'\n```\n\n"
                "[Read a check result](/help/delivery.html#read-the-result-of-each-dev-check)",
        receipt: dict(action="setup", target="local", verify="test -f calculator.py",
                      named_checks=[dict(label="www.example.invalid", script=h.CHECK)]),
        literal: f"""### Formatting

- [x] Observed
- [ ] Pending

> **Warning** · No evidence yet.

[Unknown](/help/delivery.html#missing) [Query](/help/admin.html?go#live-drive)
[Other](?tab=docs&doc={unrelated}) [Action](?tab=admin&feature={feature})
[Extra](?tab=docs&doc={doc}&ops=1) [Path](/tmp/plan.md)
[Operation](http://127.0.0.1:{h.port}/api/ops/runs) [Mail](mailto:example@example.invalid)
[Script](javascript:alert(1)) [Hash](#results) [Local](file:///tmp/plan.md)
![Remote](https://example.invalid/file.png)

<img src="//example.invalid/pixel" onerror="alert(1)">
<script>alert(1)</script>

| Scenario | Expected | Observed |
| --- | --- | --- |
| One | {'x' * 90} | Pending |
""",
    }
    (h.fixture_home / "ops-answers.json").write_text(json.dumps(answers))

    def submit(text, expected="complete", **options):
        return h.wait_for(api(path + "/runs", dict(kind="ask", prompt=text,
                          request_id=str(uuid.uuid4())) | options), expected)

    simple = submit(question)
    build = submit(prompt, "verified", kind="build", feature_id=feature)
    assert build["answer"] == result and build["outputs"][0]["name"] == "totals.md"
    guide = submit(advice, role="ADM", setup=True)
    failed = submit(receipt, role="ADM", setup=True)
    assert "www.example.invalid failed" in failed["answer"], failed
    hostile = submit(literal, role="PLN")
    live = api(path + "/runs", dict(kind="ask", prompt="Check the reversed pair.",
               conversation_id=simple["conversation_id"]))
    h.await_input(live, lambda row: row["input_open"] and row["live_message"])
    data = dict(project=pid, feature=feature, doc=doc, simple=simple["conversation_id"],
                build=build["conversation_id"], output=build["outputs"][0]["id"],
                guide=guide["conversation_id"], receipt=failed["conversation_id"],
                hostile=hostile["conversation_id"], live=live["id"])
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--communication-ui", json.dumps(data)], check=True)
    assert h.sql("SELECT count(*) FROM runs") == "6"
