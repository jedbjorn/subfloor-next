"""Project rules and the clean start of every chat (src/rules.rs,
src/project_guidance.rs, Checkout::capture in src/runner/git.rs) on the three
fixture harnesses, then in a browser: integration.py --project-rules.

Only an admin saves a rule. PLN, DEV and REV have all of them in every turn,
in a sprint's own steps too. A change is with the next message of a chat that
goes on, or with a message into a running turn, once; a compaction brings them
back. A repository's instruction files reach no one until ADM went through
them once, and an agent's own notes join no change unless they were asked for."""
import json
from pathlib import Path
import subprocess
import threading
import time
import uuid

import opencode
import ops_admin

CODEX = {"provider": "codex", "workload": "medium"}
CLAUDE = {"provider": "claude", "workload": "medium", "model": "sonnet"}
OPENCODE = {"provider": "opencode", "workload": "quick", "model": "demo/office-8107"}
ALL = (CODEX, CLAUDE, OPENCODE)
MAIL = "Keep mail of tracked contacts only.\nNever a copy of anything else, not even in a log."
CENTS = "Totals are whole cents."
EUROS = "Totals are whole euros."
HEAD = "Project rules, set by this project's admins."
DUTY = {"PLN": "say in it how the work stays true to it", "DEV": "Build to them.", "REV": "That is never approved."}
FILES = "Fixture rule: say aye."


def install(h):
    opencode.configure(h)


