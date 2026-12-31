"""The launch form in the fake harnesses. Only turns whose request carries
LAUNCH_FORM come here. Each marker is one line of the request:

- ``LAUNCH_FORM open {json}``: run `sc launch` with that (fixture_marks.launch);
- ``LAUNCH_FORM open64 BASE64`` and ``LAUNCH_FORM say64 BASE64``: the same,
  for words that must not appear in the person's own message;
- ``LAUNCH_FORM say TEXT``: put TEXT in the reply as plain text;
- ``LAUNCH_FORM hand {json}``: run `sc handoff` (src/handoff.rs);
- ``LAUNCH_FORM ask TEXT``: ask the person that first, with the question tool.
What the host refuses stands in the reply.
Every prompt is logged to launch-prompts.jsonl beside the fixture's home."""
import base64
import json
import re
import time

import fixture_marks


def role(prompt):
    found = re.match(r"Subfloor\. Role (\w+)\.", prompt)
    return found.group(1) if found else ""


def final(prompt, request, home, resumed, ask):
    with (home / "launch-prompts.jsonl").open("a") as out:
        print(json.dumps({"at": time.time(), "role": role(prompt), "prompt": prompt, "resumed": resumed}), file=out)
    parts, did = [], []

    def told(done):
        ok, said = done
        did.append(ok)
        if not ok:
            parts.append(said)
        return ok

    lines = [line.split("LAUNCH_FORM ", 1)[1].partition(" ") for line in request.splitlines() if "LAUNCH_FORM " in line]
    # A question to the person comes before anything starts.
    parts += [ask("Question for you: " + text) for what, _, text in lines if what == "ask"]
    for what, _, text in lines:
        if what.endswith("64"):
            what, text = what[:-2], base64.b64decode(text).decode()
        if what == "say":
            parts.append(text)
        elif what == "open":
            told(fixture_marks.launch(json.loads(text)))
        elif what == "hand":
            told(fixture_marks.handoff(json.loads(text)))
    # What the host did can stand for itself.
    return "\n\n".join(parts) or ("" if any(did) else "Nothing to add.")
