"""An agent that measures, for tests/fixture-codex: a `BENCH {json}` line in
the request says what to save with `sc benchmark save` and what to ask the
records. A turn from before that command has a benchmarks folder and leaves
what it is to `write` there. The answer says what it was told and got back."""
import json
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path


def lead(session, turn, request, prompt):
    order = json.loads(next(line for line in request.splitlines() if line.startswith("BENCH {"))[6:])
    told = prompt.count("sc benchmark save FILE [")
    assert told <= 1, "A turn is told of it once at most"
    folders = [f for f in (Path("/tmp/.subfloor-benchmarks"), Path("benchmarks")) if f.is_dir()]
    save = list(order.get("save", []))
    for path, text in order.get("write", {}).items():
        if folders:
            assert (folders[0] / "README.md").read_text().startswith("# Benchmarks"), folders
            (folders[0] / path).parent.mkdir(parents=True, exist_ok=True)
            (folders[0] / path).write_text(text)
        else:
            *above, name = path.split("/")
            save.append([name, text, *(w for option, folder in zip(("--feature", "--spec"), above)
                                       for w in (option, re.search(r"\d+", folder).group()))])
    saved = []
    for name, text, *options in save:
        with tempfile.TemporaryDirectory() as made:
            Path(made, name).write_text(text)
            done = subprocess.run(["sc", "benchmark", "save", str(Path(made, name)), *options],
                                  capture_output=True, text=True, timeout=60)
        saved.append([done.returncode == 0, (done.stdout or done.stderr).strip()])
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
    notes = [line for line in prompt.splitlines() if line.startswith("Not recorded as benchmarks: ")]
    return "\nBENCH " + json.dumps({"folder": str(folders[0]) if folders else None, "told": bool(told), "notes": notes, "saved": saved,
                                     "results": results})
