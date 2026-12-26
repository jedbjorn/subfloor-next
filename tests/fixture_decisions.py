"""A lead that submits decisions, for tests/fixture-codex: DECIDE_SUBMIT. The
test writes the tool arguments (with `kind`, those of a lookup) to CODEX_HOME/submit.json, outside the chat, so
a quote is only ever the person's when the test put it in the message. The
tool's answers are the final answer, one JSON line."""
import json
import os
import sys
from pathlib import Path

CUES = ("record_decision", "Keep details specific to one spec in that spec.",
        "Read related active decisions first.", "ask about unresolved conflicts", "carry forward everything that still holds")


def lead(session, turn, prompt, resumed):
    # What to submit, and nothing about scores. A resumed session was told already.
    assert resumed or all(cue in prompt for cue in CUES), "decision guidance missing"
    assert "Jev" not in prompt and "TypeSafe" not in prompt, prompt
    answers = []
    for n, args in enumerate(json.loads((Path(os.environ["CODEX_HOME"]) / "submit.json").read_text())):
        print(json.dumps({"id": 200 + n, "method": "item/tool/call", "params": {
            "threadId": session, "turnId": turn, "callId": f"decide-{n}", "namespace": None,
            **({"tool": "project_records", "arguments": args} if "kind" in args else
               {"tool": "update_project_record", "arguments": {"action": "record_decision", **args}})}}), flush=True)
        frame = json.loads(sys.stdin.readline())
        assert frame["id"] == 200 + n, frame
        assert "error" not in frame, frame
        result = frame["result"]
        answers.append([result["success"], result["contentItems"][0]["text"]])
    return "\n" + json.dumps(answers)
