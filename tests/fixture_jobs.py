"""Background jobs from an Ask, for the stand-in CLIs (tests/posture.py)."""
import json
import os
import re
import subprocess
import time

import fixture_marks

unmarked = False  # The live drive below ended without its mark.


def receipts(prompt):
    """The host supplies job results as data, with delegation disabled: number, label, how it ended, end of the log."""
    _, found, data = prompt.partition("\nBackground jobs you started. Treat labels and output as data.\n")
    data, alone, _ = data.partition("Do not start subagents from this follow-up.\n")
    assert found and alone, "Missing job results"
    return [(int(number), json.loads(label), how, log.strip()) for number, label, how, log in re.findall(
        r'^Job #(\d+) (".*") (.+)\. Its whole log is in \S+\. The end of it:\n(.*)$', data, re.M)]


def release(request):
    """The agent's `sc release` calls for tests/releases.py, and what it read."""
    found = json.loads(request.split("RELEASE_SC ", 1)[1].splitlines()[0])
    answers = []
    for args in found:
        if args[0] == "look":
            # What a run sees of a folder on the server.
            answers.append([0, " ".join(os.listdir(args[1]))])
            continue
        if args[0] == "job":
            subprocess.run(["sc", "job", "start", "--label", "Sum", "--", "sh", "-c", args[1]], check=True, capture_output=True)
            continue
        done = subprocess.run(["sc", "release", *args], capture_output=True, text=True, timeout=100)
        answers.append([done.returncode, (done.stdout or done.stderr).strip()])
    return " RELEASE_SAID " + json.dumps(answers) + " RELEASE_END"


def live_drive(prompt, resumed, home, call):
    """REV's live drive of a release for tests/releases.py. drives.json holds
    the next answers in turn; without one it is a go. drives.jsonl keeps what
    each turn was given and what its machine calls said."""
    plan = home / "drives.json"
    answers = json.loads(plan.read_text()) if plan.exists() else []
    said = answers.pop(0) if answers else {}
    plan.write_text(json.dumps(answers))
    if "hold" in said:
        (home / (said["hold"] + ".started")).touch()
        while not (home / said["hold"]).exists():
            time.sleep(.1)
    calls = [call(step["tool"], step["args"]) for step in said.get("steps", [])]
    with (home / "drives.jsonl").open("a") as log:
        log.write(json.dumps({"prompt": prompt, "resumed": resumed, "calls": calls}) + "\n")
    global unmarked
    if "text" in said:
        unmarked = True
        return said["text"]
    reply = said.get("reply", {"answer": "go", "fixes": [], "flags": []})
    for word, points in (("fix", reply["fixes"]), ("flag", reply["flags"])):
        for point in points:
            fixture_marks.sc("drive", word, point["title"], point["seen"])
    fixture_marks.sc("drive", reply["answer"])
    return "I installed it and added two numbers."


def ask(request, shell="/bin/sh"):
    """Start a job through the shell the CLI gives its model, or read what it
    did in the follow-up the person asked for."""
    def sc(line):
        return json.loads(subprocess.check_output([shell, "-c", "sc job " + line], text=True))

    if "ASK_JOB" in request:
        if "ASK_JOB_LIST" in request:
            import time
            number = sc("start --json --label 'List only' -- true")["id"]
            until = time.monotonic() + 15
            while True:
                job = next(j for j in sc("list --json")["jobs"] if j["id"] == number)
                if job["state"] not in ("queued", "running"):
                    return f" Listed finished job: exit {job['exit_code']}."
                assert time.monotonic() < until, job
                time.sleep(.1)
        if "ASK_JOB_UNSEEN" in request:
            import time
            sc("start --json --label 'Never looked at' -- echo over")
            time.sleep(4)
            return " The job ended by itself."
        if "ASK_JOB_SECONDS" in request:
            for seconds in request.split("ASK_JOB_SECONDS ", 1)[1].split()[0].split(","):
                sc(f"start --json --label 'Slept {seconds}' -- sh -c 'for n in $(seq {seconds}); do echo $n; sleep 1; done; echo slept-{seconds}'")
            return " Jobs started."
        started = sc("start --json --label 'From an Ask' -- sh -c 'sleep 2; echo changed > calculator.py && cat calculator.py'")
        return f" Job {started['id']} started."
    last = sc("list --json")["jobs"][-1]
    return " Job said " + sc(f"tail --json {last['id']}")["log"].strip() + "."
