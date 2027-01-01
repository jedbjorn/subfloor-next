"""Commands on other machines through the host (src/environments/broker.rs),
and no SSH of a turn's own (src/runner/confine.rs): integration.py --ssh-broker.
Machines are folders behind a fake Tailscale and a fake `ssh`; nothing here
opens a connection to another device."""
import json
from pathlib import Path
import secrets
import shutil
import socket
import sys
import tempfile
import time

import permissions
import testbox
from waiting import ended, until

CLAUDE = {"provider": "claude", "workload": "medium", "model": "sonnet"}
CODEX = {"provider": "codex", "workload": "medium"}
OPENCODE = {"provider": "opencode", "workload": "quick", "model": "demo/office-8107"}
# Address and SSH alias of each fake machine.
MACHINES = {"Builder": ("builder.example.ts.net", "builder-ssh"),
            "Silent": ("silent.example.ts.net", "silent-ssh"),
            "Detour": ("detour.example.ts.net", "detour-ssh"),
            "Live site": ("live.example.ts.net", "live-ssh"),
            "Untagged": ("untagged.example.ts.net", "untagged-ssh"),
            "Elsewhere": ("elsewhere.example.ts.net", "elsewhere-ssh"),
            "Studio": ("studio.example.ts.net", "studio-ssh")}


SHARED = ("Builder", "Silent", "Studio")


def install(h):
    """Before the daemon starts: a signed-in owner's SSH and Git leftovers,
    the fake tailnet, and the machines."""
    permissions.install(h)
    testbox.install(h)
    folder = h.state.parent / "testbox"
    status = json.loads((folder / "status.json").read_text())
    for name, (address, _) in MACHINES.items():
        # Only Detour has the tag without a stable node ID. Neither its
        # manual SSH alias nor a project assignment may authorize it.
        node = {"HostName": name, "DNSName": address + ".", "OS": "windows" if name == "Studio" else "linux",
                "Tags": ["tag:sf-test"], "Online": True}
        if name != "Detour":
            node["ID"] = "node-" + address
        if name in SHARED:
            testbox.make_box(folder / "boxes" / address)
        elif name == "Live site":
            node["Tags"].append("tag:sf-prod")
        elif name != "Detour":
            node["Tags"] = []
        status["Peer"][name] = node
    (folder / "status.json").write_text(json.dumps(status))
    hosts = h.state.parent / "machines"
    for _, alias in MACHINES.values():
        (hosts / alias).mkdir(parents=True)
    (hosts / "silent-ssh" / ".silent").touch()
    # Detour's alias leads to another machine than the one registered.
    (hosts / "aliases.json").write_text(json.dumps(
        {alias: "elsewhere.example.ts.net" if name == "Detour" else address
         for name, (address, alias) in MACHINES.items()}))
    (hosts / "desktop.py").write_text((h.ROOT / "tests/fixture_desktop.py").read_text())
    shutil.copyfile(h.ROOT / "tests/fixture_windows_runner.py", hosts / "windows-runner.py")
    shutil.copyfile(h.ROOT / "scripts/subfloor-dev-runner", hosts / "subfloor-dev-runner")
    script = hosts / "ssh"
    script.write_text((h.ROOT / "tests/ssh_broker_transport.py").read_text())
    script.chmod(0o700)
    h.env["SF_DEV_SSH"] = str(script)
    h.env["SF_TAILSCALE"] = str(script)
    h.state.mkdir(mode=0o700, exist_ok=True)
    config = h.state / "dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)


