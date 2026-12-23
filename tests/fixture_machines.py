"""A lead using the machine tools, for all three harness fixtures. The
operator request carries `MACHINES {"steps": [...], "out": folder} END`; each
step is a tool call, a local shell command or a file to leave or wait for.
Every result goes to <out>/steps.json where the harness can write it, and
into the final answer."""
import base64
import json
from pathlib import Path
import re
import subprocess
import time

def told(content):
    """A result's text, then how large each picture with it is."""
    text = content[0]["text"]
    for part in content[1:]:
        if part["type"] == "inputImage":
            head, data = part["imageUrl"].split(",", 1)
            kind = head.removeprefix("data:").removesuffix(";base64")
        else:
            assert part["type"] == "image", part["type"]
            kind, data = part["mimeType"], part["data"]
        assert kind == ("image/jpeg" if data.startswith("/9j/") else "image/png"), kind
        text += f" [picture of {len(base64.b64decode(data, validate=True))} bytes]"
    return text


def lead(request, call, forge=None):
    """`call(tool, args, call_id)` returns (ok, text). `forge(tool, args)`
    sends one as another turn's and returns the host's error."""
    if "MACHINES {" not in request:
        return ""
    script = json.loads(request.split("MACHINES ", 1)[1].split(" END", 1)[0])
    out = Path(script.get("out", "/nonexistent"))
    results, last = [], None
    for step in script["steps"]:
        if "tool" in step:
            args = {k: last if v == "$last" else v for k, v in step["args"].items()}
            if step.get("forge"):
                results.append(forge(step["tool"], args))
                continue
            ok, text = call(step["tool"], args, step.get("call"))
            found = re.search(r"[Cc]ommand (\d+)", text.split("\nOutput", 1)[0])
            last = int(found[1]) if found else last
            results.append([ok, text])
        elif "shell" in step:
            done = subprocess.run(["/bin/bash", "-c", step["shell"]], capture_output=True, text=True, timeout=60)
            results.append(done.stdout + done.stderr)
        elif "mark" in step:
            (out / step["mark"]).touch()
        elif "await" in step:
            until = time.monotonic() + 30
            while not (out / step["await"]).exists() and time.monotonic() < until:
                time.sleep(.05)
        if out.is_dir():
            (out / "steps.json").write_text(json.dumps(results))
    return " Machines " + json.dumps(results)
