"""A lead that submits decisions, for tests/fixture-codex: DECIDE_SUBMIT. The
test writes the tool arguments to CODEX_HOME/submit.json, outside the chat, so
a quote is only ever the person's when the test put it in the message. The
tool's answers are the final answer, one JSON line."""
import json
import os
import sys
from pathlib import Path

CUE = ("When the person settles something lasting, a direction, scope, date, commitment or standing preference, "
       "submit it with their words (record_decision). Not a corrected fact, a one-off or your own choice.")


def lead(session, turn, prompt, resumed):
    # What to submit, and nothing about scores. A resumed session was told already.
    assert resumed or CUE in prompt, "decision guidance missing"
    assert "Jev" not in prompt and "TypeSafe" not in prompt, prompt
    answers = []
    for n, args in enumerate(json.loads((Path(os.environ["CODEX_HOME"]) / "submit.json").read_text())):
        print(json.dumps({"id": 200 + n, "method": "item/tool/call", "params": {
            "threadId": session, "turnId": turn, "callId": f"decide-{n}", "namespace": None,
            "tool": "update_project_record", "arguments": {"action": "record_decision", **args}}}), flush=True)
        frame = json.loads(sys.stdin.readline())
        assert frame["id"] == 200 + n, frame
        assert "error" not in frame, frame
        result = frame["result"]
        answers.append([result["success"], result["contentItems"][0]["text"]])
    return "\n" + json.dumps(answers)
