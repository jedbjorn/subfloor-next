"""The agent side of integration.py --testbox, run by fixture-codex inside a
DEV turn. Commands go through the machine tools; box checkout, copy and release
use `sc box`. The request names a scenario and a folder where it records what
it saw for the harness."""
import json
from pathlib import Path
import re
import shlex
import subprocess
import time


def sc(*args, status=0):
    proc = subprocess.run(["sc", "box", args[0], "--json", *args[1:]], capture_output=True, text=True,
                          timeout=600)
    assert status is None or proc.returncode == status, (args, proc.returncode, proc.stdout, proc.stderr)
    result = json.loads(proc.stdout) if proc.stdout.strip() else {"error": proc.stderr.strip()}
    return {**result, "exit": proc.returncode}


def taken():
    held = sc("take", "--why", "install test on a clean box", "--wait", "30")
    assert held["state"] == "held" and held["since"] > 0, held
    return held


def test_files_scenario(take, save, wait, start, finish, run):
    """The project's test files on a held box: read, never written, kept
    between commands, and gone once the project drops them."""
    take()
    read = 'cat "$SF_TEST_FILES/fams/Door.rfa"; echo; echo "$SF_TEST_FILES"; ls "$SF_TEST_FILES"'
    # Two commands at once, while the box gets the files for the first time.
    both = [finish(start("sh", "-c", read)) for _ in range(2)]
    record = {"both": both,
              "first": run("sh", "-c", read),
              "write": run("sh", "-c", 'echo x >> "$SF_TEST_FILES/fams/Door.rfa"', status=None)}
    save("first", record)
    wait("changed")
    record = {"second": run("sh", "-c", 'cat "$SF_TEST_FILES/fams/Door.rfa"; ls -R "$SF_TEST_FILES"')}
    record["release"] = sc("release")
    save("second", record)


