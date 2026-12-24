#!/usr/bin/env python3
"""Opt-in LIVE check on the real Claude Code CLI: how long a chat's hidden closing turn takes,
and whether "continue" in a new chat makes the agent open the records that were in hand.

Uses a disposable trial server like live_claude.py, a throwaway project and small neutral turns:
per model two turns, the closing turn and "continue".

    python3 tests/live_position.py [--root CHECKOUT] [--port N] [--models sonnet,opus] [--timeout SECONDS]

The records opened are read from the CLI's own session files of these turns, which are removed at
the end. Exit status: 0 the right records were opened each time, 1 otherwise.
"""
import argparse
import json
from pathlib import Path
import os
import re
import shutil
import sys
import time

import live_support as ls


def sessions():
    return Path(os.environ.get("CLAUDE_CONFIG_DIR") or Path.home() / ".claude") / "projects"


def opened(session):
    """The records tool's calls in one session, in order."""
    calls = {}  # By id: the CLI writes a call more than once.
    for file in sessions().glob(f"*/{session}.jsonl"):
        for line in file.read_text().splitlines():
            content = (json.loads(line).get("message") or {}).get("content")
            for part in content if isinstance(content, list) else []:
                if part.get("type") == "tool_use":
                    calls[part["id"]] = (part["name"].removeprefix("mcp__subfloor__"), part["input"])
    return list(calls.values())


def forget(session):
    for file in sessions().glob(f"*/{session}.jsonl"):
        shutil.rmtree(file.with_suffix(""), ignore_errors=True)
        file.unlink()
        if not any(file.parent.iterdir()):
            file.parent.rmdir()


def seed(trial, url):
    """The records in hand, among others that are not."""
    made = {}
    for title, summary, status in (("Export as CSV", "Rows of the totals table as CSV", "next"),
                                   ("Round totals per line", "Each line rounds on its own, then sums", "in_progress"),
                                   ("Dark theme", "Follow the system theme", "next")):
        made[title] = trial.api(url + "/features", {"title": title, "status": status, "summary": summary, "criteria": ""})
    rounding = made["Round totals per line"]
    trial.api(url + "/docs", {"title": "Theme colours", "kind": "doc", "body": "Two palettes.", "feature_id": None})
    spec = trial.api(url + "/docs", {"title": "Rounding rules", "kind": "spec", "feature_id": rounding["id"], "body":
        "Round each line half up to cents.\nDone: positive lines.\nStill open, in this order: negative lines, then zero lines."})
    flag = trial.api(url + "/flags", {"feature_id": rounding["id"], "title": "Negative lines round the wrong way"})
    return rounding["number"], spec["number"], flag["number"]


def round_trip(trial, pid, model, numbers, used):
    selection = {"provider": "claude", "workload": "question", "model": model, "effort": "medium"}
    feature, spec, flag = numbers
    url = f"projects/{pid}"

    def turn(prompt, conversation=None):
        run = trial.run(pid, "ask", prompt, selection, conversation)
        used.append(trial.session(run["id"]))
        # Blocked: it ends with a question for the person, which is a fair way to go on.
        if run["status"] not in ("complete", "blocked"):
            raise ls.Fail(f"{model}: {run['status']} · {ls.failure_message(run)}")
        return run

    first = turn(f"We are working on Feature #{feature} with Spec #{spec}. Open both and say in one sentence what is still open.")
    cid = first["_conversation"]
    turn(f"Good. Next we take the negative lines, see Flag #{flag}. Only confirm in a few words.", cid)
    pressed = time.monotonic()
    trial.api(url + "/new-chat", {"role": "DEV"})
    while True:
        row = trial.sql("SELECT status||'|'||round(extract(epoch FROM finished_at-started_at)::numeric,1)||'|'||cached_input_tokens"
                        "||'|'||input_tokens||'|'||cache_write_input_tokens||'|'||output_tokens||'|'||detail "
                        f"FROM chat_closings WHERE conversation_id='{cid}' AND finished_at IS NOT NULL")
        if row or time.monotonic() - pressed > 130:
            break
        time.sleep(.1)
    ready = time.monotonic() - pressed
    note = trial.sql(f"SELECT body FROM current_states WHERE conversation_id='{cid}'")
    run = turn("continue")
    calls = opened(used[-1])
    read = [c for c in calls if c[0] == "project_records"]
    got = {(c[1].get("kind"), str(c[1].get("number"))) for c in read}
    right = {("feature", str(feature)), ("document", str(spec)), ("flag", str(flag))}
    print(f"\n== {model}\nclosing turn: status|seconds|cache read|input|cache write|output = {row}\n"
          f"pressed to note: {ready:.1f} s\nnote ({len(note or '')} characters):\n{note}\n"
          f"\"continue\" took {run['_seconds']} s, start held {run['context_stats'].get('position')}\n"
          f"records opened: {json.dumps([c[1] for c in read])}\nother tools: {[c[0] for c in calls if c[0] != 'project_records']}\n"
          f"answer: {ls.short(re.sub(chr(10), ' ', run['answer']), 700)}", flush=True)
    return bool(got & right) and not any(kind in ("feature", "document", "flag") and number != "None" and (kind, number) not in right
                                         for kind, number in got)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--root", default=Path(__file__).parent.parent)
    parser.add_argument("--port", type=int)
    parser.add_argument("--models", default="sonnet,opus")
    parser.add_argument("--timeout", type=int, default=240)
    args = parser.parse_args()
    directory = ls.short_tempdir()
    trial = ls.Trial(args.root, args.port or ls.free_port(), directory, timeout=args.timeout,
                     extra_env={"SF_CODEX": "/bin/false", "SF_OPENCODE": "off",  # Claude Code only.
                                "SF_QUESTION_WAIT": "3"})  # Nobody answers here.
    good, used = True, []
    try:
        trial.start()
        for model in args.models.split(","):
            # A project each, so no round sees another's chats.
            repo = directory / f"calculator-{len(list(directory.iterdir()))}"
            ls.git_repo(repo, {"calculator.py": ls.CALCULATOR})
            project = trial.api("projects", {"path": str(repo), "verify": "true"})
            good &= round_trip(trial, project["id"], model, seed(trial, "projects/" + project["id"]), used)
    finally:
        trial.close(ls.Report())
        for session in set(filter(None, used)):
            forget(session)
    print("\nThe right records were opened each time." if good else "\nThe wrong records, or none, were opened.")
    return 0 if good else 1


if __name__ == "__main__":
    sys.exit(main())
