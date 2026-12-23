"""Background jobs from an Ask, for the stand-in CLIs (tests/posture.py)."""
import json
import subprocess


def ask(request, shell="/bin/sh"):
    """Start a job through the shell the CLI gives its model, or read what it
    did in the follow-up the person asked for."""
    def sc(line):
        return json.loads(subprocess.check_output([shell, "-c", "sc job " + line], text=True))

    if "ASK_JOB" in request:
        started = sc("start --json --label 'From an Ask' -- sh -c 'echo changed > calculator.py && cat calculator.py'")
        return f" Job {started['id']} started."
    last = sc("list --json")["jobs"][-1]
    return " Job said " + sc(f"tail --json {last['id']}")["log"].strip() + "."
