"""A lead that submits decisions, for tests/fixture-codex: DECIDE_SUBMIT. The
test writes the tool arguments (with `kind`, those of a lookup) to CODEX_HOME/submit.json, outside the chat, so
a quote is only ever the person's when the test put it in the message. The
tool's answers are the final answer, one JSON line."""
import json
import os
import sys
from pathlib import Path

CUES = ("record_decision", "record_preference", "280")


def lead(session, turn, prompt, resumed):
    # What to submit, and nothing about scores. A resumed session was told already.
    assert resumed or all(cue in prompt for cue in CUES), "decision guidance missing"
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


def compile_memory(home, model, prompt):
    """Script the single tool-free turn made through the research lead."""
    with (home / "compilations.jsonl").open("a") as log:
        log.write(json.dumps({"model": model, "prompt": prompt}) + "\n")
    return (home / "compiled.txt").read_text()
