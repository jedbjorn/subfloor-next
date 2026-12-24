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


def install(h, home):
    """Before the daemon starts: a signed-in owner's SSH and Git leftovers,
    the fake tailnet, and the machines."""
    permissions.ssh_setup(h.env, home)
    testbox.install(h)
    folder = h.state.parent / "testbox"
    status = json.loads((folder / "status.json").read_text())
    for name, (address, _) in MACHINES.items():
        tags = {"Live site": ["tag:sf-test", "tag:sf-prod"], "Untagged": []}.get(name, ["tag:sf-test"])
        status["Peer"][name] = {"HostName": address.split(".")[0], "DNSName": address + ".",
                                "OS": "windows" if name == "Studio" else "linux",
                                "Tags": tags, "Online": True}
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
    script = hosts / "ssh"
    script.write_text((h.ROOT / "tests/ssh_broker_transport.py").read_text())
    script.chmod(0o700)
    h.env["SF_DEV_SSH"] = str(script)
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

    def start(steps, selection=CLAUDE, **person):
        shutil.rmtree(out, ignore_errors=True)
        out.mkdir()
        script = json.dumps({"steps": steps, "out": str(out)})
        return api(url + "/runs", {"kind": "build", "prompt": f"Correct addition MACHINES {script} END",
                                   "selection": selection}, **person)

    def results(row):
        return json.loads(row["answer"].split(" Machines ", 1)[1].rstrip("."))

    def go(steps, selection=CLAUDE, **person):
        turn = start(steps, selection, **person)
        until = time.monotonic() + 90
        while time.monotonic() < until:
            row = json.loads(sql("SELECT json_build_object('status',status,'progress',progress,'answer',answer) "
                                 f"FROM runs WHERE id='{turn['id']}'"))
            if row["status"] not in ("queued", "running"):
                assert row["status"] == "verified", row
                return turn, results(row)
            time.sleep(.1)
        raise AssertionError("run did not finish")

    def seen(count, timeout=20):
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            try:
                found = json.loads((out / "steps.json").read_text())
                if len(found) >= count:
                    return found
            except (OSError, ValueError):
                pass
            time.sleep(.05)
        raise AssertionError((count, (out / "steps.json").read_text() if (out / "steps.json").exists() else "nothing"))

    def rows(turn):
        return [r.split("|") for r in sql(
            "SELECT machine,login,role,command,state,coalesce(exit_code::text,'') FROM machine_commands "
            f"WHERE run_id='{turn['id']}' ORDER BY id").splitlines()]

    def quiet(path):
        """Nothing writes this file any more."""
        until = time.monotonic() + 10
        while time.monotonic() < until:
            before = path.read_text()
            time.sleep(.5)
            if path.read_text() == before:
                return True
        return False

    run = lambda machine, command, pause=0, **extra: {"tool": "run_on_machine",
                                             "args": {"machine": machine, "command": command,
                                                      **({"wait_seconds": pause} if pause else {})}, **extra}
    output = lambda **args: {"tool": "machine_output", "args": {"id": "$last", **args}}

    ids = {name: register(pid, name) for name in MACHINES if name not in ("Elsewhere", "Studio")}
    register(other, "Elsewhere")

    # ---- A command runs on an allowed machine, on all three harnesses.
    script = "echo \"it's $HOME\"; pwd\necho oops >&2\nexit 3"
    for selection in (CLAUDE, CODEX, OPENCODE):
        turn, (listed, ran, second) = go([{"tool": "run_on_machine", "args": {}}, run("builder", script),
                                          run("Builder", "echo again")], selection)
        assert listed == [True, "This project's machines: Builder (linux), Detour (linux), Live site (linux), "
                                "Silent (linux), Untagged (linux)."], listed
        ok, text = ran
        number = text.split()[1]
        assert ok and text == (f"Command {number} on Builder ended with exit code 3.\nOutput:\n"
                               f"it's {builder}\n{builder}\noops\n"), text
        assert second[0] and "exit code 0" in second[1] and second[1].endswith("again\n"), second
        kept = sql(f"SELECT machine,project_id,login,role,command,state,exit_code FROM machine_commands WHERE id={number}")
        assert kept == f"Builder|{pid}|local|DEV|{script}|exited|3", kept
        assert not any(a in json.dumps([listed, ran, second]) for a in ("example.ts.net", "builder-ssh\"")), ran
    print("✓ A build on Claude Code, Codex and OpenCode runs a command on its machine and gets the output and "
          "exit code; who, project, machine, command and exit are on record", flush=True)

    # ---- What is refused, and nothing reaches those machines.
    before = (hosts / "ssh.log").read_text().splitlines()
    turn, answers = go([run(name, "touch reached") for name in
                        ("Elsewhere", "Local", "localhost", "127.0.0.1", "subfloor.example.ts.net",
                         "elsewhere.example.ts.net", "elsewhere-ssh", "dev@Builder", "-oProxyCommand=true",
                         "Live site", "Untagged", "Detour", "Silent")])
    names = ("This project's machines: Builder (linux), Detour (linux), Live site (linux), Silent (linux), "
             "Untagged (linux).")
    assert answers[:9] == [[False, "No such machine here. " + names]] * 9, answers[:9]
    assert answers[9] == [False, "The host cannot use Live site now. Production devices cannot be used for dev."], answers[9]
    assert answers[10] == [False, "The host cannot use Untagged now. The device must carry tag:sf-test."], answers[10]
    assert answers[11] == [False, "The host cannot use Detour now. Its SSH alias leads to another machine."], answers[11]
    assert answers[12] == [False, "Silent did not answer. The command did not run."], answers[12]
    after = (hosts / "ssh.log").read_text().splitlines()[len(before):]
    assert [json.loads(line)[0] for line in after] == ["silent-ssh"], after
    assert not list(hosts.glob("*/reached")), list(hosts.glob("*/reached"))
    assert [(r[0], r[4]) for r in rows(turn)] == [("Live site", "refused"), ("Untagged", "refused"),
                                                  ("Detour", "refused"), ("Silent", "unanswered")], rows(turn)
    print("✓ Another project's machine, this server, an unknown or free-form name, production, an untagged device "
          "and an alias that leads elsewhere are refused before any connection", flush=True)

    # ---- A machine whose host key is unknown did answer: the client said no.
    (hosts / "silent-ssh/.unknown").touch()
    turn, answers = go([run("Silent", "touch reached")])
    (hosts / "silent-ssh/.unknown").unlink()
    assert answers == [[False, "Silent refused the connection. The command did not run."]], answers
    assert [(r[0], r[4]) for r in rows(turn)] == [("Silent", "refused")], rows(turn)

    # ---- Calls from another turn, repeated calls, and another turn's id.
    old = int(sql("SELECT max(id) FROM machine_commands"))
    turn, answers = go([run("Builder", "echo x >> forged", forge=True),
                        run("Builder", "echo x >> once; cat once", call="one"),
                        run("Builder", "echo x >> once; cat once", call="one"),
                        {"tool": "machine_output", "args": {"id": old}}], CODEX)
    assert answers[0]["code"] == -32601 and not (builder / "forged").exists(), answers[0]
    assert answers[1][0] and answers[1] == answers[2] and (builder / "once").read_text() == "x\n", answers
    assert answers[3] == [False, "No command of this turn has that id."], answers[3]
    assert len(rows(turn)) == 1, rows(turn)
    turn, answers = go([run("Builder", "echo x >> twice", call="toolu_one"),
                        run("Builder", "echo x >> twice", call="toolu_one")])
    assert answers[0] == answers[1] and (builder / "twice").read_text() == "x\n", answers
    print("✓ A call forged for another turn is refused, a replayed call answers without running again, and "
          "another turn's command cannot be read", flush=True)

    # ---- Long and noisy: a bounded end, the rest by position, stop.
    beat = "while :; do date +%s%N > {}; sleep 0.1; done"
    turn, answers = go([run("Builder", "seq 1 20000"), output(**{"from": 0})])
    total = sum(len(str(n)) + 1 for n in range(1, 20001))
    head, body = answers[0][1].split(":\n", 1)
    assert head.endswith(f"\nOutput bytes {total - 16384} to {total} of {total}; machine_output with id "
                         f"{head.split()[1]} and from reads the rest") and body.endswith("\n19999\n20000\n"), head
    assert len(body) == 16384 and answers[1][1].split(":\n", 1)[1].startswith("1\n2\n3\n"), answers[1][1][:200]
    # Stopped by the agent: the command and what it started end on the machine.
    turn = start([run("Builder", f"echo up; ({beat.format('kid')}) & {beat.format('loud')}", 3),
                  output(stop=True), run("Builder", "echo after")])
    row = wait(turn, "verified", timeout=60)
    answers = results(row)
    assert "is still running on Builder. machine_output waits for it, reads more or stops it.\nOutput:\nup" \
        in answers[0][1], answers[0]
    assert "on Builder was stopped.\nOutput:\nup\n" in answers[1][1], answers[1]
    assert quiet(builder / "kid") and quiet(builder / "loud")
    assert [r[4] for r in rows(turn)] == ["stopped", "exited"], rows(turn)
    # Stopped by the person.
    (builder / "loud").unlink()
    turn = start([run("Builder", beat.format("loud"))])
    until = time.monotonic() + 30
    while not (builder / "loud").exists() and time.monotonic() < until:
        time.sleep(.05)
    until = time.monotonic() + 10
    progress = lambda: sql(f"SELECT progress FROM runs WHERE id='{turn['id']}'")
    while progress() != "Running a command on Builder" and time.monotonic() < until:
        time.sleep(.1)
    assert progress() == "Running a command on Builder", progress()
    api(f"runs/{turn['id']}/cancel", {})
    wait(turn, "cancelled", timeout=30)
    assert quiet(builder / "loud")
    assert [r[4] for r in rows(turn)] == ["stopped"], rows(turn)
    print("✓ Noisy output comes as a bounded end with the rest by position; a stop by the agent or the person "
          "ends the remote command and its children", flush=True)

    # ---- Losing the machine ends a running command.
    (builder / "loud").unlink()
    turn = start([run("Builder", beat.format("loud"))])
    until = time.monotonic() + 30
    while not (builder / "loud").exists() and time.monotonic() < until:
        time.sleep(.05)
    env = next(e for e in api(url + "/environments")["environments"] if e["id"] == ids["Builder"])
    api(url + "/environments", {"action": "detach", "id": ids["Builder"], "revision": env["settings_revision"]})
    ok, text = seen(1)[0]
    assert not ok and "was stopped: this run may no longer use Builder." in text, text
    assert quiet(builder / "loud")
    wait(turn, "verified", timeout=60)
    api(url + "/environments", {"action": "attach", "id": ids["Builder"]})
    print("✓ A machine detached mid-command stops the command there", flush=True)

    # ---- So does the owner taking back its connection.
    config = h.state / "dev_ssh_config"
    manual = config.read_text()

    def grant(name, platform):
        address, alias = MACHINES[name]
        config.write_text(f"# subfloor-dev {alias} tailscale {platform} {address} name={name}\nHost {alias}\n"
                          f"    HostName {address}\n    User dev\n    IdentityFile ~/.ssh/dev\n    IdentitiesOnly yes\n")

    grant("Builder", "linux")
    (builder / "loud").unlink()
    turn = start([run("Builder", beat.format("loud"))])
    until = time.monotonic() + 30
    while not (builder / "loud").exists() and time.monotonic() < until:
        time.sleep(.05)
    config.write_text(config.read_text() + "\n# An unrelated line\n")
    time.sleep(3)
    assert sql(f"SELECT state FROM machine_commands WHERE run_id='{turn['id']}'") == "running"
    config.write_text(manual)
    ok, text = seen(1)[0]
    assert not ok and "was stopped: this run may no longer use Builder." in text, text
    assert quiet(builder / "loud")
    wait(turn, "verified", timeout=60)
    print("✓ Taking back a machine's connection stops the command there", flush=True)

    # ---- A secret in the output, whole or cut by a page.
    value = "sk-test-" + secrets.token_hex(24)
    shape = "ghp" + "_" + secrets.token_hex(18)
    entry = api("vault/entries", {"name": "Machine key", "kind": "custom", "value": value})
    assert entry
    (builder / "token").write_text(value + "\n")
    (builder / "shape").write_text(shape + "\n")
    # The value straddles where the returned end begins.
    (builder / "cut").write_text("a" * 99 + "\n" + value + "b" * (16384 - 21) + "\n")
    turn, answers = go([run("Builder", "cat token; cat shape"), run("Builder", "cat cut"), output(**{"from": 0}),
                        run("Builder", "echo " + value + " > /dev/null")] )
    text = json.dumps(answers)
    assert "[redacted secret]" in answers[0][1] and "[redacted secret]" in answers[1][1], answers[0]
    assert not any(value[i:i + 12] in text for i in range(len(value) - 12)), "a piece of the value came through"
    assert value not in sql("SELECT string_agg(command,' ') FROM machine_commands")
    until = time.monotonic() + 15
    while time.monotonic() < until:
        found = [f for f in api("exposure")["findings"]
                 if any(p["surface"] == "machine output" and p["run"] == turn["id"] for p in f["places"])]
        if len(found) >= 2:
            break
        time.sleep(.1)
    assert {f["kind"] for f in found} == {"vault", "shape"}, found
    assert all(p["direction"] == "command" for f in found for p in f["places"] if p["surface"] == "machine output")
    print("✓ A vault value in output is removed even where a page cuts it, is not kept with the command, and "
          "both it and an unknown key shape are exposure notices", flush=True)

    # ---- A Windows machine's desktop.
    studio = hosts / "studio-ssh"
    desktop = lambda tool="", machine="studio", **args: {"tool": "windows_desktop", "args": {
        "machine": machine, **({"tool": tool, "args": args} if tool else {})}}
    register(pid, "Studio", "windows")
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
                               [False, "Name a Windows machine. This project's machines: Studio (windows)."]], answers[1:]
        # One connection served the turn, and what changed something is on record.
        assert len((studio / "attached").read_text().split()) == 1
        assert [(r[0], r[3], r[4]) for r in rows(turn)] == [
            ("Studio", 'windows_desktop act {"action":"type","text":"Ada"}', "exited"),
            ("Studio", 'windows_desktop act {"action":"fly"}', "exited")], rows(turn)
        until = time.monotonic() + 10
        pid_there = int((studio / "attached").read_text())
        while Path(f"/proc/{pid_there}").exists() and time.monotonic() < until:
            time.sleep(.1)
        assert not Path(f"/proc/{pid_there}").exists(), "the desktop stayed connected after its turn"
    print("✓ On all three harnesses a build sees a Windows desktop as text and pictures and types into it, over "
          "one connection that ends with its turn", flush=True)

    # A desktop that ends mid-call, one that is detached, and one nobody signed in to.
    turn, answers = go([desktop("act", action="crash"), desktop("act", action="type", text=value),
                        desktop("observe")])
    assert answers[0] == [False, "The desktop of Studio did not answer. The connection closed. Look at it again "
                                 "before you repeat an input."], answers[0]
    assert answers[2][0] and "[redacted secret]" in answers[2][1] and value not in answers[2][1], answers[2]
    assert [r[4] for r in rows(turn)] == ["lost", "exited"] and value not in json.dumps(rows(turn)), rows(turn)
    turn = start([desktop("wait", until="settled")])
    until = time.monotonic() + 30
    while not (studio / "waiting").exists() and time.monotonic() < until:
        time.sleep(.05)
    env = next(e for e in api(url + "/environments")["environments"] if e["name"] == "Studio")
    api(url + "/environments", {"action": "detach", "id": env["id"], "revision": env["settings_revision"]})
    assert seen(1) == [[False, "Stopped: this run may no longer use Studio."]], seen(1)
    wait(turn, "verified", timeout=60)
    api(url + "/environments", {"action": "attach", "id": env["id"]})
    # The same when the owner takes back its connection, in a call and between two.
    for steps in ([desktop("wait", until="settled")], [desktop("observe"), {"await": "go"}, desktop("observe")]):
        (studio / "waiting").unlink(missing_ok=True)
        (studio / "attached").unlink(missing_ok=True)
        grant("Studio", "windows")
        turn = start(steps)
        if len(steps) == 1:
            until = time.monotonic() + 30
            while not (studio / "waiting").exists() and time.monotonic() < until:
                time.sleep(.05)
            config.write_text(manual)
            assert seen(1) == [[False, "Stopped: this run may no longer use Studio."]], seen(1)
        else:
            assert seen(1)[0][0], seen(1)
            first = (studio / "attached").read_text()
            config.write_text(manual)
            (out / "go").touch()
            seen(2)
            assert (studio / "attached").read_text() != first, "the taken-back connection was used again"
        wait(turn, "verified", timeout=60)
    (studio / ".signed-out").touch()
    turn, answers = go([desktop("observe")])
    assert answers == [[False, "Desktop control on Studio did not start. It said: Desktop startup failed on port "
                               "8765: no one is signed in to the desktop"]], answers
    env = next(e for e in api(url + "/environments")["environments"] if e["name"] == "Studio")
    api(url + "/environments", {"action": "detach", "id": env["id"], "revision": env["settings_revision"]})
    print("✓ A desktop that ends, is detached or has nobody signed in says so in one sentence, and a typed vault "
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
        until = time.monotonic() + 10
        while time.monotonic() < until and (not (fai / "src/released").exists() or
                                            len((fai / "src/released").read_text().split()) < number):
            time.sleep(.1)
        assert len((fai / "src/started").read_text().split()) == number, "one connection serves a turn"
        assert len((fai / "src/released").read_text().split()) == number, "the tab was not given back"
    print("✓ On all three harnesses the owner's agent opens a page in their browser through FAI, sees it, and "
          "gives the tab back when its turn ends", flush=True)
    before = (fai / "src/started").read_text()
    turn = start([browser("fai_browser_open")], CODEX, remote=h.USER)
    until = time.monotonic() + 60
    while sql(f"SELECT status FROM runs WHERE id='{turn['id']}'") in ("queued", "running") and time.monotonic() < until:
        time.sleep(.1)
    assert (fai / "src/started").read_text() == before, "a member's run used the owner's browser"
    (fai / "native-host").unlink()
    print("✓ A member's agent is never offered the owner's browser", flush=True)

    # ---- A test box needs this run's lease; `test_box` takes one.
    box = api(f"projects/{pid}/environments", {"action": "register", "machine": {
        "name": "Test box", "kind": "tailscale", "address": testbox.BOX, "platform": "linux"}})["id"]
    api(f"machines/{box}/test-box", {"revision": 1})
    turn, answers = go([run("Test box", "true"), {"tool": "test_box", "args": {"action": "take", "why": "try it"}},
                        run("test box", "echo hi > made; whoami >/dev/null; echo ok; exit 4"),
                        {"tool": "test_box", "args": {"action": "send"}},
                        {"tool": "test_box", "args": {"action": "extend", "minutes": 60}},
                        {"tool": "test_box", "args": {"action": "release"}}, run("Test box", "rm made"),
                        {"tool": "test_box", "args": {"action": "release"}}, run("Test box", "true")])
    assert answers[0] == [False, "Take Test box first. This run does not hold it."], answers[0]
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
    turn = start([{"tool": "test_box", "args": {"action": "take", "why": "try it"}}, {"mark": "held"},
                  {"await": "broken"}, run("Test box", "touch reached"), {"mark": "tried"}, {"await": "mended"},
                  {"tool": "test_box", "args": {"action": "release"}}])
    until = time.monotonic() + 30
    while not (out / "held").exists() and time.monotonic() < until:
        time.sleep(.05)
    with testbox.broken_client(h):
        (out / "broken").touch()
        while not (out / "tried").exists() and time.monotonic() < until:
            time.sleep(.05)
    (out / "mended").touch()
    answers = seen(3)
    assert answers[1] == [False, "The server could not start its connection to Test box. The command did not run."], answers
    assert json.loads(answers[2][1]) == {"state": "released", "result": "clean"}, answers
    print("✓ A Claude Code build takes a test box, works there, sends its checkout and gives it back clean; "
          "without the lease the box is refused, and a connection the server cannot start is named", flush=True)

    # A snapshot box: the same tool keeps its images.
    vm = api(f"projects/{pid}/environments", {"action": "register", "machine": {
        "name": "Snap box", "kind": "tailscale", "address": testbox.VMBOX, "platform": "linux"}})["id"]
    api(f"machines/{vm}/test-box", {"revision": 1, "reset": "snapshots", "vm": testbox.DOMAIN, "snapshot": "clean"})
    use = lambda action, **args: {"tool": "test_box", "args": {"action": action, **args}}
    turn, answers = go([use("take", machine="Snap box", image="ready"), use("take", machine="Snap box"),
                        run("Snap box", "echo tools > ~/deps"), use("save"), use("save", image="ready"),
                        run("Snap box", "cat ~/deps"), use("release"),
                        use("take", machine="Snap box"), run("Snap box", "cat ~/deps"), use("release")])
    assert answers[0][1].startswith("This project has no Ready image yet."), answers[0]
    assert json.loads(answers[1][1])["image"] == "fresh" and answers[3][0] is False, answers[:4]
    kept = json.loads(answers[4][1])
    assert kept["state"] == "held" and kept["saved"] == {"image": "ready", "gen": 1}, kept
    assert answers[5][1].endswith("tools\n") and answers[8][1].endswith("tools\n"), answers
    assert json.loads(answers[7][1])["image"] == "ready", answers[7]
    api(f"projects/{pid}/environments", {"action": "detach", "id": vm, "revision": next(
        e for e in api(url + "/environments")["environments"] if e["id"] == vm)["settings_revision"]})
    print("✓ With the tool, a Claude Code build saves a snapshot box as Ready and the next take starts there",
          flush=True)

    # ---- People: a member reaches the project's current machine and its
    # boxes, not every machine an admin attached. Without access, nothing.
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    turn, answers = go([run("Builder", "touch reached"), {"tool": "run_on_machine", "args": {}}], CODEX, remote=h.USER)
    assert answers == [[False, "No such machine here. This project's machines: Test box (linux test box)."],
                       [True, "This project's machines: Test box (linux test box)."]], answers
    # The agent is at work with its tools: before that, they are not even offered.
    turn = start([{"mark": "there"}, {"await": "go"}, {"tool": "run_on_machine", "args": {}}], CODEX, remote=h.USER)
    until = time.monotonic() + 30
    while not (out / "there").exists() and time.monotonic() < until:
        time.sleep(.05)
    sql(f"DELETE FROM members WHERE project_id='{pid}' AND login='{h.USER}'")
    (out / "go").touch()
    assert seen(1) == [[False, "This turn has ended, or access to the project was removed."]], seen(1)
    until = time.monotonic() + 60
    while sql(f"SELECT status FROM runs WHERE id='{turn['id']}'") == "running" and time.monotonic() < until:
        time.sleep(.1)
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
                path.write_text("https://someone:" + "fixture-password" + "@git.example.test\n")
        with socket.socket() as probe:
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
