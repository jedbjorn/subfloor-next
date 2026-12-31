"""The agent side of integration.py --testbox, run by fixture-codex inside a
DEV turn. It uses only `sc box`. The request names a scenario and a folder
where it records what it saw for the harness."""
import json
from pathlib import Path
import re
import subprocess
import time


def sc(*args, status=0):
    proc = subprocess.run(["sc", "box", args[0], "--json", *args[1:]], capture_output=True, text=True,
                          timeout=600)
    assert status is None or proc.returncode == status, (args, proc.returncode, proc.stdout, proc.stderr)
    result = json.loads(proc.stdout) if proc.stdout.strip() else {"error": proc.stderr.strip()}
    return {**result, "exit": proc.returncode}


def take():
    held = sc("take", "--why", "install test on a clean box", "--for", "30m", "--wait", "30")
    assert held["state"] == "held" and held["minutes_left"] >= 29, held
    return held


def test_files_scenario(take, save, wait):
    """The project's test files on a held box: read, never written, kept
    between commands, and gone once the project drops them."""
    take()
    read = 'cat "$SF_TEST_FILES/fams/Door.rfa"; echo; echo "$SF_TEST_FILES"; ls "$SF_TEST_FILES"'
    # Two commands at once, while the box gets the files for the first time.
    both = [subprocess.Popen(["sc", "box", "run", "--json", "--", "sh", "-c", read], text=True,
                             stdout=subprocess.PIPE, stderr=subprocess.PIPE) for _ in range(2)]
    both = [(proc, proc.communicate(timeout=300)) for proc in both]
    record = {"both": [{**json.loads(out or "{}"), "exit": proc.returncode, "error": err}
                       for proc, (out, err) in both],
              "first": sc("run", "--", "sh", "-c", read),
              "write": sc("run", "--", "sh", "-c", 'echo x >> "$SF_TEST_FILES/fams/Door.rfa"', status=None)}
    save("first", record)
    wait("changed")
    record = {"second": sc("run", "--", "sh", "-c", 'cat "$SF_TEST_FILES/fams/Door.rfa"; ls -R "$SF_TEST_FILES"')}
    record["release"] = sc("release")
    save("second", record)


