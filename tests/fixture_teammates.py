"""A lead that reads and changes project records, for tests/fixture-codex:
TEAM_TOOLS. The test writes the tool arguments to team.json in CODEX_HOME
(those with `kind` are lookups); what the turn was given and what each tool
answered go to team-seen.json, where the test reads them."""
import json
import os
import sys
from pathlib import Path


def lead(session, turn, prompt):
    home = Path(os.environ["CODEX_HOME"])
    answers = []
    for n, args in enumerate(json.loads((home / "team.json").read_text())):
        tool = "project_records" if "kind" in args or "query" in args else "update_project_record"
        print(json.dumps({"id": 200 + n, "method": "item/tool/call", "params": {
            "threadId": session, "turnId": turn, "callId": f"team-{n}", "namespace": None,
            "tool": tool, "arguments": args}}), flush=True)
        frame = json.loads(sys.stdin.readline())
        assert frame["id"] == 200 + n and "error" not in frame, frame
        result = frame["result"]
        if not result["success"]:
            (home / "team-refused.txt").write_text(f"{args}\n{result}")
            sys.exit(3)
        answers.append(result["contentItems"][0]["text"])
    (home / "team-seen.json").write_text(json.dumps({"prompt": prompt, "answers": answers}))
    return " Looked."
