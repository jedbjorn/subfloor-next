"""The launch form in the fake harnesses. Only turns whose request carries
LAUNCH_FORM come here. Each marker is one line of the request:

- ``LAUNCH_FORM open {json}``: end the reply with that launch block;
- ``LAUNCH_FORM open64 BASE64`` and ``LAUNCH_FORM say64 BASE64``: the same,
  for words that must not appear in the person's own message;
- ``LAUNCH_FORM say TEXT``: put TEXT in the reply as plain text;
- ``LAUNCH_FORM raw TEXT``: end the reply with a launch block holding TEXT as is;
- ``LAUNCH_FORM echo``: quote the instructions' own format, example block included;
- ``LAUNCH_FORM hand {json}``: end the reply with a handoff block (src/handoff.rs);
- ``LAUNCH_FORM ask TEXT``: end the reply with the question convention.
Every prompt is logged to launch-prompts.jsonl beside the fixture's home."""
import base64
import json
import re
import time


def role(prompt):
    found = re.match(r"Subfloor\. Role (\w+)\.", prompt)
    return found.group(1) if found else ""


def block(text, fence="subfloor-launch"):
    return "```" + fence + "\n" + text + "\n```"


def final(prompt, request, home, resumed):
    with (home / "launch-prompts.jsonl").open("a") as out:
        print(json.dumps({"at": time.time(), "role": role(prompt), "prompt": prompt, "resumed": resumed}), file=out)
    parts, question = [], None
    for line in request.splitlines():
        if "LAUNCH_FORM say " in line:
            parts.append(line.split("LAUNCH_FORM say ", 1)[1])
        elif "LAUNCH_FORM open " in line:
            parts.append(block(json.dumps(json.loads(line.split("LAUNCH_FORM open ", 1)[1]))))
        elif "LAUNCH_FORM hand " in line:
            parts.append(block(json.dumps(json.loads(line.split("LAUNCH_FORM hand ", 1)[1])), "subfloor-handoff"))
        elif "LAUNCH_FORM say64 " in line:
            parts.append(base64.b64decode(line.split("LAUNCH_FORM say64 ", 1)[1]).decode())
        elif "LAUNCH_FORM open64 " in line:
            parts.append(block(base64.b64decode(line.split("LAUNCH_FORM open64 ", 1)[1]).decode()))
        elif "LAUNCH_FORM raw " in line:
            parts.append(block(line.split("LAUNCH_FORM raw ", 1)[1]))
        elif "LAUNCH_FORM echo" in line:
            start = prompt.index("Launch form. ")
            end = prompt.index("DEV builds it. Optional", start)
            parts.append("Here is how the form opens:\n" + prompt[start:end].strip())
        elif "LAUNCH_FORM ask " in line:
            question = "Question for you: " + line.split("LAUNCH_FORM ask ", 1)[1]
    if question:
        parts.append(question)
    return "\n\n".join(parts) or "Nothing to start."