def agent(request):
    scenario, folder = re.search(r"TESTBOX (\w+) (\S+)", request).groups()
    out = Path(folder)
    record = {}

    def save(name, found=None):
        (out / (name + ".json")).write_text(json.dumps(record if found is None else found))

    def wait(name):
        for _ in range(300):
            if (out / name).exists():
                return
            time.sleep(0.1)
        raise AssertionError("no " + name)

    if scenario == "first_login":
        record["take"] = sc("take", "--box", "bench", "--why", "first login", "--wait", "90")
        record["run"] = sc("run", "--", "sh", "-c", 'test "$USER" = tester')
        record["release"] = sc("release")
        save(scenario)
        return
    if scenario == "testfiles":
        test_files_scenario(take, save, wait)
        return
    if scenario == "testcancel":
        take()
        sc("put")
        sc("run", "--", "sh", "-c", 'cp "$SF_TEST_FILES/samples/big model.rvt" "$TMPDIR/private"')
        save("testcancel")
        wait("go")
        return
    if scenario == "nextproject":
        take()
        sc("run", "--", "sh", "-c", 'test -s "$SF_TEST_FILES/other.bin" && test ! -e "$TMPDIR/private" '
           '&& test ! -e ~/work && test "$(cat ~/.cache/shared-tool)" = current')
        save("nextproject")
        wait("go")
        sc("release")
        return
    if scenario in ("first_use", "repair", "second_failure"):
        with (out / "dispatches").open("a") as calls:
            calls.write("DEV\n")
        args = ["--capability", "shellcheck"] if scenario == "first_use" else []
        record["take"] = sc("take", "--box", "box1", "--why", "check guest readiness", *args)
        if scenario == "first_use":
            record["run"] = sc("run", "--", "shellcheck", "calculator.py")
        else:
            record["run"] = sc("check", "--requires", "shellcheck", "--", "sh", "-c",
                               'git rev-parse HEAD >> "$SF_BOX_ROOT/fake-state/candidates"; shellcheck calculator.py',
                               status=127 if scenario == "second_failure" else 0)
        record["release"] = sc("release")
        save(scenario)
        return
    if scenario == "hold":
        record["take"] = take()
        record["list"] = sc("list")
        record["run"] = sc("run", "--timeout", "30", "--", "sh", "-c", "echo hello; echo oops >&2; exit 3",
                           status=3)
        record["put"] = sc("put")
        record["made"] = sc("run", "--", "sh", "-c",
                            'test -f ~/work/*/calculator.py && touch ~/made-by-agent "$SF_BOX_ROOT/etc/run-setting" '
                            '&& echo "temporary.service enabled" >> "$SF_BOX_ROOT/fake-state/units-enabled" && echo ok')
        save("hold-1")
        wait("go")
        # Refused only while someone waits: the test says which.
        record["extend"] = sc("extend", "15m", status=None)
        record["next"] = sc("run", "--", "echo", "second test")
        record["first"] = sc("release", status=3)
        record["cleanup"] = sc("run", "--", "sh", "-c",
                               'rm -f ~/made-by-agent "$SF_BOX_ROOT/etc/run-setting" && '
                               'sed -i "/^temporary.service enabled$/d" "$SF_BOX_ROOT/fake-state/units-enabled"')
        record["second"] = sc("release")
        save("hold-2")
    elif scenario == "pooled":
        record["take"] = sc("take", "--platform", "linux", "--capability", "git", "--why", "first free")
        record["release"] = sc("release")
        save("pooled")
    elif scenario == "withdraw":
        sc("take", "--box", "box1", "--why", "live tag test")
        save("started")
        wait("go")
        save("withdraw", sc("run", "--", "touch", "forbidden", status=1))
    elif scenario == "temporary":
        take()
        save("held")
        wait("go")
        sc("release", status=3)
        save("returned", sc("release", status=4))
    elif scenario == "dirty":
        take()
        sc("run", "--", "sh", "-c", 'echo "nginx 1.24" >> "$SF_BOX_ROOT/fake-state/packages"; '
           "echo 'LISTEN 0 511 0.0.0.0:8080 0.0.0.0:* users:((\"nginx\",pid=7,fd=6))' "
           '>> "$SF_BOX_ROOT/fake-state/ports"')
        record["first"] = sc("release", status=3)
        record["second"] = sc("release", "--note", "nginx was installed before this run", status=4)
        save("dirty")
    elif scenario == "blocked":
        record["take"] = sc("take", "--box", "box1", "--why", "should not get it", "--wait", "90", status=None)
        save("blocked")
    elif scenario in ("uncertain", "uncertain_check"):
        take()
        root = Path((out / "root").read_text())
        (root / ".drop-check").touch()
        args = ["check", "--requires", "shellcheck"] if scenario == "uncertain_check" else ["run"]
        record["run"] = sc(*args, "--", "sh", "-c", "echo once >> ~/count; echo done", status=125)
        record["first"] = sc("release", status=3)
        sc("run", "--", "sh", "-c", "rm -f ~/count")
        record["second"] = sc("release", status=4)
        save(scenario)
    elif scenario == "die":
        record["take"] = take()
        record["put"] = sc("put")
        save("die")
    elif scenario == "insist":
        # Only this machine, through its failed starts.
        record["take"] = sc("take", "--box", "box1", "--why", "start again", "--wait", "240")
        record["release"] = sc("release")
        save("insist")
    elif scenario == "snap":
        record["take"] = sc("take", "fresh", "--why", "install from zero", "--for", "30m", "--wait", "60")
        record["list"] = sc("list")
        record["made"] = sc("run", "--", "sh", "-c", "touch ~/made-by-agent && echo made")
        record["put"] = sc("put")
        record["git"] = sc("run", "--", "sh", "-c",
                           "cd ~/work/* && git log --format=%s && git rev-parse --short=12 HEAD && "
                           "git status --porcelain && cat calculator.py")
        record["release"] = sc("release")
        save("snap")
    elif scenario == "snapdie":
        record["take"] = sc("take", "fresh", "--why", "crash test", "--wait", "60", status=None)
        if record["take"].get("state") == "held":
            record["made"] = sc("run", "--", "touch", "dead-holder-file")
        save("snapdie")
    elif scenario == "snapcancel":
        sc("take", "--box", "box2", "--why", "cancel before handoff")
        sc("run", "--", "touch", "cancelled")
        save("snapcancel")
        wait("go")
    elif scenario == "snapother":
        record["ready"] = sc("take", "ready", "--box", "box2", "--why", "private image", status=1)
        record["take"] = sc("take", "--box", "box2", "--why", "new project")
        record["list"] = sc("list")
        sc("run", "--", "sh", "-c", 'test ! -e cancelled && test "$(cat "$SF_BOX_ROOT/opt/system")" = "updated 1"')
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
    elif scenario == "snapsave":
        # Update the system, keep it as Fresh, install, keep that as Ready.
        record["take"] = sc("take", "fresh", "--why", "build the images", "--wait", "60")
        sc("run", "--", "sh", "-c", "mkdir -p ~/.config/gh; echo x > ~/.config/gh/hosts.yml")
        record["credentials"] = sc("save", "fresh", status=1)
        sc("run", "--", "rm", "-r", ".config/gh")
        sc("run", "--", "rmdir", ".config")
        sc("run", "--", "touch", "project-data")
        record["workspace"] = sc("save", "fresh", status=1)
        sc("run", "--", "rm", "project-data")
        sc("run", "--", "sh", "-c", '"$SF_BOX_ROOT/fakebin/pacman" -S system')
        sc("run", "--", "sh", "-c", 'echo private > "$SF_BOX_ROOT/srv/test-db"')
        record["data"] = sc("save", "fresh", status=1)
        sc("run", "--", "sh", "-c", 'rm "$SF_BOX_ROOT/srv/test-db"')
        record["fresh"] = sc("save", "fresh")
        sc("put")
        record["checkout"] = sc("save", "fresh", status=1)
        sc("run", "--", "sh", "-c", 'echo dependencies >> "$SF_BOX_ROOT/opt/system"')
        record["ready"] = sc("save", "ready")
        record["after"] = sc("run", "--", "sh", "-c", 'cat "$SF_BOX_ROOT/opt/system"; test ! -e ~/work')
        record["not fresh"] = sc("save", "fresh", status=1)
        record["release"] = sc("release")
        save("snapsave")
    elif scenario == "snapuse":
        # Without an image: Ready. Then from zero.
        record["take"] = sc("take", "--box", "box2", "--why", "use the images", "--wait", "60")
        record["on ready"] = sc("run", "--", "sh", "-c", 'cat "$SF_BOX_ROOT/opt/system"')
        sc("release")
        record["fresh"] = sc("take", "fresh", "--why", "from zero", "--wait", "60")
        record["on fresh"] = sc("run", "--", "sh", "-c", 'cat "$SF_BOX_ROOT/opt/system"')
        sc("run", "--", "sh", "-c", '"$SF_BOX_ROOT/fakebin/pacman" -S system')
        record["newer"] = sc("save", "fresh")
        sc("release")
        record["stale"] = sc("take", "ready", "--box", "box2", "--why", "outdated dependencies", status=1)
        record["behind"] = sc("take", "--box", "box2", "--why", "an older Ready", "--wait", "60")
        record["release"] = sc("release")
        save("snapuse")
    elif scenario in ("snaprefuse", "snapbad"):
        sc("take", "fresh", "--why", "failed image", "--wait", "60")
        sc("run", "--", "sh", "-c", '"$SF_BOX_ROOT/fakebin/pacman" -S system')
        if scenario == "snapbad":
            sc("run", "--", "sh", "-c", 'touch "$SF_BOX_ROOT/.no-boot"')
        record["save"] = sc("save", "fresh", status=1)
        record["again"] = sc("take", "fresh", "--box", "box2", "--why", "after the bad image", "--wait", "60", status=1)
        save(scenario)
    elif scenario == "snapblocked":
        name = (out / "machine").read_text() if (out / "machine").exists() else "box2"
        record["take"] = sc("take", "fresh", "--box", name, "--why", "should not get it", "--wait", "360", status=None)
        save("snapblocked")
    elif scenario in ("browser", "snapbrowser"):
        # The Browser add-on's files and variables, then a clean release.
        image = ["fresh", "--box", "box2"] if scenario == "snapbrowser" else ["--box", "box1"]
        record["take"] = sc("take", *image, "--why", "browser tests", "--for", "30m", "--wait", "90")
        record["env"] = sc("run", "--", "sh", "-c",
                           'echo "$PLAYWRIGHT_BROWSERS_PATH|$PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD|'
                           '$SF_PLAYWRIGHT_VERSION|$SF_CHROME"; "$SF_CHROME"')
        record["release"] = sc("release")
        save(scenario)
    elif scenario == "live":
        name = (out / "machine").read_text()
        record["take"] = sc("take", "fresh", "--box", name, "--why", "live snapshot check", "--for", "30m", "--wait", "840")
        record["run"] = sc("run", "--timeout", "60", "--", "uname", "-s")
        record["code"] = sc("run", "--", "sh", "-c", "echo out; echo err >&2; exit 3", status=3)
        record["put"] = sc("put")
        record["git"] = sc("run", "--", "sh", "-c", "cd ~/work/* && git rev-parse --short=12 HEAD && "
                           "git status --porcelain && test -f calculator.py && echo checkout")
        sc("run", "--", "sh", "-c", "echo dependencies > ~/live-deps")
        record["ready"] = sc("save", "ready")
        record["after"] = sc("run", "--", "sh", "-c", "cat ~/live-deps; ls ~/work 2>/dev/null; true")
        record["release"] = sc("release")
        record["again"] = sc("take", "--box", name, "--why", "start from Ready", "--for", "30m", "--wait", "840")
        record["on ready"] = sc("run", "--", "cat", "live-deps")
        record["second"] = sc("release")
        record["fresh"] = sc("take", "fresh", "--box", name, "--why", "start from Fresh", "--for", "30m", "--wait", "840")
        record["on fresh"] = sc("run", "--", "sh", "-c", "test ! -e ~/live-deps && test ! -e ~/work && echo clean")
        record["third"] = sc("release")
        save("live")

