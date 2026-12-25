"""An agent that measures, for tests/fixture-codex: a `BENCH {json}` line in
the request says what to leave in the benchmarks folder it was told about and
what to ask the records. Its answer says what it was told and got back."""
import json
import os
import re
import sys
import time
from pathlib import Path


def lead(session, turn, request, prompt):
    order = json.loads(next(line for line in request.splitlines() if line.startswith("BENCH {"))[6:])
    told = re.findall(r"put each result you test or measure in (\S+?)/feature-<number>", prompt)
    assert len(told) <= 1, "A turn is told the folder once at most"
    # A real session remembers what it was told; this one keeps it in its home.
    memory = Path(os.environ["CODEX_HOME"]) / f"fixture-benchmarks-{session}"
    if told:
        memory.write_text(told[0])
    assert memory.exists(), "A session with a shell was told the folder"
    folder = Path(memory.read_text())
    assert (folder / "README.md").read_text().startswith("# Benchmarks"), folder
    for path, text in order.get("write", {}).items():
        (folder / path).parent.mkdir(parents=True, exist_ok=True)
        (folder / path).write_text(text)
    results = []
    for n, (tool, arguments) in enumerate(order.get("call", []), 60):
        sent = time.monotonic()
        print(json.dumps({"id": n, "method": "item/tool/call", "params": {
            "threadId": session, "turnId": turn, "callId": f"bench-{turn}-{n}",
            "namespace": None, "tool": tool, "arguments": arguments}}), flush=True)
        frame = json.loads(sys.stdin.readline())
        assert frame["id"] == n and "result" in frame, frame
        results.append([frame["result"]["success"], frame["result"]["contentItems"][0]["text"],
                        round((time.monotonic() - sent) * 1000)])
    if order.get("fail"):
        print(json.dumps({"method": "turn/completed", "params": {
            "threadId": session, "turnId": turn, "turn": {
                "id": turn, "status": "failed", "error": {"message": "The model gave up."}}}}), flush=True)
        sys.exit(1)
    notes = [line for line in prompt.splitlines() if line.startswith("Not recorded: ")]
    return "\nBENCH " + json.dumps({"folder": str(folder), "told": bool(told), "notes": notes, "results": results})
