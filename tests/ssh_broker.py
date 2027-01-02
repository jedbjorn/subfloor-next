"""Commands on other machines through the host (src/environments/broker.rs),
and no SSH of a turn's own (src/runner/confine.rs): integration.py --ssh-broker.
Machines are folders behind a fake Tailscale and a fake `ssh`; nothing here
opens a connection to another device."""
import base64
import json
from pathlib import Path
import secrets
import shutil
import socket
import sys
import tempfile
import time
import uuid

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
        return turn, results(ended(lambda: json.loads(sql(
            "SELECT json_build_object('status',status,'progress',progress,'answer',answer) "
            f"FROM runs WHERE id='{turn['id']}'")), "verified", timeout=90))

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
        # Rolling guests return automatically.
        machine = box if name == "box1" else vm if name == "box2" else testbox.discovered(h, MACHINES[name][0])
        guest = testbox.Box(h, machine, pid, other)
        until(lambda: not guest.lease(), "the interrupted loan to end")
        assert guest.view()["state"] != "needs_look", guest.view()

    # ---- A command runs on an allowed machine, on all three harnesses.
    script = "echo \"it's $HOME\"; pwd\necho oops >&2\nexit 3"
    for selection in (CLAUDE, CODEX, OPENCODE):
        turn, (listed, ran, second) = borrowed("Builder", [{"tool": "run_on_machine", "args": {}}, run("builder", script),
                                          run("Builder", "echo again")], selection)
        assert listed[0] and listed[1].splitlines()[0] == names and "held by This turn" in listed[1], listed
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

    # Binary data goes both ways through the same shared box connection.
    def copy(action, path):
        return {"tool": "test_box", "args": {"action": action, "machine": "Builder",
                "local_path": path, "remote_path": "example-copy.bin"}}

    turn, (prepared, pushed, pulled, compared) = go([
        {"shell": "printf '\\000\\377example\\n' > example-copy.src; echo example prepared"},
        copy("push", "example-copy.src"),
        copy("pull", "example-copy.out"),
        {"shell": "cmp example-copy.src example-copy.out && rm example-copy.src example-copy.out && echo example copied"},
    ])
    assert prepared.strip() == "example prepared" and compared.strip() == "example copied", (prepared, compared)
    assert pushed == pulled == [True, "Copied 10 bytes."], (pushed, pulled)
    assert (builder / "example-copy.bin").read_bytes() == b"\x00\xffexample\n"
    (builder / "example-copy.bin").unlink()
    assert [r[3:] for r in rows(turn)] == [
        ["Copy project file to box", "exited", "0"], ["Copy box file to project", "exited", "0"],
    ]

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
    after = [json.loads(row) for row in (hosts / "ssh.log").read_text().splitlines()[len(before):]]
    cleanup = base64.b64encode((h.ROOT / "src/runner/boxes/cleanup.py").read_bytes()).decode()
    assert {host for host, _ in after} <= {"builder-ssh", "silent-ssh"}, after
    assert [host for host, cmd in after if not any(cleanup in arg for arg in cmd)] == ["silent-ssh"], after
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
    entry = api("vault/entries", {"name": "example machine key", "kind": "custom", "value": value})
    assert entry
    entry_id = entry["id"]
    key = next(item for item in api("vault")["entries"] if item["id"] == entry_id)
    api(f"vault/entries/{entry_id}/test-key", {"revision": key["revision"], "test_key": True})
    keyed = run("Builder", 'test -n "$SF_TEST_KEY_EXAMPLE_MACHINE_KEY" && printf "%s\n" "$SF_TEST_KEY_EXAMPLE_MACHINE_KEY"')
    keyed["args"]["keys"] = ["example machine key"]
    turn, answers = borrowed("Builder", [keyed, run("Builder", 'test -z "$SF_TEST_KEY_EXAMPLE_MACHINE_KEY"')])
    assert answers[0][0] and "[redacted secret]" in answers[0][1] and value not in answers[0][1], answers
    receipts = api(f"runs/{turn['id']}/machine-commands")["commands"]
    assert len(receipts) == 2 and all(r["machine"] == "Builder" and r["exit_code"] == 0 for r in receipts), receipts
    assert value not in json.dumps(receipts)
    assert answers[1][0] and "exit code 0" in answers[1][1], answers
    (builder / "token").write_text(value + "\n")
    (builder / "shape").write_text(shape + "\n")
    # The value straddles where the returned end begins.
    (builder / "cut").write_text("a" * 99 + "\n" + value + "b" * (16384 - 21) + "\n")
    turn, answers = borrowed("Builder", [run("Builder", "cat ~/token; cat ~/shape"), run("Builder", "cat ~/cut"), output(**{"from": 0}),
                        run("Builder", "echo " + value + " > /dev/null")] )
    text = json.dumps(answers)
    assert "[redacted secret]" in answers[0][1] and "[redacted secret]" in answers[1][1], answers[0]
    assert not any(value[i:i + 12] in text for i in range(len(value) - 12)), "a piece of the value came through"
    assert shape not in text and answers[3][0], answers
    assert value not in sql("SELECT string_agg(command,' ') FROM machine_commands")
    found = until(lambda: len(found := [f for f in api("exposure")["findings"]
                                        if any(p["surface"] == "machine output" and p["run"] == turn["id"] for p in f["places"])]) >= 2
                  and found)
    assert {f["kind"] for f in found} == {"vault", "shape"}, found
    assert all(p["direction"] == "command" for f in found for p in f["places"] if p["surface"] == "machine output")
    print("✓ A vault value in output is removed even where a page cuts it, is not kept with the command, and "
          "both it and an unknown key shape are exposure notices", flush=True)

    # ---- Windows uses the common pool and its approved connection.
    machine = testbox.discovered(h, MACHINES["Studio"][0])
    turn, answers = go([run("Studio", "touch ~/reached")])
    assert not answers[0][0] and "No approved connection" in answers[0][1], answers
    assert not (hosts / "studio-ssh/reached").exists()
    returned("Studio")
    sql(f"UPDATE dev_machines SET runner='studio-ssh',revision=revision+1 WHERE id='{machine}'")
    _, answers = go([run("Studio", "echo 'example café'; exit 7")])
    assert answers[0][0] and answers[0][1].endswith("ended with exit code 7.\nOutput:\nexample café\n"), answers
    returned("Studio")

    studio = hosts / "studio-ssh"
    desktop = lambda tool="", machine="studio", **args: {"tool": "windows_desktop", "args": {
        "machine": machine, **({"tool": tool, "args": args} if tool else {})}}
    picture = " [picture of 900008 bytes]"
    for selection in (CLAUDE, CODEX, OPENCODE):
        returned("Studio")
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
        # One live session serves the turn.
        assert len((studio / "attached").read_text().split()) == 1
        assert [(r[0], r[3], r[4]) for r in rows(turn)] == [
            ("Studio", 'windows_desktop act {"action":"type","text":"Ada"}', "exited"),
            ("Studio", 'windows_desktop act {"action":"fly"}', "exited")], rows(turn)
        pids = (studio / "attached").read_text().split()
        until(lambda: not any(Path(f"/proc/{p}").exists() for p in pids), "the desktop client to go")
    print("✓ On all three harnesses a build sees a Windows desktop with an automatic checkout and types into it", flush=True)
    send = {"tool": "test_box", "args": {"action": "send", "machine": "Studio"}}
    release = {"tool": "test_box", "args": {"action": "release", "machine": "Studio"}}
    old_temp = studio / ".sf" / ("checkout-" + str(uuid.uuid4()))
    old_temp.mkdir(parents=True)
    old_work = studio / "work" / other.replace("-", "")[:12]
    old_work.mkdir(parents=True, exist_ok=True)
    (old_work / "example.txt").write_text("example closed work")
    turn, (prepared, _, copied, _, copied_again) = go([
        {"shell": "printf example > example-uncommitted.txt; echo example prepared"},
        desktop("observe"),
        send,
        {"shell": "printf 'example second' > example-uncommitted.txt"},
        send,
    ])
    assert prepared.strip() == "example prepared" and copied[0] and copied_again[0], (prepared, copied, copied_again)
    assert json.loads(copied[1])["uncommitted"] and json.loads(copied_again[1])["uncommitted"]
    file = next((studio / "work").glob("*/example-uncommitted.txt"))
    assert file.read_text() == "example second"
    dispatched = [cmd for host, cmd in map(json.loads, (hosts / "ssh.log").read_text().splitlines())
                  if host == "studio-ssh" and any(cleanup in arg for arg in cmd)]
    open_work = sql(f"""SELECT string_agg(r.status,',') FROM runs r JOIN conversations c ON c.id=r.conversation_id
        WHERE c.project_id='{other}' AND r.status IN ('queued','running','blocked') AND NOT r.cancel_requested""")
    assert not old_temp.exists() and not old_work.exists(), (
        old_temp.exists(), old_work.exists(), len(dispatched), open_work)
    returned("Studio")
    _, (_, _, sent, released) = go([
        {"shell": "printf 'example next turn' > example-uncommitted.txt"},
        desktop("observe"),
        send,
        release,
    ])
    assert sent[0] and released[0] and file.read_text() == "example next turn", (sent, released)

    # A desktop that ends mid-call, one with a withdrawn tag and one nobody signed in to.
    turn, answers = go([desktop("act", action="crash"), desktop("act", action="type", text=value),
                        desktop("observe")])
    assert answers[0] == [False, "The desktop of Studio did not answer. The connection closed. Look at it again "
                                 "before you repeat an input."], answers[0]
    assert answers[1] == [True, "done"], answers[1]
    assert answers[2][0] and value not in answers[2][1], answers[2]
    assert [r[4] for r in rows(turn)] == ["lost", "exited"] and value not in json.dumps(rows(turn)), rows(turn)
    turn = start([desktop("wait", until="settled")])
    until(lambda: (studio / "waiting").exists())
    tag("Studio", False)
    assert seen(1)[0] == [False, "Stopped: this run may no longer use Studio."], seen(1)
    wait(turn, "verified", timeout=60)
    tag("Studio", True)
    returned("Studio")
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

    # ---- The first command checks out the box. A later one can take it again after release.
    assert sql(f"SELECT count(*) FROM project_environments WHERE machine_id IN ('{box}','{vm}')") == "0"
    turn, answers = go([run("box1", "true"), {"tool": "test_box", "args": {"action": "take", "machine": "box1", "platform": "linux", "why": "try it"}},
                        run("box1", "echo hi > ~/.bash_login; touch screenshot.png; whoami >/dev/null; echo ok; exit 4"),
                        {"tool": "test_box", "args": {"action": "send"}},
                        {"tool": "test_box", "args": {"action": "list"}},
                        {"tool": "test_box", "args": {"action": "release"}}, run("box1", "true")])
    assert answers[0][0] and "exit code 0" in answers[0][1], answers[0]
    held = json.loads(answers[1][1])
    assert held["state"] == "held" and held["mode"] == "rolling" and held["since"] > 0, held
    assert "exit code 4" in answers[2][1] and answers[2][1].endswith("ok\n"), answers[2]
    assert json.loads(answers[3][1])["path"].startswith("~/work/"), answers[3]
    assert any(b["mine"] and b["name"] == "box1" for b in json.loads(answers[4][1])["boxes"]), answers[4]
    assert json.loads(answers[5][1]) == {"state": "released", "result": "clean"}, answers[5]
    assert answers[6][0] and "exit code 0" in answers[6][1], answers[6]
    assert testbox.BOX not in json.dumps(answers)
    returned("box1")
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
          "the first command checks it out, and a connection the server cannot start is named", flush=True)

    # Snapshot work in one checkout survives until return and is gone on the next checkout.
    api(f"machines/{vm}/test-box", {"revision": 1, "reset": "snapshots", "vm": testbox.DOMAIN, "snapshot": "clean"})
    use = lambda action, **args: {"tool": "test_box", "args": {"action": action, **args}}
    turn, answers = go([run("box2", "echo example > ~/deps"), run("box2", "cat ~/deps"),
                        use("release"), run("box2", "test ! -e ~/deps"), use("release")])
    assert answers[0][0] and answers[1][1].endswith("example\n") and answers[3][0], answers
    assert all(json.loads(answers[index][1])["result"] == "reset" for index in (2, 4))
    changed, answers = go([run("box2", "true"), use("send", machine="box2"),
        run("box2", "cd ~/work/* && ssh-keygen -q -t ed25519 -N '' -C example -f ~/example-key "
            "&& echo '# example edit' >> calculator.py && sed 's/^/# /' ~/example-key >> calculator.py "
            "&& echo example > example-result.txt"),
        use("release", machine="box2")])
    assert all(ok for ok, _ in answers), answers
    kept = sql(f"SELECT id FROM outputs WHERE run_id='{changed['id']}' AND kind='archive'")
    assert kept
    import io
    import tarfile
    data = api(f"outputs/{kept}", raw=True)[1]
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:gz") as archive:
        patch = archive.extractfile("./changes.patch").read()
        assert b"+# example edit\n+# [redacted secret]" in patch, patch
        # Every key of this kind starts with its name, openssh-key-v1.
        assert b"b3BlbnNzaC1rZXktdjE" not in patch and b"OPENSSH" not in patch, patch
        assert archive.extractfile("./files/example-result.txt").read() == b"example\n"
    assert vm not in [e["id"] for e in api(url + "/environments")["environments"]]
    print("✓ An automatic snapshot checkout keeps work until release, then the next checkout starts clean", flush=True)

    # ---- People: a member reaches the project's current machine and its
    # boxes, not every machine an admin attached. Without access, nothing.
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    turn, answers = go([run("Untagged", "touch ~/reached"), {"tool": "run_on_machine", "args": {}}], CODEX, remote=h.USER)
    available = f"This project's machines: {pool}."
    assert answers[0] == [False, "No such machine here. " + available], answers
    assert answers[1][0] and answers[1][1].splitlines()[0] == available, answers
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

    # ---- The fixtures check the machine tools offered to each Ask harness.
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
