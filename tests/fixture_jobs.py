"""Background jobs from an Ask, for the stand-in CLIs (tests/posture.py)."""
import json
import os
import subprocess


def release(request):
    """The agent's `sc release` calls for tests/releases.py, and what it read."""
    found = json.loads(request.split("RELEASE_SC ", 1)[1].splitlines()[0])
    answers = []
    for args in found:
        if args[0] == "look":
            # What a run sees of a folder on the server.
            answers.append([0, " ".join(os.listdir(args[1]))])
            continue
        done = subprocess.run(["sc", "release", *args], capture_output=True, text=True, timeout=100)
        answers.append([done.returncode, (done.stdout or done.stderr).strip()])
    return " RELEASE_SAID " + json.dumps(answers) + " RELEASE_END"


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
