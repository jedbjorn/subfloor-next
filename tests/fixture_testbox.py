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


def agent(request):
    scenario, folder = re.search(r"TESTBOX (\w+) (\S+)", request).groups()
    out = Path(folder)
    record = {}

    def save(name):
        (out / (name + ".json")).write_text(json.dumps(record))

    if scenario == "hold":
        record["take"] = take()
        record["list"] = sc("list")
        record["run"] = sc("run", "--timeout", "30", "--", "sh", "-c", "echo hello; echo oops >&2; exit 3",
                           status=3)
        record["put"] = sc("put")
        record["made"] = sc("run", "--", "sh", "-c",
                            "test -f ~/work/*/calculator.py && touch ~/made-by-agent && echo ok")
        save("hold-1")
        for _ in range(300):
            if (out / "go").exists():
                break
            time.sleep(0.1)
        record["first"] = sc("release", status=3)
        record["cleanup"] = sc("run", "--", "rm", "-f", "made-by-agent")
        record["second"] = sc("release")
        save("hold-2")
    elif scenario == "dirty":
        take()
        sc("run", "--", "sh", "-c", 'echo "nginx 1.24" >> "$SF_BOX_ROOT/var/lib/fake/packages"; '
           "echo 'LISTEN 0 511 0.0.0.0:8080 0.0.0.0:* users:((\"nginx\",pid=7,fd=6))' "
           '>> "$SF_BOX_ROOT/var/lib/fake/ports"')
        record["first"] = sc("release", status=3)
        record["second"] = sc("release", "--note", "nginx was installed before this run", status=4)
        save("dirty")
    elif scenario == "blocked":
        record["take"] = sc("take", "--why", "should not get it", "--wait", "20", status=None)
        save("blocked")
    elif scenario == "uncertain":
        take()
        root = Path((out / "root").read_text())
        (root / ".drop").touch()
        record["run"] = sc("run", "--", "sh", "-c", "echo once >> ~/count; echo done", status=125)
        record["first"] = sc("release", status=3)
        sc("run", "--", "rm", "-f", "count")
        record["second"] = sc("release")
        save("uncertain")
    elif scenario == "die":
        record["take"] = take()
        record["put"] = sc("put")
        save("die")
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
    elif scenario == "snaphold":
        record["take"] = sc("take", "--box", "Snap box", "--why", "release with an injected fault", "--wait", "60")
        save("snaphold-1")
        for _ in range(300):
            if (out / "go").exists():
                break
            time.sleep(0.1)
        record["release"] = sc("release", status=4)
        save("snaphold-2")
    elif scenario == "snapready":
        record["take"] = sc("take", "ready", "--why", "wants deps", "--wait", "5", status=None)
        save("snapready")
    elif scenario == "snapblocked":
        record["take"] = sc("take", "fresh", "--why", "should not get it", "--wait", "20", status=None)
        save("snapblocked")
    elif scenario in ("browser", "snapbrowser"):
        # The Browser add-on's files and variables, then a clean release.
        image = ["fresh"] if scenario == "snapbrowser" else []
        record["take"] = sc("take", *image, "--why", "browser tests", "--for", "30m", "--wait", "90")
        record["env"] = sc("run", "--", "sh", "-c",
                           'echo "$PLAYWRIGHT_BROWSERS_PATH|$PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD|'
                           '$SF_PLAYWRIGHT_VERSION|$SF_CHROME"; "$SF_CHROME"')
        record["release"] = sc("release")
        save(scenario)
    elif scenario == "live":
        record["take"] = sc("take", "fresh", "--why", "live snapshot check", "--for", "30m", "--wait", "840")
        record["run"] = sc("run", "--timeout", "60", "--", "uname", "-s")
        record["release"] = sc("release")
        save("live")

