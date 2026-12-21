"""Private live questions via the packaged CLI and isolated provider fixtures."""
import json
from pathlib import Path
import re
import subprocess
import time
import uuid

from questions import ASK, PROMPT, choice, custom, path, response


def check(h, project):
    pid = project["id"]
    url = "projects/" + pid

    def cli(*args, text="", ok=True):
        proc = subprocess.run(["scripts/subfloor", "cli", *args], env=h.env, input=text,
                              capture_output=True, text=True, timeout=10)
        assert (proc.returncode == 0) == ok, (args, proc)
        if not ok:
            assert not proc.stdout, proc
        if text.strip():
            assert text.strip() not in proc.stdout + proc.stderr
        return proc

    def pending(turn):
        h.await_input(turn, lambda row: any(q["status"] == "pending" for q in row["questions"]))
        proc = cli("questions", "--json")
        batch, = json.loads(proc.stdout)
        assert batch["run_id"] == turn["id"] and batch["status"] == "pending"
        assert batch["server_ms"] < batch["expires_ms"] and not batch["answers"]
        assert not {"invocation", "session_key", "grant_id", "request_key"}.intersection(batch)
        return ("answer", batch["run_id"], batch["id"])

    def submit(command, *args, text=""):
        proc = cli(*command, *args, text=text)
        assert json.loads(proc.stdout) == {"id": command[2], "status": "submitted"}
        key = re.search(r"--request-id (\S+)", proc.stderr)[1]
        assert uuid.UUID(key).int
        return ("--request-id", key)

    def done(turn, status, expected, result="complete"):
        row = h.wait_for(turn, result)
        question, = row["questions"]
        assert question["status"] == status and question["answers"] == expected
        assert not row["inputs"] and not json.loads(cli("questions", "--json").stdout)
        assert h.sql(f"SELECT count(*) FROM runs WHERE conversation_id='{turn['conversation_id']}'") == "1"
        assert h.sql(f"SELECT count(*) FROM model_usage WHERE run_id='{turn['id']}'") == "1"

    assert cli("questions").stdout.strip() == "No live questions."
    assert not json.loads(cli("questions", "--json").stdout)
    h.request(url + "/features", {"title": "Weekly report", "status": "next"})
    turn = h.cli("run", pid, "build", "Improve totals\n" + ASK + " and a date range", "--feature", "#1")
    command = pending(turn)
    # The CLI must preserve the stored title for scripts while treating it
    # as a single safe label in terminal output.
    title = "Reçus 水\x1b[2J\u202e\nFriday"
    h.sql(f"UPDATE conversations SET title='{title}' WHERE id='{turn['conversation_id']}'")
    human = cli("questions").stdout
    machine = cli("questions", "--json").stdout
    assert json.loads(machine)[0]["title"] == title
    assert not any(c in human + machine for c in ("\x1b", "\u202e"))
    for label in (project["name"], "DEV (codex)", "s left", "Reçus 水 [2J Friday",
                  "Build #1 · Improve totals", "Feature #1 · Weekly report", "Layout", PROMPT,
                  "1  Summary first", "Lead with the key findings.", "2  Last month",
                  "Date range", "Which period should it cover?", " ".join(command), "--skip", "no permissions"):
        assert label in human, (label, human)
    assert "Grant access" not in human and "api_key" not in human
    assert not h.request("questions", remote=h.USER)
    for args in ((), ("1",), ("1", "3"), ("1", "0"), ("1", "1,2"), ("1", "1,1"),
                 ("1", "2", "--skip"), ("--permission",), ("--secret",), ("1", "typed-in-argv")):
        cli(*command, *args, ok=False)
    for line in ("", " \r\n", "x\tvalue\n", "水" * 1366):
        cli(*command, "1", "-", text=line, ok=False)
    assert pending(turn) == command
    typed = "From April through June"
    key = submit(command, "2", "-", text=typed + "\r\n")
    done(turn, "sent", [choice(1), custom(typed)], "verified")
    retry = cli(*command, "2", "-", *key, text=typed)
    assert json.loads(retry.stdout) == {"id": command[2], "status": "sent"}
    cli(*command, "2", "-", *key, text="Different reply", ok=False)
    cli(*command, "--skip", *key, ok=False)
    print("✓ Numbered Build and feature, safe labels, private stdin and exact same-run retry", flush=True)

    turn = h.cli("run", pid, "ask", "Choose report sections", "--provider", "claude", "--model", "sonnet")
    command = pending(turn)
    human = cli("questions").stdout
    assert "Overview" in human and "Trends" in human and "1–3" in human
    submit(command, "2,1,-", text="Next steps\n")
    done(turn, "sent", [{"choices": [1, 0], "text": "Next steps"}])

    turn = h.cli("run", pid, "ask", ASK + " and a date range")
    command = pending(turn)
    key = submit(command, "--skip")
    done(turn, "skipped", None)
    assert json.loads(cli(*command, "--skip", *key).stdout)["status"] == "skipped"

    turn = h.cli("run", pid, "ask", ASK + " for a moment")
    command = pending(turn)
    done(turn, "expired", None, "blocked")
    cli(*command, "1", ok=False)
    cli(*command, "--skip", ok=False)
    assert not json.loads(cli("questions", "--json").stdout)
    terminal, = h.request("check-in")["questions"]
    assert terminal["id"] == turn["id"] and "live_question_id" not in terminal
    print("✓ Multi-select and typed text, whole-batch skip and expiry without a new assignment", flush=True)

    # A browser can answer a CLI-launched question. The CLI must lose that
    # race, and must never list or answer a different member's live question.
    turn = h.cli("run", pid, "ask", ASK)
    command = pending(turn)
    batch, = h.request("questions")
    h.request(path(batch), response(choice(0)))
    cli(*command, "2", ok=False)
    done(turn, "sent", [choice(0)])
    (Path(h.request("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    guest = h.request(url + "/runs", {"kind": "ask", "prompt": ASK}, remote=h.USER)
    until = time.monotonic() + 10
    while not (rows := h.request("questions", remote=h.USER)):
        assert time.monotonic() < until, guest
        time.sleep(.05)
    batch, = rows
    assert not json.loads(cli("questions", "--json").stdout)
    cli("answer", guest["id"], batch["id"], "1", ok=False)
    h.request(path(batch), response(choice(1)), remote=h.USER)
    while True:
        row, = h.request("state?conversation=" + guest["conversation_id"], remote=h.USER)["runs"]
        if row["status"] == "complete":
            break
        assert time.monotonic() < until, row
        time.sleep(.05)
    assert row["questions"][0]["answers"] == [choice(1)]
    print("✓ Browser answer won the race and another member's questions stayed private", flush=True)
