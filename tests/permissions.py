"""Command access (src/commands.rs) on the three fixture harnesses: each mode
launches with its settings, a stopped command becomes a Check in question
whose Allow and Deny do the right thing, Ask stays read-only, the mask holds
in Full access, a project follows or overrides the server default, YOLO work
(the test seam) forces Full access, and a mode change hands a native session
off once."""
import json
from pathlib import Path
import time

CLAUDE = {"provider": "claude", "workload": "medium", "model": "sonnet"}
CODEX = {"provider": "codex", "workload": "medium"}
OPENCODE = {"provider": "opencode", "workload": "quick", "model": "demo/office-8107"}


def check(h, project, fresh):
    api, wait = h.request, h.wait_for
    pid = project["id"]
    url = f"projects/{pid}"
    home = Path(h.env["HOME"])
    # The suite plants sample credential files under HOME: only ever the
    # disposable temporary home integration.py made for isolated suites.
    import tempfile
    assert home.parent == Path(tempfile.gettempdir()) and home.name.startswith("subfloor-"), home
    claude_log = Path(h.env["CLAUDE_CONFIG_DIR"]) / "permissions.log"
    codex_log = Path(h.env["CODEX_HOME"]) / "permissions.log"

    def current():
        return next(p for p in api("state?project=" + pid)["projects"] if p["id"] == pid)

    def choose(mode):
        api(url, {**current(), "commands": mode})
        assert current()["commands"] == mode

    def server(mode):
        assert api("server/commands", {"mode": mode}) == {"mode": mode}
        assert api("state")["commands_default"] == mode

    def launch(prompt, selection, kind="build", **options):
        return api(url + "/runs", {"kind": kind, "prompt": prompt, "selection": selection, **options})

    def last(log):
        return json.loads(log.read_text().splitlines()[-1])

    def question(turn, text):
        until = time.monotonic() + 20
        while time.monotonic() < until:
            for batch in api("questions"):
                if batch["run_id"] == turn["id"]:
                    field, = batch["fields"]
                    assert field["question"] == text, field
                    assert [o["label"] for o in field["options"]] == ["Allow", "Deny"]
                    assert field["custom"] is False and field["max"] == 1
                    return batch
            time.sleep(.1)
        raise AssertionError(f"no question for {turn}")

    def answer(turn, batch, allow):
        api(f"runs/{turn['id']}/questions/{batch['id']}",
            {"id": h.update("")["id"], "answers": [{"choices": [0 if allow else 1], "text": ""}]})

    # ---- Defaults and who may change them
    assert api("state")["commands_default"] == "approve"
    assert current()["commands"] is None
    assert api("server/commands") == {"mode": "approve"}
    api("server/commands", remote=h.USER, status=403)
    api("server/commands", {"mode": "full"}, remote=h.USER, status=403)
    api("server/commands", {"mode": "yolo"}, status=400)
    api(url, {**current(), "commands": "yolo"}, status=400)
    print("✓ Existing installs default to Approve for me; only the owner sets the server default", flush=True)

    # ---- Approve for me on Claude Code: auto mode with the shell. A command
    # its reviewer stopped goes to Check in; Allow lets it run, Deny does not.
    for allow in (True, False):
        turn = launch("Correct addition PERM_STOPPED", CLAUDE)
        batch = question(turn, "Claude Code wants to run: git push --force origin main (Untrusted content)")
        assert api("check-in")["totals"]["questions"] >= 1
        answer(turn, batch, allow)
        row = wait(turn, "verified", timeout=60)
        assert row["commands"] == {"mode": "approve", "source": "server"}, row["commands"]
        assert row["answer"].endswith(" Pushed after approval." if allow else " Finished without the push."), row["answer"]
        logged = last(claude_log)
        assert logged["mode"] == "auto" and logged["allow"] == [], logged
        assert logged["tools"].split(",")[:6] == ["Read", "Glob", "Grep", "Edit", "Write", "Bash"], logged
    # A permission prompt the CLI holds (restricted mode asks before writes
    # to Git and tool files) waits for the person's answer.
    for allow in (True, False):
        turn = launch("Correct addition PERM_HELD", CLAUDE)
        batch = question(turn, f"Claude Code wants to run: edit {Path(h.state) / 'worktrees' / turn['conversation_id'] / 'held.txt'}")
        answer(turn, batch, allow)
        row = wait(turn, "verified", timeout=60)
        assert row["answer"].endswith(" Edited after approval." if allow else " Edit refused."), row["answer"]
    print("✓ Claude Code Approve for me: auto mode, stopped commands and held prompts asked in Check in", flush=True)

    # ---- Approve for me on Codex: workspace-write, approvals on request
    # through the auto reviewer; a request that reaches the host is asked.
    for allow in (True, False):
        turn = launch("Correct addition PERM_APPROVAL", CODEX)
        batch = question(turn, "Codex wants to run: git push --force origin main (Writes outside the sandbox)")
        answer(turn, batch, allow)
        row = wait(turn, "verified", timeout=60)
        assert row["answer"].endswith(" Approval accept." if allow else " Approval decline."), row["answer"]
        assert last(codex_log) == {"harness": "codex", "approval": "on-request", "sandbox": "workspace-write",
                                   "reviewer": "auto_review"}
    print("✓ Codex Approve for me: workspace-write, on-request, auto reviewer, approvals asked in Check in", flush=True)

    # ---- Approve for me on OpenCode: the shell with OpenCode's own asks.
    # A refusal ends the prompt; the host's next prompt says what was refused.
    turn = launch("Correct addition PERM_POSTURE PERM_OUTSIDE", OPENCODE)
    batch = question(turn, "OpenCode wants to run: external_directory /etc")
    answer(turn, batch, False)
    row = wait(turn, "verified", timeout=60)
    assert "Posture approve." in row["answer"] and "Finished without the outside read." in row["answer"], row["answer"]
    turn = launch("Correct addition PERM_OUTSIDE", OPENCODE)
    answer(turn, question(turn, "OpenCode wants to run: external_directory /etc"), True)
    assert "Read outside after approval." in wait(turn, "verified", timeout=60)["answer"]
    print("✓ OpenCode Approve for me: shell on, its own asks put to the person, refusal followed up", flush=True)

    # ---- Full access on the project: no approvals, no harness sandbox, the
    # mask still hides credentials from the harness and its shell.
    ssh = home / ".ssh"
    gh = home / ".config" / "gh"
    planted = {ssh / "id_fixture": "ssh-" + "fixture-private", gh / "hosts.yml": "oauth_" + "token: fixture",
               home / ".netrc": "machine example.test password " + "fixture", home / "visible.txt": "plain"}
    for path, text in planted.items():
        assert not path.exists(), path  # never overwrite anything
        path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        path.write_text(text)
    key = next(Path(h.state).rglob("vault.key"))
    masked = [ssh / "id_fixture", gh / "hosts.yml", home / ".netrc", key]
    marker = "PERM_MASK " + " ".join(map(str, masked + [home / "visible.txt"])) + " PERM_END"
    expected = " Mask " + " ".join(f"{p}=hidden" for p in masked) + f" {home / 'visible.txt'}=SEEN:plain."

    seen = {}

    def full_access(source):
        row = wait(launch("Correct addition " + marker, CLAUDE), "verified", timeout=60)
        seen[source] = row["conversation_id"]
        assert row["commands"] == {"mode": "full", "source": source}, row["commands"]
        assert row["answer"].endswith(expected), row["answer"]
        logged = last(claude_log)
        assert logged["mode"] == "dontAsk" and logged["allow"] == ["Bash", "Edit", "Write"], logged
        assert "Bash" in logged["tools"].split(","), logged
        row = wait(launch("Correct addition " + marker, CODEX), "verified", timeout=60)
        assert row["answer"].endswith(expected), row["answer"]
        assert last(codex_log) == {"harness": "codex", "approval": "never", "sandbox": "danger-full-access",
                                   "reviewer": None}
        row = wait(launch("Correct addition PERM_POSTURE", OPENCODE), "verified", timeout=60)
        assert "Posture full." in row["answer"], row["answer"]

    choose("full")
    full_access("project")
    print("✓ Full access on all three harnesses: no approvals or harness sandbox, credential mask holds", flush=True)

    # ---- Ask stays read-only in both modes, on every harness.
    row = wait(launch("Ask about sums", CLAUDE, kind="ask"), "complete")
    assert row["commands"] == {"mode": "full", "source": "project"}
    logged = last(claude_log)
    assert logged["mode"] in ("manual", "dontAsk") and logged["allow"] == [], logged
    assert not {"Bash", "Edit", "Write"} & set(logged["tools"].split(",")), logged
    wait(launch("Ask about sums", CODEX, kind="ask"), "complete")
    assert last(codex_log)["sandbox"] == "read-only" and last(codex_log)["approval"] == "never"
    row = wait(launch("Ask about sums PERM_POSTURE", OPENCODE, kind="ask"), "complete")
    assert "Posture readonly." in row["answer"], row["answer"]
    print("✓ Ask turns stay read-only with Full access on all three harnesses", flush=True)

    # ---- The project follows the server default until it chooses.
    choose(None)
    server("full")
    row = wait(launch("Correct addition", CLAUDE), "verified", timeout=60)
    assert row["commands"] == {"mode": "full", "source": "server"}
    assert last(claude_log)["mode"] == "dontAsk"
    choose("approve")
    row = wait(launch("Correct addition", CLAUDE), "verified", timeout=60)
    assert row["commands"] == {"mode": "approve", "source": "project"}
    assert last(claude_log)["mode"] == "auto"
    server("approve")
    choose(None)
    print("✓ A project follows the server default, and its own choice overrides it", flush=True)

    # ---- YOLO work forces Full access whatever the project says (test seam
    # for the per-sprint YOLO flag), and the mask still holds.
    choose("approve")
    (Path(h.env["SF_TEST_YOLO"])).write_text(pid + "\n")
    full_access("yolo")
    Path(h.env["SF_TEST_YOLO"]).write_text("")
    choose(None)
    print("✓ YOLO work runs with Full access on all three harnesses, credentials still hidden", flush=True)

    # ---- Native sessions: same mode resumes; a mode change hands off once.
    first = wait(launch("Correct addition", CLAUDE), "verified", timeout=60)
    cid = first["conversation_id"]
    wait(launch("Correct addition require resume", CLAUDE, conversation_id=cid), "verified", timeout=60)
    choose("full")
    wait(launch("Correct addition require fresh", CLAUDE, conversation_id=cid), "verified", timeout=60)
    wait(launch("Correct addition require resume", CLAUDE, conversation_id=cid), "verified", timeout=60)
    ask = wait(launch("Ask about sums", CLAUDE, kind="ask", conversation_id=cid), "complete")
    assert ask["commands"]["mode"] == "full"
    choose(None)
    print("✓ Same-mode turns resume the native session; a mode change hands it off once", flush=True)

    # The browser: the Commands control, the server default and the run detail.
    import subprocess
    fixture = {"project": pid, "conversation": seen["yolo"]}
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--permissions", json.dumps(fixture)], check=True)
    assert current()["commands"] is None and api("state")["commands_default"] == "approve"
