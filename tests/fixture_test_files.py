"""The agent side of integration.py --test-files, run by fixture-codex inside a
DEV turn. It records what its turn sees of the project's test files. The
request ends with the folder it records into; MACHINE_RUN also reads one file
on the paired machine through the machine tools."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess


def sc(*args, status=0):
    proc = subprocess.run(["sc", "test-files", *args, "--json"], capture_output=True, text=True, timeout=120)
    assert proc.returncode == status, (args, proc.returncode, proc.stdout, proc.stderr)
    return json.loads(proc.stdout) if proc.stdout.strip() else {"error": proc.stderr.strip()}


def agent(request, rules, call):
    out = Path(request.split()[-1])
    root = os.environ.get("SF_TEST_FILES")
    record = {"folder": root, "told": [line for line in (rules or "").splitlines() if "test file" in line]}
    if root:
        door = Path(root, "fams/Door.rfa")
        record["door"] = door.read_text()
        try:
            door.write_text("changed")
            record["wrote"] = True
        except OSError:
            record["wrote"] = False
        # Only this project's folder is there, without the other projects'.
        record["beside"] = sorted(os.listdir(Path(root).parent))
    if "LIST" in request:
        record["list"] = sc("list")
    if "CHANGE" in request:
        # The turn's own checkout, which the host can read.
        folder = Path("made")
        folder.mkdir()
        made = folder / "fixture.rfa"
        made.write_text("made by the agent")
        record["add"] = sc("add", str(folder), "--note", "Input for the addition test")
        record["again"] = sc("add", str(folder))
        record["there"] = Path(root, "made/fixture.rfa").read_text()
        made.write_text("another")
        record["differs"] = sc("add", str(folder), status=1)
        record["noted"] = sc("list")["notes"]
        record["removed"] = sc("remove", "made")
        made.unlink()
        folder.rmdir()
        # What cannot be added is named, with why.
        odd = Path("odd")
        (odd / "closed").mkdir(parents=True)
        (odd / "good.txt").write_text("fine")
        (odd / "link").symlink_to("good.txt")
        open(os.path.join(os.fsencode(odd), b"bad\xff.txt"), "wb").close()
        (odd / "closed").chmod(0)
        try:
            record["odd"] = sc("add", str(odd), status=1)
            record["said"] = subprocess.run(["sc", "test-files", "add", str(odd)], capture_output=True, text=True,
                                            timeout=120).stdout
        finally:
            (odd / "closed").chmod(0o700)
        sc("remove", "odd")
        shutil.rmtree(odd)
        # A folder the turn may not read is named, not listed.
        record["hidden"] = sc("add", "/proc/1", status=1)
    def on_machine(wait=30):
        return call("run_on_machine", {"machine": "Dev guest", "wait_seconds": wait,
                                       "command": 'cat "$SF_TEST_FILES/fams/Door.rfa"; echo; ls "$SF_TEST_FILES"'})

    borrow = "MACHINE_RUN" in request or "TWO" in request
    if borrow:
        ok, loan = call("test_box", {"action": "take", "machine": "Dev guest", "why": "read test files"})
        assert ok and json.loads(loan)["state"] == "held", loan
    if "MACHINE_RUN" in request:
        record["machine"] = [on_machine(), on_machine()]
        later = Path("later")
        later.write_text("added between two commands")
        sc("add", str(later))
        record["machine"].append(on_machine())
        sc("remove", "later")
        later.unlink()
    if "TWO" in request:
        # Both are on their way before either has ended.
        started = [on_machine(0), on_machine(0)]
        record["two"] = [call("machine_output", {"id": int(re.search(r"Command (\d+)", said)[1]),
                                                 "wait_seconds": 60}) for _, said in started]
    if borrow:
        ok, result = call("test_box", {"action": "release"})
        assert ok and json.loads(result)["result"] == "clean", result
    (out / "agent.json").write_text(json.dumps(record))
