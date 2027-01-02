"""Command access (src/commands.rs) on the three fixture harnesses: each mode
launches with its settings, a stopped command becomes a Check in question
whose Allow and Deny do the right thing, a command stopped while the person
is away waits in Check in and Allow there finishes the work in the same
session, Ask runs commands without writing the checkout, review stays read-only, the mask holds in Full access (--ssh-broker
proves the SSH part), a project follows or overrides the
server default, a YOLO mini-sprint runs its DEV step with Full access, a
chat keeps its native session across Ask and Build, and OpenCode in Full
access reaches the web only through the egress proxy."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
from waiting import until

CLAUDE = {"provider": "claude", "workload": "medium", "model": "sonnet"}
CODEX = {"provider": "codex", "workload": "medium"}
BESIDE = ["WebSearch", "WebFetch"]
OPENCODE = {"provider": "opencode", "workload": "quick", "model": "demo/office-8107"}


def install(h):
    """A throwaway key, SSH config and agent in the disposable test home,
    with the agent socket in the runtime folder: a signed-in owner."""
    env, home = h.env, Path(h.tmp)
    assert home.parent == Path(tempfile.gettempdir()) and home.name.startswith("subfloor-"), home
    ssh = home / ".ssh"
    ssh.mkdir(mode=0o700)
    key = ssh / "id_ed25519"
    subprocess.run(["ssh-keygen", "-q", "-t", "ed25519", "-N", "", "-C", "fixture-key", "-f", str(key)],
                   check=True, env={"HOME": str(home), "PATH": "/usr/bin:/bin"})
    (ssh / "config").write_text("Host fixture\n  HostName 127.0.0.1\n")
    (ssh / "known_hosts").write_text("127.0.0.1 " + (ssh / "id_ed25519.pub").read_text().split(" ", 2)[1] + "\n")
    runtime = home / "runtime"
    runtime.mkdir(mode=0o700)
    (runtime / "other").write_text("runtime only")
    sock = runtime / "agent.sock"
    # scratch.folder ends it with everything else that runs from there.
    subprocess.run(["ssh-agent", "-s", "-a", str(sock)], check=True, capture_output=True,
                   env={"HOME": str(home), "PATH": "/usr/bin:/bin"})
    subprocess.run(["ssh-add", "-q", str(key)], check=True, capture_output=True,
                   env={"HOME": str(home), "PATH": "/usr/bin:/bin", "SSH_AUTH_SOCK": str(sock)})
    env.update(SSH_AUTH_SOCK=str(sock), XDG_RUNTIME_DIR=str(runtime))

def check(h, project, fresh):
    api, wait = h.request, h.wait_for
    pid = project["id"]
    url = f"projects/{pid}"
    home = Path(h.env["HOME"])
    # The suite plants sample credential files under HOME: only ever the
    # disposable temporary home integration.py made for isolated suites.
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

    def since(log, mark):
        return [json.loads(line) for line in log.read_text().splitlines()[mark:]]

    def lines(log):
        return len(log.read_text().splitlines()) if log.exists() else 0

    def question(turn, text):
        def row():
            return next(r for r in api("state?conversation=" + turn["conversation_id"])["runs"] if r["id"] == turn["id"])
        batch = until(lambda: next((b for b in api("held") if b["run_id"] == turn["id"]), None), lambda: f"no question for {row()}")
        field, = batch["fields"]
        assert field["question"] == text, field
        assert [o["label"] for o in field["options"]] == ["Allow", "Deny", "Always allow in this project"][:len(field["options"])]
        assert field["custom"] is False and field["max"] == 1
        return batch

    def answer(turn, batch, allow):
        # allow: yes, no, or "always" in this project.
        choice = 2 if allow == "always" else 0 if allow else 1
        api(f"runs/{turn['id']}/held/{batch['id']}",
            {"id": h.update("")["id"], "answers": [{"choices": [choice], "text": ""}]})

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
        assert logged["mode"] == "auto" and logged["allow"] == BESIDE, logged
        assert logged["tools"].split(",")[:9] == ["Read", "Glob", "Grep", "Edit", "Write", "Bash", *BESIDE], logged
    # A permission prompt the CLI holds (restricted mode asks before writes
    # to Git and tool files) waits for the person's answer.
    for allow in (True, False):
        turn = launch("Correct addition PERM_HELD", CLAUDE)
        batch = question(turn, f"Claude Code wants to run: edit {Path(h.state) / 'worktrees' / turn['conversation_id'] / 'held.txt'}")
        answer(turn, batch, allow)
        row = wait(turn, "verified", timeout=60)
        assert row["answer"].endswith(" Edited after approval." if allow else " Edit refused."), row["answer"]
    # A second command while one waits for approval says so instead of claiming
    # nobody answered, and is refused before the person answers the first.
    turn = launch("Correct addition PERM_TWO", CLAUDE)
    worktree = Path(h.state) / 'worktrees' / turn['conversation_id']
    batch = question(turn, f"Claude Code wants to run: edit {worktree / 'held.txt'}")
    answered = worktree / "second-answered.txt"
    until(answered.exists, lambda: f"second command was not answered while the first waited: {answered}")
    assert answered.read_text() == ("Another command is still waiting for the person's answer in this chat. "
                                    "Ask again after that answer arrives."), answered.read_text()
    assert len([q for q in api("held") if q["run_id"] == turn["id"]]) == 1
    answer(turn, batch, True)
    row = wait(turn, "verified", timeout=60)
    assert row["answer"].endswith(" First edit ran after second was refused."), row["answer"]
    print("✓ Claude Code Approve for me: auto mode, stopped commands and held prompts asked in Check in", flush=True)

    # ---- Always allow: asked once, then never again for this person's agents
    # until they remove it in the project's settings.
    stopped = "Claude Code wants to run: git push --force origin main (Untrusted content)"
    turn = launch("Correct addition PERM_STOPPED", CLAUDE)
    answer(turn, question(turn, stopped), "always")
    assert wait(turn, "verified", timeout=60)["answer"].endswith(" Pushed after approval.")
    allowed, = api(url + "/allowed-commands")
    assert allowed["command"] == "git push --force origin main"
    row = wait(launch("Correct addition PERM_STOPPED", CLAUDE), "verified", timeout=60)
    assert row["answer"].endswith(" Pushed after approval.") and not row.get("questions"), row
    api(url + f"/allowed-commands/{allowed['id']}/remove", {})
    assert api(url + "/allowed-commands") == []
    turn = launch("Correct addition PERM_STOPPED", CLAUDE)
    answer(turn, question(turn, stopped), False)
    wait(turn, "verified", timeout=60)
    print("✓ Always allow in this project: asked once, listed, and asked again after removing it", flush=True)

    # ---- The person is away: the question expires, the agent finishes what
    # it can without the command, and the turn waits in Check in naming it
    # with no expiry. Allow there resumes the same session to run it; Deny
    # closes it.
    stopped = "Claude Code wants to run: git push --force origin main (Untrusted content)"
    for allow in (True, False):
        turn = launch("Correct addition PERM_STOPPED", CLAUDE)
        question(turn, stopped)
        row = wait(turn, "blocked", timeout=90)
        assert row["question"] == stopped and row["answer"].endswith(" Finished without the push."), row
        item = next(i for i in api("check-in")["questions"] if i["id"] == turn["id"])
        assert item["command"] is True and item["question"] == stopped and "expires_ms" not in item, item
        assert not api("held")
        if allow:
            follow = api(f"runs/{turn['id']}/command", {"allow": True})
            assert follow["conversation_id"] == turn["conversation_id"]
            done = wait(follow, "verified", timeout=60)
            assert done["answer"].endswith(" Pushed after the person allowed it in Check in."), done["answer"]
            assert last(claude_log)["mode"] == "auto"
        else:
            assert api(f"runs/{turn['id']}/command", {"allow": False}) == {"ok": True}
        assert all(i["id"] != turn["id"] for i in api("check-in")["questions"])
        api(f"runs/{turn['id']}/command", {"allow": True}, status=409)
    print("✓ Away overnight: the agent finished without the command, the turn waits in Check in with no "
          "expiry, Allow resumed the same session to run it, Deny closed it", flush=True)

    # The exact request comes back through the provider after a late Allow.
    for reviewed in (False, True):
        options = {"reviewer": CLAUDE} if reviewed else {}
        turn = launch("Correct addition EXAMPLE_COMMAND", CODEX, **options)
        command = "Codex wants to run: printf example >> example-command.txt (Writes outside the sandbox)"
        question(turn, command)
        blocked = wait(turn, "blocked", timeout=90)
        saved = Path(blocked["worktree"], "example-command.txt")
        assert not saved.exists()
        assert next(row for row in api("check-in")["questions"] if row["id"] == turn["id"])["command"]
        fail_once = Path(h.env["CODEX_HOME"]) / "example-fail-before-command"
        if reviewed:
            fail_once.touch()
        follow = api(f"runs/{turn['id']}/command", {"allow": True})
        assert (follow["id"] == turn["id"]) == reviewed
        if reviewed:
            wait(follow, "blocked", timeout=60)
            assert not saved.exists()
            assert h.sql(f"SELECT late_run=run_id FROM run_questions WHERE run_id='{turn['id']}'") == "t"
            fail_once.unlink()
            h.cli("resume", turn["id"])
        done = wait(follow, "verified", timeout=60)
        assert saved.read_text() == "example" and not api("held")
        api(f"runs/{turn['id']}/command", {"allow": True}, status=409)
        if reviewed:
            assert done["delivery"]["rounds"][0]["verdict"] == "approved"
    print("✓ Late Allow runs the exact command once in chat and in the original reviewed work", flush=True)

    # REV can ask about one test in its own writable copy.
    turn = launch("Correct addition EXAMPLE_REV_COMMAND", CLAUDE, reviewer=CODEX)
    batch = question(turn, "Codex wants to run: python3 -m py_compile calculator.py (Writes outside the sandbox)")
    assert batch["stage"] == "review"
    answer(turn, batch, True)
    done = wait(turn, "verified", timeout=60)
    assert not list(Path(done["worktree"]).glob("__pycache__"))
    assert done["delivery"]["rounds"][0]["verdict"] == "approved"

    turn = launch("Correct addition EXAMPLE_REV_COMMAND", CLAUDE, reviewer=CODEX)
    question(turn, "Codex wants to run: python3 -m py_compile calculator.py (Writes outside the sandbox)")
    done = wait(turn, "verified", timeout=90)
    assert done["delivery"]["rounds"][0]["verdict"] == "approved"
    assert h.sql(f"SELECT status FROM run_questions WHERE run_id='{turn['id']}'") == "skipped"
    assert not any(row["id"] == turn["id"] for row in api("check-in")["questions"])
    print("✓ REV finishes the review when its command permission expires", flush=True)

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
    # The person's update comes too late for the answer after such a question.
    # The turn goes on with it, and one that expired still waits in Check in.
    asks = "Codex wants to run: git push --force origin main (Writes outside the sandbox)"
    for allow in (True, None):
        turn = launch("Long running PERM_APPROVAL", CODEX)
        batch = question(turn, asks)
        if allow:
            answer(turn, batch, allow)
        h.await_input(turn, lambda r: r["live_message"], timeout=90)
        api(f"runs/{turn['id']}/steer", h.update("receipt after completion accepted"))
        row = wait(turn, "verified" if allow else "blocked", timeout=60)
        assert row["answer"].startswith("Original answer\n\nFixed with the update."), row["answer"]
        assert row.get("question") == (None if allow else asks), row
    print("✓ Codex Approve for me: workspace-write, on-request, auto reviewer, approvals asked in Check in", flush=True)

    # ---- Approve for me on OpenCode: the shell with OpenCode's own asks.
    # A refusal ends the prompt; the host's next prompt says what was refused.
    turn = launch("Correct addition PERM_POSTURE PERM_LOOP", OPENCODE)
    batch = question(turn, "OpenCode wants to run: doom_loop shell")
    answer(turn, batch, False)
    row = wait(turn, "verified", timeout=60)
    assert "Posture approve." in row["answer"] and "Finished another way." in row["answer"], row["answer"]
    turn = launch("Correct addition PERM_LOOP", OPENCODE)
    answer(turn, question(turn, "OpenCode wants to run: doom_loop shell"), True)
    assert "Tried again after approval." in wait(turn, "verified", timeout=60)["answer"]
    print("✓ OpenCode Approve for me: shell on, its own asks put to the person, refusal followed up", flush=True)

    # ---- OpenCode asks to write outside its checkout, as the others can: the
    # host opens that one folder in the running sandbox. The folder is not
    # below /tmp, which every such sandbox has of its own.
    target = Path(__file__).resolve().parents[1] / "target"
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="outside-", dir=target) as outside:
        folder = Path(outside) / "notes"
        folder.mkdir()
        asks = f"OpenCode wants to run: write in {folder} (The task keeps its notes there)"
        prompt = f"Correct addition PERM_OUTSIDE {folder} END"

        def noted():
            found = (folder / "note.txt").exists()
            (folder / "note.txt").unlink(missing_ok=True)
            return found
        for allow in (False, True, "always"):
            turn = launch(prompt, OPENCODE)
            answer(turn, question(turn, asks), allow)
            row = wait(turn, "verified", timeout=60)
            assert (" Wrote outside." if allow else " Kept to the checkout.") in row["answer"], row["answer"]
            assert noted() is bool(allow)
        # Allowed for good: nobody is asked again.
        row = wait(launch(prompt, OPENCODE), "verified", timeout=60)
        assert " Wrote outside." in row["answer"] and not row.get("questions") and noted(), row
        allowed, = api(url + "/allowed-commands")
        assert allowed["command"] == f"write in {folder}"
        api(url + f"/allowed-commands/{allowed['id']}/remove", {})
        # Away: it waits in Check in, and the late yes counts for the turn it starts.
        turn = launch(prompt, OPENCODE)
        question(turn, asks)
        row = wait(turn, "blocked", timeout=90)
        assert row["question"] == asks and " Kept to the checkout." in row["answer"] and not noted(), row
        done = wait(api(f"runs/{turn['id']}/command", {"allow": True}), "verified", timeout=60)
        assert " Wrote outside." in done["answer"] and noted(), done["answer"]
        # It counts for that folder alone, not for one whose name begins the same.
        longer = folder.parent / "notes (old)"
        longer.mkdir()
        turn = launch(f"Correct addition PERM_OUTSIDE \"{longer}\" END", OPENCODE)
        question(turn, asks.replace(str(folder), str(longer)))
        wait(turn, "blocked", timeout=90)
        later = api(f"runs/{turn['id']}/command", {"allow": True})
        question(later, asks)
        assert wait(later, "blocked", timeout=90)["question"] == asks and not noted()
    print("✓ OpenCode in Approve for me asks to write outside its checkout: one folder, once, for good or later", flush=True)

    # ---- Full access on the project: no approvals, no harness sandbox, the
    # mask still hides credentials from the harness and its shell.
    ssh = home / ".ssh"
    gh = home / ".config" / "gh"
    keeper = Path(h.state) / "keeper" / "fixture"
    planted = {ssh / "id_fixture": "example", gh / "hosts.yml": "oauth_token: example",
               home / ".netrc": "machine example.test password example",
               home / ".pypirc": "[pypi]\npassword = example",
               home / ".aws" / "credentials": "aws_secret_access_key = example",
               home / ".npmrc": "registry=https://registry.example.test/", home / "visible.txt": "plain",
               # Where the keeper of the vault's key listens.
               keeper: "example"}
    for path, text in planted.items():
        assert not path.exists(), path  # never overwrite anything
        path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        path.write_text(text)
    key = next(Path(h.state).rglob("vault.key"))
    # Each harness sees its own sign-in and never another's.
    own = [Path(h.env["CLAUDE_CONFIG_DIR"]) / ".credentials.json", Path(h.env["CODEX_HOME"]) / "auth.json"]
    for path in own:
        if not path.exists():
            path.write_text("{}")
    masked = [ssh / "id_fixture", ssh / "id_ed25519", gh / "hosts.yml", home / ".netrc", home / ".pypirc",
              home / ".aws" / "credentials", home / "runtime" / "other", key, keeper, ssh / "config", ssh / "known_hosts"]
    # Deliberately visible: builds need them (a read-only registry token at most).
    shown = {home / ".npmrc": "registry=https://registry.example.test/", home / "visible.txt": "plain"}
    marker = "PERM_MASK " + " ".join(map(str, masked + list(shown))) + " PERM_END"
    expected = " Mask " + " ".join([f"{p}=hidden" for p in masked] + [f"{p}=SEEN:{t}" for p, t in shown.items()]) + "."

    closed = "PERM_MASK " + " ".join(map(str, own)) + " PERM_END"

    def sign_ins(selection, sees, kind="build", done="verified"):
        row = wait(launch("Correct addition " + closed, selection, kind=kind), done, timeout=60)
        for path in own:
            assert (f"{path}=hidden" in row["answer"]) is (path not in sees), (path.name, kind, selection)
            assert (f"{path}=SEEN" in row["answer"]) is (path in sees), (path.name, kind, selection)

    # In Approve for me, in a Build and an Ask.
    for kind, done in (("build", "verified"), ("ask", "complete")):
        sign_ins(CLAUDE, own[:1], kind, done)
        sign_ins(CODEX, own[1:], kind, done)
        sign_ins(OPENCODE, [], kind, done)
    # The same mask in Approve for me, and in an Ask. (A /tmp of its own there
    # hides this home's visible files too.)
    for kind, done in (("build", "verified"), ("ask", "complete")):
        row = wait(launch("Correct addition " + marker, OPENCODE, kind=kind), done, timeout=60)
        assert all(f"{path}=hidden" in row["answer"] for path in masked), row["answer"]

    choose("full")
    row = wait(launch("Correct addition " + marker, CLAUDE), "verified", timeout=60)
    assert row["commands"] == {"mode": "full", "source": "project"}, row["commands"]
    assert row["answer"].endswith(expected), row["answer"]
    logged = last(claude_log)
    assert logged["mode"] == "dontAsk" and logged["allow"] == ["Edit", "Write", "Bash", *BESIDE], logged
    assert "Bash" in logged["tools"].split(","), logged
    row = wait(launch("Correct addition " + marker, CODEX), "verified", timeout=60)
    assert row["answer"].endswith(expected), row["answer"]
    assert last(codex_log) == {"harness": "codex", "approval": "never", "sandbox": "danger-full-access",
                               "reviewer": None}
    row = wait(launch(f"Correct addition PERM_POSTURE PERM_NETWORK {h.port}", OPENCODE), "verified", timeout=60)
    assert " Posture full. Network open." in row["answer"], row["answer"]
    row = wait(launch("Correct addition " + marker, OPENCODE), "verified", timeout=60)
    assert expected in row["answer"], row["answer"]
    sign_ins(CLAUDE, own[:1])
    sign_ins(CODEX, own[1:])
    sign_ins(OPENCODE, [])
    print("✓ Full access on all three harnesses: no approvals or harness sandbox, the same credential mask holds", flush=True)
    print("✓ Claude Code and Codex each see their own sign-in and not the other's, OpenCode neither: Build and "
          "Ask, Approve for me and Full access", flush=True)

    # ---- Ask has the shell and no edits, on every harness (--posture proves
    # that the checkout stays unwritable in both modes).
    row = wait(launch("Ask about sums", CLAUDE, kind="ask"), "complete")
    assert row["commands"] == {"mode": "full", "source": "project"}
    logged = last(claude_log)
    assert logged["mode"] == "dontAsk" and logged["allow"] == ["Bash", *BESIDE], logged
    assert "Bash" in logged["tools"].split(",") and not {"Edit", "Write"} & set(logged["tools"].split(",")), logged
    wait(launch("Ask about sums", CODEX, kind="ask"), "complete")
    assert last(codex_log)["sandbox"] == "danger-full-access" and last(codex_log)["approval"] == "never"
    row = wait(launch(f"Ask about sums PERM_POSTURE PERM_NETWORK {h.port}", OPENCODE, kind="ask"), "complete")
    assert " Posture ask-full. Network open." in row["answer"], row["answer"]
    print("✓ Ask turns run commands without edit tools under Full access on all three harnesses", flush=True)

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
    # An Ask follows the project's mode too.
    wait(launch("Ask about sums", CLAUDE, kind="ask"), "complete")
    assert last(claude_log)["mode"] == "auto" and "Edit" not in last(claude_log)["tools"].split(",")
    wait(launch("Ask about sums", CODEX, kind="ask"), "complete")
    assert last(codex_log) == {"harness": "codex", "approval": "on-request", "sandbox": "asking",
                               "reviewer": "auto_review"}
    row = wait(launch(f"Ask about sums PERM_POSTURE PERM_NETWORK {h.port}", OPENCODE, kind="ask"), "complete")
    assert " Posture ask-approve. Network open." in row["answer"], row["answer"]
    server("approve")
    choose(None)
    print("✓ A project follows the server default, and its own choice overrides it", flush=True)

    # ---- A YOLO mini-sprint in a project on Approve for me: its DEV step
    # runs with Full access on each harness, review stays read-only, the
    # mask holds; the same project's ordinary Build stays on Approve for me.
    choose("approve")
    seen = {}

    for dev, reviewer in ((CLAUDE, CODEX), (CODEX, CLAUDE), (OPENCODE, CODEX)):
        marks = lines(claude_log), lines(codex_log)
        prompt = "Correct addition " + (marker if dev is not OPENCODE else f"PERM_POSTURE PERM_NETWORK {h.port}")
        row = wait(api(url + "/runs", {"kind": "build", "prompt": prompt, "selection": dev, "reviewer": reviewer,
                                       "repairs": 1, "yolo": True}), "verified", timeout=120)
        assert row["delivery"]["yolo"] is True and row["commands"] == {"mode": "full", "source": "yolo"}, row
        seen.setdefault("yolo", row["conversation_id"])
        claude_runs, codex_runs = since(claude_log, marks[0]), since(codex_log, marks[1])
        # It never asks the person, so it keeps the mode that refuses questions.
        assert not [r for r in claude_runs if r["mode"] != "dontAsk"], claude_runs
        assert not [r for r in codex_runs if r["approval"] == "on-request"], codex_runs
        if dev is CLAUDE:
            assert expected in row["answer"], row["answer"]
            assert [r["allow"] for r in claude_runs if "Bash" in r["tools"].split(",")] == [["Edit", "Write", "Bash", *BESIDE]]
        elif dev is CODEX:
            assert expected in row["answer"], row["answer"]
            assert [r["sandbox"] for r in codex_runs if r["sandbox"] != "restricted"] == ["danger-full-access"], codex_runs
        else:
            assert " Posture full. Network open." in row["answer"], row["answer"]
        # Review: Claude Code without the shell, Codex in its restricted inspection profile.
        assert all("Bash" not in r["tools"].split(",") for r in claude_runs if r["allow"] == []), claude_runs
    row = wait(launch("Correct addition", CLAUDE), "verified", timeout=60)
    assert row["commands"] == {"mode": "approve", "source": "project"} and last(claude_log)["mode"] == "auto"
    choose(None)
    print("✓ A YOLO mini-sprint on an Approve for me project ran DEV with Full access on all three harnesses, "
          "review read-only, mask held; the project's own Build stayed on Approve for me", flush=True)

    # ---- Native sessions: command access changes per turn, not per session.
    first = wait(launch("Correct addition", CLAUDE), "verified", timeout=60)
    cid = first["conversation_id"]
    wait(launch("Correct addition require resume", CLAUDE, conversation_id=cid), "verified", timeout=60)
    choose("full")
    wait(launch("Correct addition require resume", CLAUDE, conversation_id=cid), "verified", timeout=60)
    wait(launch("Correct addition require resume", CLAUDE, conversation_id=cid), "verified", timeout=60)
    ask = wait(launch("Ask about sums require resume", CLAUDE, kind="ask", conversation_id=cid), "complete")
    assert ask["commands"]["mode"] == "full"
    choose(None)
    # Only OpenCode binds the session to the kind of turn.
    for lead in (CLAUDE, CODEX, OPENCODE):
        first = wait(launch("Correct addition", lead), "verified", timeout=60)
        cid = first["conversation_id"]
        wait(launch("Correct addition require resume", lead, conversation_id=cid), "verified", timeout=60)
        switch = "fresh" if lead == OPENCODE else "resume"
        wait(launch(f"Ask about sums require {switch}", lead, kind="ask", conversation_id=cid), "complete")
        wait(launch("Ask about sums require resume", lead, kind="ask", conversation_id=cid), "complete")
        wait(launch(f"Correct addition require {switch}", lead, conversation_id=cid), "verified", timeout=60)
    print("✓ Same-kind turns resume the native session on all three harnesses with the shell set per turn; "
          "only OpenCode starts fresh between Ask and Build", flush=True)

    # The browser: the Commands control, the server default and the run detail.
    # A command left waiting in Check in for the browser to Deny.
    waiting = launch("Correct addition PERM_STOPPED", CLAUDE)
    question(waiting, stopped)
    wait(waiting, "blocked", timeout=90)
    fixture = {"project": pid, "conversation": seen["yolo"], "waiting": waiting["id"], "stopped": stopped}
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--permissions", json.dumps(fixture)], check=True)
    assert current()["commands"] is None and api("state")["commands_default"] == "approve"
    assert all(i["id"] != waiting["id"] for i in api("check-in")["questions"])
