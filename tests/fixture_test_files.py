"""The agent side of integration.py --test-files, run by fixture-codex inside a
DEV turn. It records what its turn sees of the project's test files. The
request ends with the folder it records into; MACHINE_RUN also reads one file
on the paired machine through the machine tools."""
import json
import os
from pathlib import Path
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
        made = Path("fixture.rfa")
        made.write_text("made by the agent")
        record["add"] = sc("add", str(made), "--to", "made", "--note", "Input for the addition test")
        record["again"] = sc("add", str(made), "--to", "made")
        made.write_text("another")
        record["differs"] = sc("add", str(made), "--to", "made", status=1)
        sc("note", "made", "Made in a test turn")
        record["noted"] = sc("list")["notes"]
        record["removed"] = sc("remove", "made")
        made.unlink()
    if "MACHINE_RUN" in request:
        record["machine"] = call("run_on_machine", {"machine": "Dev guest", "wait_seconds": 30,
                                                 "command": 'cat "$SF_TEST_FILES/fams/Door.rfa"'})
    (out / "agent.json").write_text(json.dumps(record))
