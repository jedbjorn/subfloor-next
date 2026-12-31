"""A lead asking the person with `sf_question`, for all three harness
fixtures. `call(tool, args)` returns (ok, text).

The operator request can carry `SF_ASK {"steps": [...]} END`. A step is the
arguments of one call, or {"await": path} to go on when that file is there.
With "dev": true only the first editing step of reviewed work asks, and with
"repair": true each repair too; "unit" names the one unit that asks. A request named in asks.json of the harness's
home does the same without a word of it in the chat.
A final answer with a line `Question for you: ...` asks it that way too, so
older scripts keep their words."""
import json
import os
from pathlib import Path
import re
import time

TOOL = "sf_question"
CHAT = "ask with sf_question and go on: it returns at once"
STEP = "You can ask the person with sf_question when a choice is theirs."
SIGN_IN = "then run sc work stop"


def without(names, prompt, fresh, prefix=""):
    """The offered tools before `sf_question`, which is the very last. It comes
    exactly with its guidance; a resumed session got that on its first turn."""
    offered = names[-1:] == [prefix + TOOL]
    if fresh:
        assert offered == (CHAT in prompt or STEP in prompt), (names, prompt[:120])
    return names[:-1] if offered else names


def lead(request, prompt, call):
    kept = Path(os.environ.get("CODEX_HOME") or os.environ.get("CLAUDE_CONFIG_DIR") or ".", "asks.json")
    # Whole on one line; a title cuts it short, and a step's JSON quotes it.
    whole = re.search(r"SF_ASK (\{.*?\}) END", request)
    if whole:
        script = whole[1]
        script = json.loads(json.loads(f'"{script}"') if script.startswith('{\\"') else script)
    else:
        named = json.loads(kept.read_text()) if kept.is_file() else {}
        script = next((s for r, s in named.items() if r == request.strip() or (s.get("dev") and r in request)), None)
        if not script:
            return ""
    repair = "One authorized repair." in prompt[:120]
    if script.get("dev") and ("Role DEV" not in prompt[:80] or (repair and not script.get("repair"))):
        return ""
    assigned = prompt.split("\nAssigned unit: ")[1:]
    if assigned and script.get("unit", "") not in assigned[-1].splitlines()[0]:
        return ""
    said = []
    for step in script["steps"]:
        if "await" in step:
            until = time.monotonic() + 30
            while not Path(step["await"]).exists() and time.monotonic() < until:
                time.sleep(.05)
            continue
        ok, text = call(TOOL, step)
        said.append(("" if ok else "Refused: ") + text)
    return " Asked: " + " | ".join(said)


def put(answer, prompt, offered, call):
    """Asks the marked line with the tool, and leaves it out of the reply. DEV
    in reviewed work marks it with sc instead."""
    found = re.search(r"\n*^Question for you: (.+)$", answer, re.M)
    reviewed = any(t in prompt for t in (STEP, SIGN_IN, "Task type sprint.", "\nAssigned unit: ", "\nSprint unit: {", "One authorized repair."))
    # "repeat context" gives the prompt back: a question in it is an old one.
    if answer.startswith(prompt[:200]):
        return answer
    if reviewed and SIGN_IN in prompt:
        import fixture_marks
        return fixture_marks.work(answer)
    if not found or not offered or reviewed:
        return answer
    ok, text = call(TOOL, {"questions": [{"question": found[1], "options": [
        {"label": "Yes", "recommended": True}, {"label": "No"}]}]})
    assert ok, text
    return (answer[:found.start()] + answer[found.end():]).strip() or "I asked you beside the chat."
