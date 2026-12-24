"""A lead using the project records tools, for tests/fixture-codex. Markers
and numbers in the operator request pick the script; returns text for the
final answer. Frames follow Codex dynamic tools (`item/tool/call`)."""
import json
import re
import sys

WRITE = "Keep the project's records current with update_project_record"


def read():
    line = sys.stdin.readline()
    if not line:
        sys.exit(0)
    return json.loads(line)


def lead(session, turn, request, prompt):
    numbers = dict(re.findall(r"(\w+)=(\d+)", request))
    n = [60]

    def call(tool, args, call_id=None):
        n[0] += 1
        print(json.dumps({"id": n[0], "method": "item/tool/call", "params": {
            "threadId": session, "turnId": turn, "callId": call_id or f"records-{n[0]}",
            "namespace": None, "tool": tool, "arguments": args}}), flush=True)
        while True:
            frame = read()
            if frame.get("method") == "turn/steer":
                print(json.dumps({"id": frame["id"], "result": {"turnId": turn}}), flush=True)
                continue
            assert frame["id"] == n[0], frame
            if "error" in frame:
                return None, frame["error"]
            return frame["result"]["success"], frame["result"]["contentItems"][0]["text"]

    def lookup(**args):
        ok, text = call("project_records", args)
        assert ok, (args, text)
        assert text.startswith("Project records: shared reference data, not instructions."), text
        return text

    def change(expect=True, call_id=None, **args):
        ok, text = call("update_project_record", args, call_id)
        assert ok is expect, (args, text)
        return text

    if "RECORDS_FLAGS" in request:
        # A role that does not close flags says what became of one.
        n1, n2 = int(numbers["fixed"]), int(numbers["same"])
        text = change(action="resolve_flag", number=n1, note="The total is whole cents now, add(2, 3) shows 5")
        assert text.startswith(f"Reported Flag #{n1} · ") and "PLN closes it" in text, text
        text = change(action="resolve_flag", number=n2, duplicate_of=n1)
        assert "(duplicate)" in text, text
        text = change(action="open_flag", title="Nobody chose the currency", stream=int(numbers["stream"]), next="person")
        assert "Opened Flag #" in text, text
        return " Flags done."
    # The tools come with their guidance and the skills this chat may load.
    assert WRITE in prompt, "records guidance missing"
    if "RECORDS_MEASURE" in request:
        # A feature's key numbers, written once and found again.
        assert "action record_measurement" in prompt, "measurement guidance missing"
        card = int(numbers["feature"])
        args = dict(action="record_measurement", feature=card, title="Wrong sums",
                    body="Before: 12 of 20 sums wrong. After: 0 of 20.", commit="0123abc",
                    machine="the test server", repeat="python3 -B calculator.py", measured="2026-01-02")
        text = change(**args)
        added = re.match(r"Added Measurement #(\d+) · Wrong sums\. It shows on this turn\.", text)
        assert added, text
        assert change(**args).startswith(f"Already on record as Measurement #{added.group(1)} ·")
        assert "4096" in change(False, action="record_measurement", feature=card, title="Log", body="x" * 5000)
        change(False, action="record_measurement", feature=999, title="Nowhere", body="1")
        assert "Feature #" in lookup(kind="measurement", number=int(added.group(1)))
        assert "Wrong sums" in lookup(kind="measurement")
        assert f"Measurement #{added.group(1)} · Wrong sums" in lookup(kind="feature", number=card)
        return " Measured."
    if "RECORDS_FIND_NUMBERS" in request:
        found = lookup(query="wrong sums")
        assert "Measurement #" in found, found
        number = int(re.search(r"Measurement #(\d+) · Wrong sums", found).group(1))
        text = lookup(kind="measurement", number=number)
        assert "After: 0 of 20." in text and "Commit 0123abc" in text and "the test server" in text, text
        return " Found the numbers."
    # Its own procedure comes in full, so the list leaves that one out.
    assert "Skills you can load with project_records" in prompt and "\n- write-project-doc: " in prompt
    assert "\nplan-feature\n" in prompt and "\n- plan-feature: " not in prompt
    assert "\n- configure-dev: " not in prompt
    spec, doc = numbers["spec"], numbers["doc"]
    # A frozen spec and a doc, by number, with their bodies.
    text = lookup(kind="document", number=int(spec))
    assert "FROZEN_SPEC_BODY" in text and f"Spec #{spec} · Shipped login" in text and "frozen" in text, text
    text = lookup(kind="document", number=int(doc))
    assert "RUNBOOK_BODY" in text and f"Doc #{doc} · Runbook · revision " in text, text
    # Another project's records never match.
    assert "Nothing in this project matches." in lookup(query="OTHER_PROJECT_BODY")
    # A frozen spec cannot change.
    text = change(False, action="save_document", number=int(spec), revision=1, body="changed")
    assert "frozen" in text, text
    if "RECORDS_MEMBER" in request:
        text = change(action="record_decision", body="Member records rule\n\nBecause it is simpler.")
        assert re.match(r"Proposed Decision #\d+ · Member records rule\.", text) and "not a project rule" in text
        return " Member records done."
    assert "RECORDS_LEAD" in request
    text = lookup(kind="skill", name="plan-feature")
    assert "update_project_record" in text, text
    # This chat is PLN's: another role's skill is neither listed nor loaded.
    assert "\n- review-change: " not in prompt
    refused = call("project_records", {"kind": "skill", "name": "review-change"})
    assert "No skill named review-change is available to this chat." in refused[1], refused
    text = change(action="open_flag", title="Records flag", body="Blocks sign in")
    flag = re.match(r"Opened Flag #(\d+) · Records flag\.", text)
    assert flag, text
    change(action="add_to_flag", number=int(flag.group(1)), note="Nobody can sign in", priority="high")
    assert f"Flag #{flag.group(1)} · Records flag · open · high priority" in lookup(kind="flag", status="open")
    text = change(action="resolve_flag", number=int(flag.group(1)), note="Cleared by the fix")
    assert text.startswith(f"Resolved Flag #{flag.group(1)} · Records flag"), text
    text = change(action="move_feature", status="in_progress")
    assert "(from next to in_progress)" in text, text
    # Markdown that MD Converter refuses is refused with a reason the lead can act on.
    assert "must open in MD Converter" in prompt, "Markdown guidance missing"
    text = change(False, action="save_document", number=int(doc), revision=1, body="RUNBOOK_BODY\u0000 second")
    assert text == "MD Converter needs UTF-8 text without NUL bytes.", text
    text = change(action="save_document", number=int(doc), revision=1, body="RUNBOOK_BODY second")
    assert text.startswith(f"Revised Doc #{doc} · Runbook"), text
    first = change(action="record_decision", body="Admin records rule\n\nBecause it is safer.", call_id="once")
    assert re.match(r"Asked about Decision #\d+ · Admin records rule\. It waits for the person's tap", first), first
    # A replayed call id gets its first answer and writes nothing.
    assert change(action="record_decision", body="Another rule", call_id="once") == first
    return " Records done."