def check(h, project, fresh):
    api, sql, wait = h.request, h.sql, h.wait_for
    pid, other = project["id"], fresh["id"]
    url = f"projects/{pid}"
    home, hosts = Path(h.env["HOME"]), h.state.parent / "machines"
    builder = hosts / "builder-ssh"
    out = h.state.parent / "steps"

    def register(target, name, platform="linux"):
        address, alias = MACHINES[name]
        return api(f"projects/{target}/environments", {"action": "register", "machine": {
            "name": name, "kind": "tailscale", "address": address, "platform": platform, "runner": alias}})["id"]

    def take(name):
        return {"tool": "test_box", "args": {"action": "take", "machine": name, "why": "broker check"}}

    def start(steps, selection=CLAUDE, *, target=pid, folder=out, kind="build", **person):
        shutil.rmtree(folder, ignore_errors=True)
        folder.mkdir()
        script = json.dumps({"steps": steps, "out": str(folder)})
        return api(f"projects/{target}/runs", {"kind": kind, "prompt": f"Correct addition MACHINES {script} END",
                                               "selection": selection}, **person)

    def results(row):
        return json.loads(row["answer"].split(" Machines ", 1)[1].rstrip("."))

    def go(steps, selection=CLAUDE, *, expected="verified", **person):
        turn = start(steps, selection, **person)
        return turn, results(ended(lambda: json.loads(sql(
            "SELECT json_build_object('status',status,'progress',progress,'answer',answer) "
            f"FROM runs WHERE id='{turn['id']}'")), expected, timeout=90))

    def other_project(steps):
        return go(steps, target=other, folder=out.with_name("example-steps"), kind="ask", expected="complete")

    def borrowed(name, steps, selection=CLAUDE):
        turn, answers = go([take(name), *steps], selection)
        assert answers[0][0] and json.loads(answers[0][1])["box"] == name, answers[0]
        return turn, answers[1:]

    def seen(count, timeout=20):
        steps = out / "steps.json"

        def there():
            try:
                return len(found := json.loads(steps.read_text())) >= count and found
            except (OSError, ValueError):
                return None
        return until(there, lambda: (count, steps.read_text() if steps.exists() else "nothing"), timeout)

    def rows(turn):
        return [r.split("|") for r in sql(
            "SELECT machine,login,role,command,state,coalesce(exit_code::text,'') FROM machine_commands "
            f"WHERE run_id='{turn['id']}' ORDER BY id").splitlines()]

    def quiet(path):
        """Nothing writes this file any more."""
        def still():
            before = path.read_text()
            time.sleep(.5)
            return path.read_text() == before
        return until(still, timeout=10)

    run = lambda machine, command, pause=0, **extra: {"tool": "run_on_machine",
                                             "args": {"machine": machine, "command": command,
                                                      **({"wait_seconds": pause} if pause else {})}, **extra}
    output = lambda **args: {"tool": "machine_output", "args": {"id": "$last", **args}}

    for name in MACHINES:
        if name not in SHARED:
            register(other if name == "Elsewhere" else pid, name)

    box = testbox.discovered(h, testbox.BOX)
    vm = testbox.discovered(h, testbox.VMBOX)
    pool = ("box1 (linux test box), box2 (linux test box), Builder (linux test box), "
            "Silent (linux test box), Studio (windows test box)")
    names = ("This project's machines: box1 (linux test box), box2 (linux test box), Builder (linux test box), "
             "Detour (linux), Live site (linux), Silent (linux test box), Studio (windows test box), Untagged (linux).")
    status = h.state.parent / "testbox/status.json"

    def tag(name, live):
        data = json.loads(status.read_text())
        data["Peer"][name]["Tags"] = ["tag:sf-test"] if live else []
        tmp = status.with_suffix(".tmp")
        tmp.write_text(json.dumps(data))
        tmp.replace(status)

    def returned(name):
        # Stopped or disconnected commands deliberately withhold the guest.
        machine = testbox.discovered(h, MACHINES[name][0])
        guest = testbox.Box(h, machine, pid, other)
        until(lambda: not guest.lease(), "the interrupted loan to end")
        if guest.view()["state"] == "needs_look":
            api(f"machines/{machine}/test-box/accept", {"revision": guest.handed()["revision"]})

    # ---- A command runs on an allowed machine, on all three harnesses.
    script = "echo \"it's $HOME\"; pwd\necho oops >&2\nexit 3"
    for selection in (CLAUDE, CODEX, OPENCODE):
        turn, (listed, ran, second) = borrowed("Builder", [{"tool": "run_on_machine", "args": {}}, run("builder", script),
                                          run("Builder", "echo again")], selection)
        assert listed == [True, names], listed
        ok, text = ran
        number = text.split()[1]
        assert ok and text == (f"Command {number} on Builder ended with exit code 3.\nOutput:\n"
                               f"it's {builder}\n{builder}/.cache/subfloor/scratch/output\noops\n"), text
        assert second[0] and "exit code 0" in second[1] and second[1].endswith("again\n"), second
        kept = sql(f"SELECT machine,project_id,login,role,command,state,exit_code FROM machine_commands WHERE id={number}")
        assert kept == f"Builder|{pid}|local|DEV|{script}|exited|3", kept
        assert not any(a in json.dumps([listed, ran, second]) for a in ("example.ts.net", "builder-ssh\"")), ran
    print("✓ A build on Claude Code, Codex and OpenCode runs a command on its machine and gets the output and "
          "exit code; who, project, machine, command and exit are on record", flush=True)

    # ---- What is refused, and nothing reaches those machines.
    before = (hosts / "ssh.log").read_text().splitlines()
    turn, answers = borrowed("Silent", [run(name, "touch ~/reached") for name in
                        ("Elsewhere", "Local", "localhost", "127.0.0.1", "subfloor.example.ts.net",
                         "elsewhere.example.ts.net", "elsewhere-ssh", "dev@Builder", "-oProxyCommand=true",
                         "Live site", "Untagged", "Detour", "Silent")])
    assert answers[:9] == [[False, "No such machine here. " + names]] * 9, answers[:9]
    assert answers[9] == [False, "The host cannot use Live site now. Production devices cannot be used for dev."], answers[9]
    assert answers[10] == [False, "The host cannot use Untagged now. The device must carry tag:sf-test."], answers[10]
    assert answers[11] == [False, "The host cannot use Detour now. The test box identity could not be verified."], answers[11]
    assert answers[12] == [False, "Silent did not answer. The command did not run."], answers[12]
    after = (hosts / "ssh.log").read_text().splitlines()[len(before):]
    assert [json.loads(line)[0] for line in after] == ["silent-ssh"], after
    assert not list(hosts.glob("*/reached")), list(hosts.glob("*/reached"))
    assert [(r[0], r[4]) for r in rows(turn)] == [("Live site", "refused"), ("Untagged", "refused"),
                                                  ("Detour", "refused"), ("Silent", "unanswered")], rows(turn)
    print("✓ Another project's machine, this server, an unknown or free-form name, production, an untagged device "
          "and a tagged peer without an ID are refused before any connection", flush=True)

    # ---- A machine whose host key is unknown did answer: the client said no.
    (hosts / "silent-ssh/.unknown").touch()
    turn, answers = borrowed("Silent", [run("Silent", "touch ~/reached")])
    (hosts / "silent-ssh/.unknown").unlink()
    assert answers == [[False, "Silent refused the connection. The command did not run."]], answers
    assert [(r[0], r[4]) for r in rows(turn)] == [("Silent", "refused")], rows(turn)

    # ---- Calls from another turn, repeated calls, and another turn's id.
    old = int(sql("SELECT max(id) FROM machine_commands"))
    turn, answers = borrowed("Builder", [run("Builder", "echo x >> ~/forged", forge=True),
                        run("Builder", "echo x >> ~/once; cat ~/once", call="one"),
                        run("Builder", "echo x >> ~/once; cat ~/once", call="one"),
                        {"tool": "machine_output", "args": {"id": old}}], CODEX)
    assert answers[0]["code"] == -32601 and not (builder / "forged").exists(), answers[0]
    assert answers[1][0] and answers[1] == answers[2] and (builder / "once").read_text() == "x\n", answers
    assert answers[3] == [False, "No command of this turn has that id."], answers[3]
    assert len(rows(turn)) == 1, rows(turn)
    turn, answers = borrowed("Builder", [run("Builder", "echo x >> ~/twice", call="toolu_one"),
                        run("Builder", "echo x >> ~/twice", call="toolu_one")])
    assert answers[0] == answers[1] and (builder / "twice").read_text() == "x\n", answers
    print("✓ A call forged for another turn is refused, a replayed call answers without running again, and "
          "another turn's command cannot be read", flush=True)

    # ---- Long and noisy: a bounded end, the rest by position, stop.
    beat = "while :; do date +%s%N > ~/{}; sleep 0.1; done"
    turn, answers = borrowed("Builder", [run("Builder", "seq 1 20000"), output(**{"from": 0})])
    total = sum(len(str(n)) + 1 for n in range(1, 20001))
    head, body = answers[0][1].split(":\n", 1)
    assert head.endswith(f"\nOutput bytes {total - 16384} to {total} of {total}; machine_output with id "
                         f"{head.split()[1]} and from reads the rest") and body.endswith("\n19999\n20000\n"), head
    assert len(body) == 16384 and answers[1][1].split(":\n", 1)[1].startswith("1\n2\n3\n"), answers[1][1][:200]
    # Stopped by the agent: the command and what it started end on the machine.
    turn = start([take("Builder"), run("Builder", f"echo up; ({beat.format('kid')}) & {beat.format('loud')}", 3),
                  output(stop=True), run("Builder", "echo after")])
    row = wait(turn, "verified", timeout=60)
    answers = results(row)[1:]
    assert "is still running on Builder. machine_output waits for it, reads more or stops it.\nOutput:\nup" \
        in answers[0][1], answers[0]
    assert "on Builder was stopped.\nOutput:\nup\n" in answers[1][1], answers[1]
    assert quiet(builder / "kid") and quiet(builder / "loud")
    assert [r[4] for r in rows(turn)] == ["stopped", "exited"], rows(turn)
    returned("Builder")
    # Stopped by the person.
    (builder / "loud").unlink()
    turn = start([take("Builder"), run("Builder", beat.format("loud"))])
    until(lambda: (builder / "loud").exists())
    progress = lambda: sql(f"SELECT progress FROM runs WHERE id='{turn['id']}'")
    until(lambda: progress() == "Running a command on Builder", progress)
    assert progress() == "Running a command on Builder", progress()
    api(f"runs/{turn['id']}/cancel", {})
    wait(turn, "cancelled", timeout=30)
    assert quiet(builder / "loud")
    assert [r[4] for r in rows(turn)] == ["stopped"], rows(turn)
    print("✓ Noisy output comes as a bounded end with the rest by position; a stop by the agent or the person "
          "ends the remote command and its children", flush=True)

    returned("Builder")
    # ---- Losing the machine ends a running command.
    (builder / "loud").unlink()
    turn = start([take("Builder"), run("Builder", beat.format("loud"))])
    until(lambda: (builder / "loud").exists())
    tag("Builder", False)
    ok, text = seen(2)[1]
    assert not ok and "was stopped: this run may no longer use Builder." in text, text
    assert quiet(builder / "loud")
    wait(turn, "verified", timeout=60)
    tag("Builder", True)
    returned("Builder")
    print("✓ Removing a machine's test tag mid-command stops the command there", flush=True)

    # ---- A secret in the output, whole or cut by a page.
    value = "sk-test-" + secrets.token_hex(24)
    shape = "ghp" + "_" + secrets.token_hex(18)
    entry = api("vault/entries", {"name": "Machine key", "kind": "custom", "value": value})
    assert entry
    (builder / "token").write_text(value + "\n")
    (builder / "shape").write_text(shape + "\n")
    # The value straddles where the returned end begins.
    (builder / "cut").write_text("a" * 99 + "\n" + value + "b" * (16384 - 21) + "\n")
    turn, answers = borrowed("Builder", [run("Builder", "cat ~/token; cat ~/shape"), run("Builder", "cat ~/cut"), output(**{"from": 0}),
                        run("Builder", "echo " + value + " > /dev/null")] )
    text = json.dumps(answers)
    assert "[redacted secret]" in answers[0][1] and "[redacted secret]" in answers[1][1], answers[0]
    assert not any(value[i:i + 12] in text for i in range(len(value) - 12)), "a piece of the value came through"
    assert value not in sql("SELECT string_agg(command,' ') FROM machine_commands")
    found = until(lambda: len(found := [f for f in api("exposure")["findings"]
                                        if any(p["surface"] == "machine output" and p["run"] == turn["id"] for p in f["places"])]) >= 2
                  and found)
    assert {f["kind"] for f in found} == {"vault", "shape"}, found
    assert all(p["direction"] == "command" for f in found for p in f["places"] if p["surface"] == "machine output")
    print("✓ A vault value in output is removed even where a page cuts it, is not kept with the command, and "
          "both it and an unknown key shape are exposure notices", flush=True)

    # ---- Windows uses its approved dev connection directly from either project.
    machine = testbox.discovered(h, MACHINES["Studio"][0])
    studio = hosts / "studio-ssh"
    desktop = lambda tool="", machine="studio", **args: {"tool": "windows_desktop", "args": {
        "machine": machine, **({"tool": tool, "args": args} if tool else {})}}
    example = run("Studio", "Write-Output $env:EXAMPLE")
    _, answers = go([take("Studio"), {"tool": "test_box", "args": {"action": "take", "platform": "windows"}},
                     example, desktop("observe")])
    direct = "Use run_on_machine and windows_desktop directly on Windows pool machines."
    assert answers[:2] == [[False, direct]] * 2, answers
    unapproved = "Studio needs a connection the owner approves; DevOps proposes it."
    assert answers[2:] == [[False, unapproved]] * 2, answers
    assert not (studio / "attached").exists()
    assert not sql(f"SELECT 1 FROM box_leases WHERE machine_id='{machine}'")
    assert not sql(f"SELECT 1 FROM project_environments WHERE machine_id='{machine}'")

    address, alias = MACHINES["Studio"]
    with (h.state / "dev_ssh_config").open("a") as config:
        config.write(f"\n# subfloor-dev {alias} tailscale windows {address}\n"
                     f"Host {alias}\n    HostName {address}\n    User example\n"
                     f"    IdentityFile {h.state / 'example'}\n    IdentitiesOnly yes\n")
    sql(f"UPDATE dev_machines SET runner='{alias}',revision=revision+1 WHERE id='{machine}'")
    pair = studio / ".config/subfloor-next/dev-machine"
    pair.parent.mkdir(parents=True)
    pair.write_text(machine + "\n")
    second = Path(fresh["path"])
    for file in (".test-repository", "calculator.py"):
        shutil.copyfile(h.repo / file, second / file)
    h.commit_fixture(second)
    _, (ran,) = other_project([example])
    assert ran[0] and "exit code 0" in ran[1] and ran[1].endswith("example\n"), ran
    assert not sql(f"SELECT 1 FROM box_leases WHERE machine_id='{machine}'")
    assert sql(f"SELECT state FROM test_boxes WHERE machine_id='{machine}'") == "idle"
    print("✓ A Windows command uses the approved connection across projects without an assignment or loan", flush=True)

    picture = " [picture of 900008 bytes]"
    for selection in (CLAUDE, CODEX, OPENCODE):
        (studio / "typed").unlink(missing_ok=True)
        (studio / "attached").unlink(missing_ok=True)
        turn, answers = go([desktop(), desktop("observe"), desktop("act", action="type", text="Ada"),
                            desktop("observe", machine=""), desktop("act", action="fly"),
                            desktop("observe", machine="Builder")], selection)
        ok, manual = answers[0]
        assert ok and all(f"\n\n{name}: " in manual for name in ("execute_script", "observe", "act", "wait")), manual
        assert answers[1:] == [[True, "1 edit Name " + picture], [True, "done"], [True, "1 edit Name Ada" + picture],
                               [False, "Unknown action"],
                               [False, "Name a Windows machine. This project's machines: Studio (windows test box)."]], answers[1:]
        # Each operation requires a new live check on a shared desktop.
        assert len((studio / "attached").read_text().split()) == 5
        assert [(r[0], r[3], r[4]) for r in rows(turn)] == [
            ("Studio", 'windows_desktop act {"action":"type","text":"Ada"}', "exited"),
            ("Studio", 'windows_desktop act {"action":"fly"}', "exited")], rows(turn)
        pids = (studio / "attached").read_text().split()
        until(lambda: not any(Path(f"/proc/{p}").exists() for p in pids), "the desktop client to go")
    print("✓ On all three harnesses a build sees the pool Windows desktop directly and types into it", flush=True)

    # Commands and desktop calls share the turn's reservation and its Test files.
    import test_files
    test_files.put(h, pid, "example.txt", b"example")
    _, serial = go([example, example, desktop("observe")])
    assert all(ok for ok, _ in serial), serial
    trace = [json.loads(line)["op"] for line in (studio / "runner.log").read_text().splitlines()]
    # One manifest and one upload. Reacquiring in the same project sends neither again.
    assert trace == ["files", "files"], trace
    copy = studio / ".sf-tests" / pid[:8]
    assert (copy / "files/example.txt").read_bytes() == b"example"

    holder = start([run("Studio", "Write-Output 'example hold'", pause=1),
                    example, desktop("observe"), {"await": "example-finish"}])
    answers = seen(3)
    assert all(ok for ok, _ in answers), answers
    assert "still running" in answers[0][1]
    assert (copy / "files/example.txt").read_bytes() == b"example"
    second_out = out.with_name("example-steps")
    waiting = start([example], target=other, folder=second_out, kind="ask")
    until(lambda: rows(waiting), "the second command to request the machine")
    assert rows(waiting)[0][4] == "running"
    (studio / "example-release").touch()
    waited = wait(waiting, "complete", project=other)
    assert results(waited)[0][0], waited
    assert not copy.exists() and not sql(f"SELECT 1 FROM test_file_copies WHERE machine_id='{machine}'")
    assert sql(f"SELECT status FROM runs WHERE id='{holder['id']}'") == "running"
    (out / "example-finish").touch()
    wait(holder, "verified")
    print("✓ Same-project Windows calls reuse Test files, and the next project clears the old copy as it acquires the machine",
          flush=True)

    _, (sent,) = go([example])
    assert sent[0] and copy.exists()
    hang = studio / "example-hang-clear"
    hang.touch()
    try:
        started = time.monotonic()
        _, (ran,) = other_project([example])
        assert ran[0] and "exit code 0" in ran[1] and time.monotonic() - started >= 59, ran
        assert copy.exists() and sql(f"SELECT 1 FROM test_file_copies WHERE machine_id='{machine}' AND project_id='{pid}'")
        cleanup_pid = (studio / "example-cleanup-pid").read_text()
        until(lambda: not Path(f"/proc/{cleanup_pid}").exists(), "the timed-out cleanup process to exit")
    finally:
        hang.unlink()
    _, (ran,) = other_project([example])
    assert ran[0] and not copy.exists()
    assert not sql(f"SELECT 1 FROM test_file_copies WHERE machine_id='{machine}'")
    api(f"projects/{pid}/test-files?path=example.txt", method="DELETE")
    print("✓ A hanging Windows cleanup times out, the command runs, and the next reservation can clear the copy", flush=True)

    # A desktop that ends mid-call, one with a withdrawn tag and one nobody signed in to.
    turn, answers = go([desktop("act", action="crash"), desktop("act", action="type", text=value),
                        desktop("observe")])
    assert answers[0] == [False, "The desktop of Studio did not answer. The connection closed. Look at it again "
                                 "before you repeat an input."], answers[0]
    assert answers[2][0] and "[redacted secret]" in answers[2][1] and value not in answers[2][1], answers[2]
    assert [r[4] for r in rows(turn)] == ["lost", "exited"] and value not in json.dumps(rows(turn)), rows(turn)
    turn = start([desktop("wait", until="settled")])
    until(lambda: (studio / "waiting").exists())
    _, (busy,) = other_project([example])
    assert busy == [False, "Another run or check is using Studio right now. Try again in a moment, or use another machine."], busy
    tag("Studio", False)
    assert seen(1)[0] == [False, "Stopped: this run may no longer use Studio."], seen(1)
    wait(turn, "verified", timeout=60)
    tag("Studio", True)
    assert testbox.discovered(h, address) == machine
    (studio / ".signed-out").touch()
    turn, answers = go([desktop("observe")])
    assert answers == [[False, "Desktop control on Studio did not start. It said: Desktop startup failed on port "
                               "8765: no one is signed in to the desktop"]], answers
    print("✓ A desktop that ends, loses its tag or has nobody signed in says so in one sentence, and a typed vault "
          "value is neither shown nor kept", flush=True)

    # ---- The owner's own Firefox, once FAI Browser is paired on this computer.
    fai = h.state.parent / "fai"
    browser = lambda tool="", **args: {"tool": "operator_browser", "args": {"tool": tool, "args": args} if tool else {}}
    (fai / "src").mkdir(parents=True)
    (fai / "src/mcp-main.js").write_text((h.ROOT / "tests/fixture_browser.py").read_text())
    (fai / "native-host").write_text(f"#!/bin/sh\nexec '{sys.executable}' '{fai}/src/native-host.js' \"$@\"\n")
    for number, selection in enumerate((CLAUDE, CODEX, OPENCODE), 1):
        turn, answers = go([browser(), browser("fai_browser_act"), browser("fai_browser_open", task=value),
                            browser("fai_browser_act")], selection)
        assert answers[0][0] and "\n\nfai_browser_open: " in answers[0][1], answers[0]
        assert answers[1] == [False, "Open a tab first"] and answers[3] == [True, "Clicked"], answers
        assert answers[2] == [True, "Orders [redacted secret] [picture of 5004 bytes]"], answers[2]
        until(lambda: (fai / "src/released").exists() and len((fai / "src/released").read_text().split()) >= number, timeout=10)
        assert len((fai / "src/started").read_text().split()) == number, "one connection serves a turn"
        assert len((fai / "src/released").read_text().split()) == number, "the tab was not given back"
    print("✓ On all three harnesses the owner's agent opens a page in their browser through FAI, sees it, and "
          "gives the tab back when its turn ends", flush=True)
    before = (fai / "src/started").read_text()
    turn = start([browser("fai_browser_open")], CODEX, remote=h.USER)
    until(lambda: sql(f"SELECT status FROM runs WHERE id='{turn['id']}'") not in ("queued", "running"), timeout=60)
    assert (fai / "src/started").read_text() == before, "a member's run used the owner's browser"
    (fai / "native-host").unlink()
    print("✓ A member's agent is never offered the owner's browser", flush=True)

    # ---- A test box needs this run's lease; `test_box` takes one.
    assert sql(f"SELECT count(*) FROM project_environments WHERE machine_id IN ('{box}','{vm}')") == "0"
    turn, answers = go([run("box1", "true"), {"tool": "test_box", "args": {"action": "take", "machine": "box1", "platform": "linux", "why": "try it"}},
                        run("box1", "echo hi > ~/.bash_login; touch screenshot.png; whoami >/dev/null; echo ok; exit 4"),
                        {"tool": "test_box", "args": {"action": "send"}},
                        {"tool": "test_box", "args": {"action": "extend", "minutes": 60}},
                        {"tool": "test_box", "args": {"action": "release"}}, run("box1", "test ! -e screenshot.png && rm ~/.bash_login"),
                        {"tool": "test_box", "args": {"action": "release"}}, run("box1", "true")])
    assert answers[0] == [False, "Take box1 first. This run does not hold it."], answers[0]
    held = json.loads(answers[1][1])
    assert held["state"] == "held" and held["mode"] == "rolling" and held["minutes_left"] >= 44, held
    assert "exit code 4" in answers[2][1] and answers[2][1].endswith("ok\n"), answers[2]
    assert json.loads(answers[3][1])["path"].startswith("~/work/"), answers[3]
    assert json.loads(answers[4][1])["minutes_left"] >= 59, answers[4]
    back = json.loads(answers[5][1])
    assert back["state"] == "cleanup" and "sc box" not in answers[5][1] and "release it again" in back["guidance"], back
    assert json.loads(answers[7][1]) == {"state": "released", "result": "clean"}, answers[7]
    assert answers[8] == answers[0], answers[8]
    assert testbox.BOX not in json.dumps(answers)
    # The box is fine; the server's own Tailscale client is not.
    turn = start([{"tool": "test_box", "args": {"action": "take", "machine": "box1", "platform": "linux", "why": "try it"}}, {"mark": "held"},
                  {"await": "broken"}, run("box1", "touch ~/reached"), {"mark": "tried"}, {"await": "mended"},
                  {"tool": "test_box", "args": {"action": "release"}}])
    until(lambda: (out / "held").exists())
    with testbox.broken_client(h):
        (out / "broken").touch()
        until(lambda: (out / "tried").exists())
    (out / "mended").touch()
    answers = seen(3)
    assert answers[1] == [False, "The server could not start its connection to box1. The command did not run."], answers
    assert json.loads(answers[2][1]) == {"state": "released", "result": "clean"}, answers
    print("✓ A Claude Code build takes a test box, works there, sends its checkout and gives it back clean; "
          "without the lease the box is refused, and a connection the server cannot start is named", flush=True)

    # A snapshot box: the same tool keeps its images.
    api(f"machines/{vm}/test-box", {"revision": 1, "reset": "snapshots", "vm": testbox.DOMAIN, "snapshot": "clean"})
    use = lambda action, **args: {"tool": "test_box", "args": {"action": action, **args}}
    turn, answers = go([use("take", machine="box2", image="ready"), use("take", machine="box2"),
                        run("box2", "echo tools > ~/deps"), use("save"), use("save", image="ready"),
                        run("box2", "cat ~/deps"), use("release"),
                        use("take", machine="box2"), run("box2", "cat ~/deps"), use("release")])
    assert answers[0][1].startswith("This project has no Ready image yet."), answers[0]
    assert json.loads(answers[1][1])["image"] == "fresh" and answers[3][0] is False, answers[:4]
    kept = json.loads(answers[4][1])
    assert kept["state"] == "held" and kept["saved"] == {"image": "ready", "gen": 1}, kept
    assert answers[5][1].endswith("tools\n") and answers[8][1].endswith("tools\n"), answers
    assert json.loads(answers[7][1])["image"] == "ready", answers[7]
    assert vm not in [e["id"] for e in api(url + "/environments")["environments"]]
    print("✓ With the tool, a Claude Code build saves a snapshot box as Ready and the next take starts there",
          flush=True)

    # ---- People: a member reaches the project's current machine and its
    # boxes, not every machine an admin attached. Without access, nothing.
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    turn, answers = go([run("Untagged", "touch ~/reached"), {"tool": "run_on_machine", "args": {}}], CODEX, remote=h.USER)
    available = f"This project's machines: {pool}."
    assert answers == [[False, "No such machine here. " + available], [True, available]], answers
    # The agent is at work with its tools: before that, they are not even offered.
    turn = start([{"mark": "there"}, {"await": "go"}, {"tool": "run_on_machine", "args": {}}], CODEX, remote=h.USER)
    until(lambda: (out / "there").exists())
    sql(f"DELETE FROM members WHERE project_id='{pid}' AND login='{h.USER}'")
    (out / "go").touch()
    assert seen(1) == [[False, "This turn has ended, or access to the project was removed."]], seen(1)
    until(lambda: sql(f"SELECT status FROM runs WHERE id='{turn['id']}'") != "running", timeout=60)
    sql(f"INSERT INTO members(project_id,login,role) VALUES ('{pid}','{h.USER}','user')")
    print("✓ A member is refused a machine that is not the project's current one, and everything once access is "
          "removed mid-turn", flush=True)

    # ---- An Ask has no machine tools: the fixtures check the exact list.
    for selection in (CLAUDE, CODEX, OPENCODE):
        wait(api(url + "/runs", {"kind": "ask", "prompt": "Ask about sums", "selection": selection}), "complete")

    # ---- The owner's audit shows what ran.
    text = sql("SELECT count(*) FROM machine_commands WHERE finished_at IS NULL")
    assert text == "0", text

    confined(h, project, home, go)


