"""Role messages in the fake harnesses. Only turns whose prompt carries
ROLE_MSG come here. The operator's request or the received message says what
to do:

- ``ROLE_MSG send {json}``: run `sc message` with that (one per line);
- ``ROLE_MSG say TEXT``: put TEXT in the reply as plain text;
- ``ROLE_MSG twice``: run every `sc message` a second time, as after a lost answer;
- ``ROLE_MSG ops [ops]``: DevOps runs these operations in this turn; a
  ``"to":"@Name"`` names the project by its display name;
- in a received message: ``ROLE_MSG late`` answers once ``msg-late`` is there, ``ROLE_MSG answer`` answers plainly (the host sends
  it back as a reply), ``ROLE_MSG done`` marks the task done, ``ROLE_MSG question`` asks the person, ``ROLE_MSG reply``
  tries to wake the sender twice, and ``ROLE_MSG fanout A B``
  (DevOps) writes to the admins of projects A and B.
Every prompt is logged to msg-prompts.jsonl beside the fixture's home."""
import json
import re
import time

import fixture_marks

LABEL = "Current role message (from a role, not the operator):\n"


def role(prompt):
    found = re.match(r"Subfloor\. Role (\w+)\.", prompt)
    return found.group(1) if found else ""


def told(done):
    """What the host refused, for the reply."""
    ok, said = done
    return [] if ok else [said]


def handle(prompt, name):
    # The picture's keys are sorted: name, path, project.
    found = re.findall('"name":' + re.escape(json.dumps(name)) + r',"path":"(?:[^"\\]|\\.)*","project":"(p[0-9a-f]+)"', prompt)
    return found[-1] if found else "p-unknown"


def thread(text):
    return re.search(r"thread ([0-9a-f-]{36})", text).group(1)


def ops(prompt, text, woken):
    plan = []
    for line in text.splitlines():
        if "ROLE_MSG ops " in line:
            plan = json.loads(line.split("ROLE_MSG ops ", 1)[1])
    fanout = re.search(r"ROLE_MSG fanout (\S+) (\S+)", text)
    if woken and "ROLE_MSG reply" in text:
        plan = [{"action": "message", "thread": thread(text), "kind": "request", "body": "Ops on thread"},
                {"action": "message", "to": "@Calculator", "kind": "escalation", "body": "Ops new thread"},
                {"action": "message", "to": "@fresh", "kind": "request", "body": "Other project\nROLE_MSG answer"}]
    elif woken and fanout:
        body = "The shared runner image changed; rebuild your dev check once.\nROLE_MSG answer"
        plan = [{"action": "message", "to": "@" + name, "kind": "escalation", "body": body}
                for name in fanout.groups()]
    refused = []
    for op in plan:
        if str(op.get("to", "")).startswith("@"):
            op["to"] = handle(prompt, op["to"][1:])
        refused += told(fixture_marks.ops(op))
    if woken and "ROLE_MSG question" in text:
        return "Question for you: May I pause Builder for both projects?"
    if woken and "ROLE_MSG answer" in text:
        return "Use the shared runner image from yesterday."
    return "\n\n".join(refused) or "Done."


def final(prompt, request, home):
    try:
        return answer(prompt, request, home)
    except Exception:
        import traceback
        with (home / "msg-errors.log").open("a") as out:
            traceback.print_exc(file=out)
        raise


def answer(prompt, request, home):
    with (home / "msg-prompts.jsonl").open("a") as out:
        print(json.dumps({"role": role(prompt), "prompt": prompt}), file=out)
    woken = LABEL in prompt
    text = request
    if woken:
        # The message's first line names its thread; the context lines after
        # it quote the sender's chat title, so markers come from the body.
        head, _, body = prompt.split(LABEL)[-1].partition("\n\n")
        text = head.splitlines()[0] + "\n" + body
    if role(prompt) == "OPS":
        return ops(prompt, text, woken)
    parts, did = [], []

    def act(done):
        did.append(done[0])
        parts.extend(told(done))

    if woken and "ROLE_MSG late" in text:
        # Answers while an update of the person is on its way.
        (home / "msg-late.started").touch()
        while not (home / "msg-late").exists():
            time.sleep(.1)
        parts.append("Use image #8.")
    for line in text.splitlines():
        if "ROLE_MSG say " in line:
            parts.append(line.split("ROLE_MSG say ", 1)[1])
    if woken and "ROLE_MSG reply" in text:
        act(fixture_marks.message({"thread": thread(text), "kind": "escalation", "body": "ADM on thread"}))
        act(fixture_marks.message({"to": "DevOps", "kind": "request", "body": "ADM new thread"}))
    elif woken and "ROLE_MSG question" in text:
        parts.append("Question for you: Which runner image should DEV use?")
    elif woken and "ROLE_MSG answer" in text:
        parts.append("Use the fixture runner image #7.")
    if woken and "ROLE_MSG done" in text:
        act(fixture_marks.act("message", "done", "Rebuilt with image #7."))
    for line in text.splitlines():
        if "ROLE_MSG send " in line:
            if "@VAULT_ECHO@" in line:
                # The exposure suite: a made-up value the test wrote beside the fixture.
                line = line.replace("@VAULT_ECHO@", (home / "vault-echo").read_text().split()[0])
            what = json.loads(line.split("ROLE_MSG send ", 1)[1])
            act(fixture_marks.message(what))
            if "ROLE_MSG twice" in text:
                ok, said = fixture_marks.message(what)
                assert ok and said.startswith("Not run a second time"), said
    # What the host did can stand for itself.
    return "\n\n".join(parts) or ("" if any(did) else "Nothing to send.")