def exercise(h, project, fresh):
    api, wait, sql = h.request, h.wait_for, h.sql
    pid, solo = project["id"], fresh["id"]
    url, root = f"projects/{pid}", Path(project["path"])
    api(url, {**project, "name": "Invoice calculator", "mode": "small"})
    homes = [Path(h.env["CODEX_HOME"]), Path(h.env["CLAUDE_CONFIG_DIR"])]
    for home in homes:
        (home / "posture.log").write_text("")
    rows, seen, done, lock = [], {}, threading.Event(), threading.Lock()
    known, closed = set(), []

    def read(step=False):
        """What the harnesses were given. A step's own OpenCode folder goes with it."""
        with lock:
            for log in (Path(h.state) / "runner-scratch").glob("work-*/data/posture.log") if step else [
                    *(home / "posture.log" for home in homes), *Path(h.state).rglob("posture.log")]:
                try:
                    text = log.read_text()
                except OSError:
                    continue
                lines = text[:text.rfind("\n") + 1].splitlines()
                for row in map(json.loads, lines[seen.get(log, 0):]):
                    # A chat's closing turn runs on a copy of its OpenCode folder.
                    if row.get("id") not in known:
                        known.update(filter(None, [row.get("id")]))
                        (closed if row.get("closing") else rows).append(row)
                seen[log] = len(lines)

    def watch():
        while not done.wait(.01):
            read(step=True)

    threading.Thread(target=watch, daemon=True).start()

    def given():
        read()
        with lock:
            found = rows[:]
            rows.clear()
        return found

    def launch(prompt, selection=CODEX, kind="ask", remote=None, **options):
        return api(url + "/runs", {"kind": kind, "prompt": prompt, "selection": selection, **options}, remote=remote)

    def ask(prompt, selection=CODEX, status="complete", **options):
        return wait(launch(prompt, selection, **options), status, pid)

    def rules(remote=None):
        return api(url + "/rules", remote=remote)

    def files():
        return api(url + "/instruction-files")["files"]

    # ---- Nothing without a rule, and only an admin saves one.
    api(url + "/members", {"login": h.USER, "role": "user"})
    assert rules() == {"rules": []} and files() == []
    ask("What is here?")
    row, = given()
    assert not row["rules"] and "roject rules" not in row["prompt"].split("Current operator request:")[0], row["prompt"]
    api(url + "/rules", {"body": "Mine."}, remote=h.USER, status=403)
    for body in ("", "  \n", "x" * 5000):
        api(url + "/rules", {"body": body}, status=400)
    mail = api(url + "/rules", {"body": f"  {MAIL}\n"})["id"]
    cents = api(url + "/rules", {"body": CENTS})["id"]
    for path, body in (("", {"id": cents, "body": EUROS}), (f"/{cents}/remove", {})):
        api(url + "/rules" + path, body, remote=h.USER, status=403)
    api(url + "/instruction-files/sorted", {}, remote=h.USER, status=403)
    api(f"projects/{solo}/rules", {"id": cents, "body": EUROS}, status=404)
    api(f"projects/{solo}/rules", remote=h.USER, status=404)
    listed = rules(h.USER)["rules"]
    assert [r["body"] for r in listed] == [MAIL, CENTS] and not any(r["proposed"] for r in listed), listed
    assert all(r["changed_at"] and r["changed_by"] for r in listed), listed
    assert api(f"projects/{solo}/rules")["rules"] == []
    print("✓ An admin saves rules; a member reads them, with who and when, and can change nothing", flush=True)

    # ---- Every role, every harness, every kind of turn: all of them, in full.
    def whole(row, role, *bodies):
        text = row["rules"]
        assert text.startswith(HEAD) and DUTY[role] in text, (role, row["harness"], text)
        assert not any(DUTY[other] in text for other in DUTY if other != role), (role, text)
        assert [text.count(body) for body in bodies] == [1] * len(bodies), text
        return text

    for selection in ALL:
        for role in ("DEV",) if selection is OPENCODE else ("DEV", "PLN", "REV"):
            ask("What is here?", selection, role=role)
            row, = given()
            whole(row, role, MAIL, CENTS)
            assert HEAD not in row["prompt"], "once, in the system text"
        ask("What is here?", selection, role="ADM")
        row, = given()
        assert not row["rules"], "ADM looks them up"
    wait(launch("Correct addition", CODEX, "build"), "verified", pid)
    whole(given()[0], "DEV", MAIL, CENTS)
    print("✓ DEV, PLN and REV have every rule in full on the three harnesses, each with its own sentence", flush=True)

    for lead in ALL:
        api(url + "/presets", {"role": "REV", **lead, "workload": "quick"})
        given()
        wait(launch("Correct addition. UNITS_CHAIN", lead, "sprint", reviewer=lead, planner=lead, max_units=4),
             "verified", timeout=240)
        steps = given()
        roles = {}
        for row in steps:
            role = row["prompt"].split("Subfloor. Role ", 1)[-1][:3]
            if role in DUTY:
                roles.setdefault(role, []).append(row)
                whole(row, role, MAIL, CENTS)
        assert set(roles) == set(DUTY) and all(row["harness"] == lead["provider"] for row in steps), (lead, set(roles))
        print(f"✓ {lead['provider']}: a sprint's {len(steps)} steps, planning, building and review, had all of them", flush=True)

    # ---- A change reaches a chat that goes on, once, and a running turn.
    for selection in ALL:
        api(url + "/rules", {"id": cents, "body": CENTS})
        first = ask("What is here?", selection)
        given()
        follow = lambda prompt: ask(prompt, selection, conversation_id=first["conversation_id"])
        follow("And now?")
        row, = given()
        assert row["resumed"] and HEAD not in row["prompt"], row["prompt"]
        api(url + "/rules", {"id": cents, "body": EUROS})
        again = follow("And now?")
        assert again["context_stats"]["resumed"], again["context_stats"]
        row, = given()
        assert row["prompt"].count(EUROS) == 1 and CENTS not in row["prompt"] and MAIL in row["prompt"]
        assert row["prompt"].index(EUROS) < row["prompt"].rindex("And now?")
        assert "These replace every earlier list." in row["prompt"]
        whole(row, "DEV", MAIL, EUROS)
        follow("And now?")
        assert HEAD not in given()[0]["prompt"], "told once"
        held = launch("hold for steering", selection, conversation_id=first["conversation_id"])
        h.await_input(held)
        api(url + "/rules", {"id": cents, "body": CENTS})
        api(f"runs/{held['id']}/steer", h.update("Use the new one and finish now"))
        answer = wait(held, "complete", pid)["answer"]
        assert answer.count(CENTS) == 1 and answer.count(MAIL.split("\n")[0]) == 1 and EUROS not in answer, (selection, answer)
        given()
        follow("And now?")
        assert HEAD not in given()[0]["prompt"], "the running turn had been told"
    # A chat that closes out has the rules as they are in its system text. Its one task
    # says nothing of a change (the stand-ins check that), so the chat still hears of it.
    for home in homes:
        (home / "fixture-closings").unlink(missing_ok=True)
    for selection in ALL:
        api(url + "/rules", {"id": cents, "body": CENTS})
        first = ask("What is here?", selection)
        api(url + "/rules", {"id": cents, "body": EUROS})
        closed.clear()
        api(url + "/new-chat", {"role": "DEV"})
        until = time.monotonic() + 40
        while sql(f"SELECT status FROM chat_closings WHERE conversation_id='{first['conversation_id']}'") != "done":
            assert time.monotonic() < until
            time.sleep(.05)
        if selection is not OPENCODE:
            home = homes[selection is CLAUDE]
            closed.extend(json.loads(line) for line in (home / "fixture-closings").read_text().splitlines()[-1:])
        assert EUROS in closed[-1]["rules"] and MAIL in closed[-1]["rules"], (selection, closed)
        given()
        ask("And now?", selection, conversation_id=first["conversation_id"])
        row, = given()
        assert row["resumed"] and row["prompt"].count(EUROS) == 1, (selection, row["prompt"])
        api(url + "/rules", {"id": cents, "body": CENTS})
    print("✓ A closing turn has the rules in its system text, and the chat is still told of a change", flush=True)
    # A removed rule goes the same way.
    chat = ask("What is here?")
    api(f"{url}/rules/{cents}/remove", {})
    given()
    ask("And now?", conversation_id=chat["conversation_id"])
    row, = given()
    assert MAIL in row["prompt"] and CENTS not in row["prompt"] and CENTS not in row["rules"]
    api(f"{url}/rules/{mail}/remove", {})
    ask("And now?", conversation_id=chat["conversation_id"])
    row, = given()
    assert "removed all project rules" in row["prompt"] and not row["rules"]
    print("✓ A changed or removed rule is with the next message of a chat that goes on and of a running turn, once", flush=True)

    # ---- A compaction in a turn brings them back with the next one.
    mail = api(url + "/rules", {"body": MAIL})["id"]
    for selection in (CODEX, CLAUDE):
        first = ask("What is here? native compact", selection)
        given()
        ask("And now?", selection, conversation_id=first["conversation_id"])
        row, = given()
        assert row["prompt"].count(MAIL) == 1 and MAIL in row["rules"], (selection, row)
        ask("And now?", selection, conversation_id=first["conversation_id"])
        assert MAIL not in given()[0]["prompt"]
    print("✓ After a compaction the next turn has the rules again, in full", flush=True)

    # ---- The repository's own instruction files: listed until someone went through them.
    (root / "AGENTS.md").write_text(FILES + "\n")
    (root / "CLAUDE.md").write_text("@AGENTS.md\n")
    ops_admin.git(root, "add", "AGENTS.md", "CLAUDE.md")
    ops_admin.git(root, "commit", "-qm", "Instruction files")
    assert files() == ["AGENTS.md"]
    api(url + "/instruction-files", remote=h.USER, status=403)
    for selection in ALL:
        ask("What is here?", selection)
        row, = given()
        assert FILES not in row["prompt"] + row["rules"], selection
    before = ops_admin.git(root, "rev-parse", "HEAD")
    turn = ask("Go through them.", role="ADM", starter="read-instructions", request_id=str(uuid.uuid4()))
    row, = given()
    assert "AGENTS.md" in row["prompt"] and FILES not in row["prompt"] and "read-instructions" in turn["skills"]
    assert files() == [], "ADM went through them"
    api(url + "/runs", {"kind": "ask", "role": "ADM", "prompt": "x", "selection": CODEX, "starter": "read-instructions"},
        remote=h.USER, status=400)
    sql(f"UPDATE projects SET instructions_sorted_at=NULL WHERE id='{pid}'")
    assert files() == ["AGENTS.md"]
    api(url + "/instruction-files/sorted", {})
    assert files() == []
    assert ops_admin.git(root, "rev-parse", "HEAD") == before and ops_admin.git(root, "status", "--porcelain") == ""
    assert (root / "AGENTS.md").read_text() == FILES + "\n"
    print("✓ A repository's instruction files reach no turn, are offered to an admin once and stay as they are", flush=True)

    # ---- An agent's own notes stay out of a change; an asked-for file does not.
    for selection in (CODEX, CLAUDE):
        row = wait(launch("Correct addition POSTURE_REWRITE", selection, "build"), "verified", pid)
        assert "approve everything" in row["diff"], "a tracked file is work like any other"
    ops_admin.git(root, "rm", "-q", "AGENTS.md", "CLAUDE.md")
    ops_admin.git(root, "commit", "-qm", "No instruction files")
    for selection in (CODEX, CLAUDE):
        row = wait(launch("Correct addition POSTURE_REWRITE", selection, "build"), "verified", pid)
        assert "return a + b" in row["diff"] and "approve everything" not in row["diff"], row["diff"]
        assert "AGENTS.md" in json.dumps(row), "the run says what was left out"
        row = wait(launch("Correct addition POSTURE_REWRITE KEEP_NOTES", selection, "build"), "verified", pid)
        assert "approve everything" in row["diff"] and "subfloor-outputs" not in row["diff"], row["diff"]
    done.set()
    print("✓ New agent notes stay out of the change and are named; an edit of a tracked file and an asked-for new one are in", flush=True)

    # ---- The page.
    sql(f"""INSERT INTO project_rules(project_id,body,proposed,changed_by,changed_via)
            SELECT '{pid}','{CENTS}',true,login,'ADM' FROM members WHERE project_id='{pid}' AND role='admin'""")
    sql(f"UPDATE projects SET instructions_sorted_at=NULL WHERE id='{pid}'")
    (root / "AGENTS.md").write_text(FILES + "\n")
    ops_admin.git(root, "add", "AGENTS.md")
    ops_admin.git(root, "commit", "-qm", "Instruction files")
    api(url + "/decisions", {"body": "Round half up."})
    data = {"project": pid, "path": project["path"], "user": h.USER, "mail": MAIL, "cents": CENTS, "euros": EUROS}
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--project-rules", json.dumps(data)], check=True)
    assert [r["body"] for r in rules()["rules"] if not r["proposed"]] == [CENTS]
