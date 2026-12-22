"""A lead that submits decisions, for tests/fixture-codex: DECIDE_SUBMIT. The
test writes the tool arguments (with `kind`, those of a lookup) to CODEX_HOME/submit.json, outside the chat, so
a quote is only ever the person's when the test put it in the message. The
tool's answers are the final answer, one JSON line."""
import json
import os
import sys
from pathlib import Path

CUE = ("When the person settles how the app or the team will work, what it can do, how its users are "
       "expected to behave, or a standing rule, scope or date, submit it with their words (record_decision):"
       " one decision in one clear sentence, then the reason. What they put off counts too: say it is for "
       "later and what they intend. If they end on a question it is still open; submit it once they settle "
       "it. Not orders for this chat, a corrected fact or your own choice.")


def lead(session, turn, prompt, resumed):
    # What to submit, and nothing about scores. A resumed session was told already.
    assert resumed or CUE in prompt, "decision guidance missing"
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
