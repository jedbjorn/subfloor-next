"""`sf questions` and `sf answer`: what agents ask, answered from a terminal."""
import json
import re
import subprocess
import time

from questions import Person, question


def check(h, project):
    me = Person(h, project)

    def cli(*args, ok=True):
        proc = subprocess.run(["scripts/subfloor", "cli", *args], env=h.env, stdin=subprocess.DEVNULL,
                              capture_output=True, text=True, timeout=10)
        assert (proc.returncode == 0) == ok, (args, proc)
        assert ok or not proc.stdout, proc
        return proc

    def listed():
        rows = json.loads(cli("questions", "--json").stdout)
        assert isinstance(rows, list) and all("number" in row for row in rows), rows
        return rows

    assert cli("questions").stdout.strip() == "Nothing waits for you."
    assert listed() == []
    turn = me.ask("Draft the finance report.", {"questions": [
        question("How should the report open?", "Layout"), question("Which period?", "Period", [{"label": "Last week"}, {"label": "Last month"}]),
        question("Which currency?", "Currency"), question("Who reads it?", "Readers")]})
    h.wait_for(turn, "complete")
    # Scripts get the stored title; a terminal gets one safe line.
    title = "Reçus 水\x1b[2J\u202e\nFriday"
    h.sql(f"UPDATE conversations SET title='{title}' WHERE id='{turn['conversation_id']}'")
    human, machine = cli("questions").stdout, cli("questions", "--json").stdout
    assert json.loads(machine)[0]["chat"] == title
    assert not any(c in human + machine for c in ("\x1b", "\u202e"))
    layout, period, currency, readers = [f"Q{q['number']}" for q in listed()]
    for label in (f"{layout} · {project['name']} · DEV · Reçus 水 [2J Friday", "How should the report open?",
                  "1  Summary first · Lead with the key findings. (recommended)", "2  Last month", f"answer {layout} 1 --comment"):
        assert label in human, (label, human)
    # A member's own questions only, and only choices that exist.
    assert not me.listed(h.USER)
    for args in ((), ("3",), ("0",), ("x",), ("--comment", ""), ("1", "--you-decide"), ("1", "--defer"), ("--you-decide", "--defer")):
        cli("answer", layout, *args, ok=False)
    cli("answer", "Q99999", "1", ok=False)
    cli("answer", "layout", "1", ok=False)
    assert len(listed()) == 4
    # A rewritten question has a new name, and the old one answers nothing.
    h.sql(f"UPDATE questions SET body='How should it end?' WHERE number={layout[1:]}")
    assert f"It is {layout}.2 now" in cli("answer", layout, "2", ok=False).stderr
    assert f"{layout}.2 · " in cli("questions").stdout and len(listed()) == 4
    layout += ".2"
    assert cli("answer", layout, "2", "--comment", "Keep it short").stdout.strip() == "Sent."
    assert cli("answer", period.lower(), "--comment", "From April through June").stdout.strip() == "Sent."
    assert cli("answer", currency, "--you-decide").stdout.strip() == "Sent."
    assert re.fullmatch(r"Put off as flag #\d+\.", cli("answer", readers, "--defer").stdout.strip())
    assert "not open" in cli("answer", layout, "1", ok=False).stderr
    assert listed() == []
    rows = {f"Q{q['number']}": q for q in me.listed()}
    layout = layout.split(".")[0]
    assert (rows[layout]["choice"], rows[layout]["comment"]) == (1, "Keep it short")
    assert rows[period]["comment"] == "From April through June" and rows[currency]["handed_back"]
    assert rows[readers]["status"] == "deferred"
    until = time.monotonic() + 30
    while h.sql("SELECT count(*) FROM question_answers WHERE delivered_at IS NULL") != "0":
        assert time.monotonic() < until
        time.sleep(.1)
    print("✓ sf questions lists what agents ask on safe lines; sf answer chooses, comments, hands back and puts off", flush=True)