def agent(request, call):
    scenario, folder = re.search(r"TESTBOX (\w+) (\S+)", request).groups()
    out = Path(folder)
    record = {}
    command = {}

    def save(name, found=None):
        (out / (name + ".json")).write_text(json.dumps(record if found is None else found))

    def wait(name):
        for _ in range(300):
            if (out / name).exists():
                return
            time.sleep(0.1)
        raise AssertionError("no " + name)

    def machine():
        ok, text = call("test_box", {"action": "list"})
        if not ok:
            return None
        boxes = json.loads(text)["boxes"]
        return next((b["name"] for b in boxes if b.get("mine")), None)

    def parse(ok, text):
        if not ok:
            if "effect is unknown" in text:
                return {"state": "uncertain", "message": text, "exit": 125}
            return {"error": text, "exit": 1}
        if " is still running " in text:
            match = re.search(r"Command (\d+)", text)
            return {"state": "running", "id": int(match[1]), "exit": 0}
        match = re.search(r"ended with exit code (-?\d+)\.", text)
        if match:
            body = ""
            if "\nOutput:\n" in text:
                body = text.split("\nOutput:\n", 1)[1]
            elif ":\n" in text and "Output bytes " in text:
                body = text.split(":\n", 1)[1]
            return {"state": "exited", "exit_code": int(match[1]), "exit": int(match[1]),
                    "output": {"stdout": body, "stderr": "", "truncated": "Output bytes " in text}}
        if " was stopped" in text:
            return {"state": "stopped", "message": text, "exit": 125}
        return {"state": "uncertain", "message": text, "exit": 125}

    def start(*args, wait_seconds=0):
        words = [str(word) for word in args]
        text = words[2] if len(words) >= 3 and words[0] == "sh" and words[1] == "-c" else shlex.join(words)
        name = machine()
        if name is None:
            return {"error": "This run no longer holds a box.", "exit": 1}
        ok, said = call("run_on_machine", {"machine": name, "command": text, "wait_seconds": wait_seconds})
        return parse(ok, said)

    def finish(started):
        if "id" not in started:
            return started
        ok, said = call("machine_output", {"id": started["id"], "wait_seconds": 240})
        return parse(ok, said)

    def run(*args, status=0, wait=240, machine_name=None):
        words = list(args)
        if "--timeout" in words:
            i = words.index("--timeout")
            del words[i:i + 2]
        if words[:1] == ["--"]:
            words = words[1:]
        words = [str(word) for word in words]
        text = words[2] if len(words) >= 3 and words[0] == "sh" and words[1] == "-c" else shlex.join(words)
        name = machine_name or machine()
        if name is None:
            reply = {"error": "This run no longer holds a box.", "exit": 1}
        else:
            ok, said = call("run_on_machine", {"machine": name, "command": text, "wait_seconds": wait})
            reply = parse(ok, said)
        if "id" in reply:
            reply = finish(reply)
        code = reply.get("exit_code", reply.get("exit", 0))
        if status is not None:
            assert code == status, (args, reply)
        return reply

    if scenario == "first_login":
        record["take"] = sc("take", "--box", "bench", "--why", "first login", "--wait", "90")
        record["run"] = run("sh", "-c", 'test "$USER" = tester')
        record["release"] = sc("release")
        save(scenario)
        return
    if scenario == "testfiles":
        test_files_scenario(taken, save, wait, start, finish, run)
        return
    if scenario == "testcancel":
        taken()
        sc("put")
        run("sh", "-c", 'cp "$SF_TEST_FILES/samples/big model.rvt" "$TMPDIR/private"')
        save("testcancel")
        wait("go")
        return
    if scenario == "nextproject":
        taken()
        run("sh", "-c", 'test -s "$SF_TEST_FILES/other.bin" && test ! -e "$TMPDIR/private" '
            '&& test ! -e ~/work && test "$(cat ~/.cache/shared-tool)" = current')
        save("nextproject")
        wait("go")
        sc("release")
        return
    if scenario == "first_use":
        with (out / "dispatches").open("a") as calls:
            calls.write("DEV\n")
        record["missing"] = sc("take", "--box", "box1", "--why", "example capability check", "--capability", "shellcheck", status=1)
        record["take"] = sc("take", "--box", "box1", "--why", "check guest readiness")
        record["install"] = run("sh", "-c",
                                '"$SF_BOX_ROOT/fakebin/pacman" -S --needed --noconfirm -- shellcheck')
        record["run"] = run("shellcheck", "calculator.py")
        record["release"] = sc("release")
        save(scenario)
        return
    if scenario == "hold":
        record["take"] = taken()
        record["list"] = sc("list")
        record["run"] = run("sh", "-c", "echo hello; echo oops >&2; exit 3", status=3)
        record["put"] = sc("put")
        record["made"] = run("sh", "-c",
                            'test -f ~/work/*/calculator.py && touch ~/made-by-agent "$SF_BOX_ROOT/etc/run-setting" '
                            '&& echo "temporary.service enabled" >> "$SF_BOX_ROOT/fake-state/units-enabled" && echo ok')
        save("hold-1")
        wait("go")
        record["next"] = run("echo", "second test")
        record["release"] = sc("release")
        save("hold-2")
    elif scenario == "pooled":
        record["take"] = sc("take", "--platform", "linux", "--capability", "git", "--why", "first free")
        record["release"] = sc("release")
        save("pooled")
    elif scenario == "withdraw":
        held = sc("take", "--box", "box1", "--why", "live tag test")
        save("started")
        wait("go")
        save("withdraw", run("touch", "forbidden", status=1, machine_name=held["box"]))
    elif scenario == "dirty":
        taken()
        run("sh", "-c", 'echo "nginx 1.24" >> "$SF_BOX_ROOT/fake-state/packages"; '
            "echo 'LISTEN 0 511 0.0.0.0:8080 0.0.0.0:* users:((\"nginx\",pid=7,fd=6))' "
            '>> "$SF_BOX_ROOT/fake-state/ports"')
        record["release"] = sc("release")
        save("dirty")
    elif scenario == "blocked":
        record["take"] = sc("take", "--box", "box1", "--why", "should not get it", "--wait", "90", status=None)
        save("blocked")
    elif scenario == "uncertain":
        taken()
        root = Path((out / "root").read_text())
        (root / ".drop").touch()
        (root / ".drop-check").touch()
        record["run"] = run("sh", "-c", "echo once >> ~/count; echo done", status=125)
        record["release"] = sc("release")
        save(scenario)
    elif scenario == "die":
        record["take"] = taken()
        record["put"] = sc("put")
        save("die")
    elif scenario == "insist":
        # Only this machine, through its failed starts.
        record["take"] = sc("take", "--box", "box1", "--why", "start again", "--wait", "240")
        record["release"] = sc("release")
        save("insist")
    elif scenario == "snap":
        record["take"] = sc("take", "fresh", "--why", "install from zero", "--wait", "60")
        record["list"] = sc("list")
        record["made"] = run("sh", "-c", "touch ~/made-by-agent && echo made")
        record["put"] = sc("put")
        record["git"] = run("sh", "-c",
                            "cd ~/work/* && git log --format=%s && git rev-parse --short=12 HEAD && "
                            "git status --porcelain && cat calculator.py")
        run("sh", "-ec",
            "cd ~/work/* && rm -rf .git && echo example > example-result.txt && "
            "truncate -s 67108865 example-too-large.bin && touch 'example:odd.txt'")
        record["release"] = sc("release")
        save("snap")
    elif scenario == "snapdie":
        record["take"] = sc("take", "fresh", "--why", "crash test", "--wait", "60", status=None)
        if record["take"].get("state") == "held":
            record["made"] = run("touch", "dead-holder-file")
        save("snapdie")
    elif scenario == "snapcancel":
        sc("take", "--box", "box2", "--why", "cancel before handoff")
        run("touch", "cancelled")
        save("snapcancel")
        wait("go")
    elif scenario == "snapother":
        record["ready"] = sc("take", "ready", "--box", "box2", "--why", "private image", status=1)
        record["take"] = sc("take", "--box", "box2", "--why", "new project")
        record["list"] = sc("list")
        run("sh", "-c", 'test ! -e cancelled && test "$(cat "$SF_BOX_ROOT/opt/system")" = "updated 1"')
        record["release"] = sc("release")
        save("snapother")
    elif scenario == "snaphold":
        record["take"] = sc("take", "--box", "box2", "--why", "release with an injected fault", "--wait", "60")
        save("snaphold-1")
        for _ in range(300):
            if (out / "go").exists():
                break
            time.sleep(0.1)
        record["release"] = sc("release", status=4)
        save("snaphold-2")
    elif scenario == "snapready":
        record["take"] = sc("take", "ready", "--box", "box2", "--why", "wants deps", "--wait", "5", status=None)
        save("snapready")
    elif scenario == "snapblocked":
        name = (out / "machine").read_text() if (out / "machine").exists() else "box2"
        record["take"] = sc("take", "fresh", "--box", name, "--why", "should not get it", "--wait", "360", status=None)
        save("snapblocked")
    elif scenario in ("browser", "snapbrowser"):
        # The Browser add-on's files and variables, then a clean release.
        image = ["fresh", "--box", "box2"] if scenario == "snapbrowser" else ["--box", "box1"]
        record["take"] = sc("take", *image, "--why", "browser tests", "--wait", "90")
        record["env"] = run("sh", "-c",
                            'echo "$PLAYWRIGHT_BROWSERS_PATH|$PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD|'
                            '$SF_PLAYWRIGHT_VERSION|$SF_CHROME"; "$SF_CHROME"')
        record["release"] = sc("release")
        save(scenario)
    elif scenario == "live":
        name = (out / "machine").read_text()
        record["take"] = sc("take", "fresh", "--box", name, "--why", "live snapshot check", "--wait", "840")
        record["run"] = run("uname", "-s")
        record["code"] = run("sh", "-c", "echo out; echo err >&2; exit 3", status=3)
        record["put"] = sc("put")
        record["git"] = run("sh", "-c", "cd ~/work/* && git rev-parse --short=12 HEAD && "
                            "git status --porcelain && test -f calculator.py && echo checkout")
        run("sh", "-c", "echo dependencies > ~/live-deps")
        record["ready"] = sc("save", "ready")
        record["after"] = run("sh", "-c", "cat ~/live-deps; ls ~/work 2>/dev/null; true")
        record["release"] = sc("release")
        record["again"] = sc("take", "--box", name, "--why", "start from Ready", "--wait", "840")
        record["on ready"] = run("cat", "live-deps")
        record["second"] = sc("release")
        record["fresh"] = sc("take", "fresh", "--box", name, "--why", "start from Fresh", "--wait", "840")
        record["on fresh"] = run("sh", "-c", "test ! -e ~/live-deps && test ! -e ~/work && echo clean")
        record["third"] = sc("release")
        save("live")
