"""A chat's hidden closing turn and the chat after it, in the stand-ins.

A request that contains NOTE {"note": ..., "wait": seconds, "fail": true} END
is what the chat remembers for its closing turn, per native session, as the
real one remembers the conversation. It marks it with `sc position`, and
without one that nothing was in hand.
Every closing turn first tries a tool, which the host must refuse.
"continue" does what a new chat is told: it opens the records in hand."""
import json
from pathlib import Path
import re
import time

import fixture_marks

TASK = "The person opened a new chat, which starts without this conversation."
REFUSED = "No tools in this turn. Run sc position in the shell, and nothing else."
KINDS = {"feature": "feature", "spec": "document", "decision": "decision", "flag": "flag",
         "sprint": "work", "quick fix": "work"}
OPTIONS = {"Sprint": "work", "Quick fix": "work"}


START = "\nWhere you are ("


def without_start(prompt):
    """The prompt without how the chat starts. That names other work by its
    title, and these stand-ins take their steps from words in a prompt."""
    head, start = prompt.split(START, 1)
    return head + start.split("open those records first.\n", 1)[1]


def remember(request, place, session):
    found = re.search(r"NOTE (\{.*?\}) END", request)
    if found:
        (Path(place) / f"fixture-note-{session}").write_text(found.group(1))


def closing(harness, place, session, prompt, call, tools, rules):
    """Mark the note. None when this closing turn fails, else its last words."""
    assert prompt.startswith(TASK) and "Current operator request" not in prompt, prompt
    # The host is read-only, whatever the chat may do.
    for path in ("calculator.py", "closing.txt"):
        try:
            Path(path).open("a").close()
        except OSError:
            continue
        raise AssertionError("a closing turn can write " + path)
    if "project_records" in tools:
        ok, text = call("project_records", {"kind": "feature"})
        assert not ok and text == REFUSED, (ok, text)
    if "sf_question" in tools:
        ok, text = call("sf_question", {"questions": [{"question": "Which?", "options": [{"label": "A"}, {"label": "B"}]}]})
        assert not ok and text == REFUSED, (ok, text)
    kept = Path(place) / f"fixture-note-{session}"
    known = json.loads(kept.read_text()) if kept.exists() else {}
    with (Path(place) / "fixture-closings").open("a") as log:
        log.write(json.dumps({"harness": harness, "session": session, "tools": tools, "rules": rules}) + "\n")
    time.sleep(known.get("wait", 0))
    if known.get("fail"):
        return None
    note = known.get("note")
    records = [w for kind, number in re.findall(r"(Feature|Spec|Decision|Flag|Sprint|Quick fix) #(\d+)", note or "")
               for w in ("--" + OPTIONS.get(kind, kind.lower()), number)]
    ok, said = fixture_marks.act(*(["position", "save", note, *records] if note else ["position", "nothing"]))
    assert ok, said
    return known.get("say", "")


def late(request, call):
    """A turn that works on until the last chat's note comes with a tool answer."""
    if request.strip() != "LATE_TOOL":
        return None
    for _ in range(40):
        ok, text = call("project_records", {"kind": "feature"})
        assert ok, text
        if "Now written down: where your last chat" in text:
            ok, text = call("project_records", {"kind": "feature"})
            assert ok and "Now written down" not in text, text
            return "Late note by tool."
        time.sleep(.5)
    return "No late note."


def goes_on(prompt, request, call):
    """The answer to "continue": what was opened, from the pointers alone."""
    if request.strip() != "continue" or "Where you are (" not in prompt:
        return None
    start = prompt.split("Where you are (", 1)[1]
    if "stopped here (" not in start:
        return "Nothing was in hand."
    note = start.split("stopped here (", 1)[1].split("\n", 1)[1].split("\nWhat those records are now:", 1)[0]
    opened = []
    for kind, number in re.findall(r"(Feature|Spec|Decision|Flag|Sprint|Quick fix) #(\d+)", note):
        ok, text = call("project_records", {"kind": KINDS[kind.lower()], "number": int(number)})
        assert ok, text
        opened.append(text)
    return "Opened " + " | ".join(opened)
