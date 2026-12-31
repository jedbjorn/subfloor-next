"""A lead that files decisions and preferences, for tests/fixture-codex:
DECIDE_SUBMIT. The test writes the tool arguments (with `kind`, those of a
lookup) to CODEX_HOME/submit.json, outside the chat, so what the person said
is only ever what the test put in the message. The tool's answers are the
final answer, one JSON line."""
import json
import os
import sys
import time
from pathlib import Path

CUES = ("record_decision", "record_preference", "280", "the app attaches what they said")
GONE = ("Quote their exact words", "admin approval", "words (")


def lead(session, turn, prompt, resumed):
    # What to file, and nothing about a quote or an approval. A resumed session was told already.
    assert resumed or all(cue in prompt for cue in CUES), "decision guidance missing"
    assert resumed or not any(text in prompt for text in GONE), "earlier decision guidance"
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


def compile_memory(home, model, prompt, schema):
    """The writer: the single tool-free turn made through the research lead.
    The test scripts it in CODEX_HOME/writer.json: `rules`, each with `has` (a
    text the prompt holds), `answers` (one for each call that fits, the last
    one from there on) and `delay` in seconds or "hold"; the first rule that fits
    answers: its lines, or SEPARATE when it says that what it was asked for
    does not fit. The answer goes out in the shape the host asked for. Every
    call is logged with what it answered. With no script, or no rule that
    fits, the turn fails."""
    assert schema["required"] == ["separate", "lines"] and schema["additionalProperties"] is False, schema
    script = json.loads((home / "writer.json").read_text())
    counts = home / "writer-counts.json"
    seen = json.loads(counts.read_text()) if counts.exists() else {}
    n, rule = next((n, r) for n, r in enumerate(script["rules"]) if r["has"] in prompt)
    answer = rule["answers"][min(seen.get(str(n), 0), len(rule["answers"]) - 1)]
    seen[str(n)] = seen.get(str(n), 0) + 1
    counts.write_text(json.dumps(seen))
    with (home / "compilations.jsonl").open("a") as log:
        log.write(json.dumps({"model": model, "prompt": prompt, "answer": answer}) + "\n")
    if rule.get("delay") == "hold":
        deadline = time.monotonic() + 45
        while not (home / "writer-release").exists():
            assert time.monotonic() < deadline, "test did not release the held writer"
            time.sleep(.05)
    else:
        time.sleep(rule.get("delay", 0))
    lines = [] if answer == "SEPARATE" else [line.removeprefix("- ") for line in answer.split("\n")]
    return json.dumps({"separate": answer == "SEPARATE", "lines": lines})