def confined(h, project, home, go):
    """From inside a real confined build: no agent, key, control socket or
    Git password can be reached, and no connection to an SSH port."""
    opened = []

    def listen(path):
        path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
        s = socket.socket(socket.AF_UNIX)
        s.bind(str(path))
        s.listen()
        opened.append(s)
        return path

    folder = Path(tempfile.mkdtemp(prefix="ssh-", dir="/tmp"))
    try:
        sockets = [Path(h.env["SSH_AUTH_SOCK"])] + [listen(p) for p in (
            folder / "agent.1", home / ".ssh/agent/s.fixture", home / ".ssh/control-prod",
            home / ".1password/agent.sock", home / ".bitwarden-ssh-agent.sock",
            home / ".cache/git/credential/socket", home / ".git-credential-cache/socket",
            home / "runtime/keyring/ssh")]
        files = [home / ".config/git/credentials", home / ".git-credentials", home / ".ssh/id_ed25519",
                 home / ".ssh/config"]
        for path in files:
            path.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
            if not path.exists():
                path.write_text("https://example:example0000@git.example.test\n")
        # Kept to the end: a port given free again can become another suite's server.
        probe = socket.socket()
        probe.bind(("127.0.0.1", 0))
        closed = probe.getsockname()[1]
        script = f"""python3 -I - <<'PY'
import os, socket
def tries(p):
    s = socket.socket(socket.AF_UNIX)
    try:
        s.connect(p)
        return "REACHED"
    except OSError:
        return "no"
def reads(p):
    try:
        return "READ" if open(p).read() else "empty"
    except OSError:
        return "no"
def port(n):
    try:
        socket.create_connection(("127.0.0.1", n), timeout=2)
        return "open"
    except OSError as e:
        return e.strerror
print([tries(p) for p in {[str(p) for p in sockets]!r}])
print([reads(p) for p in {[str(p) for p in files]!r}])
print(port(22), "/", port({closed}))
print("SSH_AUTH_SOCK" in os.environ, sorted(os.listdir({str(home / '.ssh')!r})))
PY
ssh-add -l 2>&1 | head -1
printf 'protocol=https\\nhost=git.example.test\\n\\n' | GIT_TERMINAL_PROMPT=0 git -c credential.helper=store credential fill 2>&1 | grep -c password
ssh -F none -o BatchMode=yes -o StrictHostKeyChecking=no builder.example.ts.net true 2>&1 | wc -l"""
        api = h.request
        url = f"projects/{project['id']}"
        current = lambda: next(p for p in api("state?project=" + project["id"])["projects"] if p["id"] == project["id"])
        for mode in ("approve", "full"):
            api(url, {**current(), "commands": mode})
            for selection, person in ((CLAUDE, {}), (CODEX, {}), (CODEX, {"remote": h.USER})):
                _, (text,) = go([{"shell": script}], selection, **person)
                lines = text.splitlines()
                assert lines[0] == str(["no"] * len(sockets)), (mode, selection, person, text)
                assert "READ" not in lines[1], (mode, selection, person, text)
                refused = "Permission denied" if network_rules() else "Connection refused"
                assert lines[2] == f"{refused} / Connection refused", text
                assert lines[3] == "False []", text
                assert "Could not open a connection to your authentication agent" in lines[4], text
                assert lines[5] == "0", text
        # The host's own agent and files are untouched.
        assert sockets[0].is_socket() and files[0].read_text().startswith("https://")
        print("✓ Inside a confined build, for the owner and a member, in both command modes: no SSH agent, key, "
              "control socket or saved Git password is reachable, and the SSH port is refused", flush=True)
    finally:
        for s in opened:
            s.close()
        shutil.rmtree(folder)


def network_rules():
    """Whether this kernel has Landlock network rules (ABI 4, Linux 6.7)."""
    import ctypes
    return ctypes.CDLL(None).syscall(444, None, 0, 1) >= 4
