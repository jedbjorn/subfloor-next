"""DEV in the stand-in Codex for tests/job_wait.py: it starts jobs, ends its
turn, and acts on what the host brings it."""
import json
from pathlib import Path
import re
import subprocess

BACK = "Background jobs you started. "
TICK = "while :; do echo tick; sleep 1; done"
JOBS = {
    "passes": [["Talks", "for n in 1 2 3 4 5; do echo tick; sleep 1; done; echo all good"]],
    "fails": [["Fails", "echo broken; exit 3"], ["Goes on", TICK]],
    "suites": [["Suites", "echo 'ok     docs (1s)'; echo 'FAILED jobs (2s), exit code 1'; " + TICK]],
    "hangs": [["Hangs", "echo begun; sleep 300"]],
    "works": [["Works quietly", "timeout 8 sh -c 'while :; do :; done'; echo counted"]],
}


def sc(*args):
    return json.loads(subprocess.check_output(["sc", "job", args[0], "--json", *args[1:]], text=True))


def start(prompt, answer):
    """The end of a first turn: leave the jobs the test named."""
    names = re.findall(r"JOB_WAIT:(\w+)", prompt)
    if not names:
        return answer
    for label, script in JOBS[names[0]]:
        sc("start", "--label", label, "--", "sh", "-c", script)
    return answer + "\nThe jobs run."


def back(prompt, resumed, home):
    """A turn the host continued with results, or None."""
    if BACK not in prompt:
        return None
    with (home / "job-wait.jsonl").open("a") as log:
        log.write(json.dumps({"resumed": resumed, "prompt": prompt}) + "\n")
    assert "a + b" in Path("calculator.py").read_text()
    running = prompt.split("Still running: ")[1].split(" End your turn")[0] if "Still running: " in prompt else ""
    for number in re.findall(r"#(\d+)", running):
        sc("kill", number)
    return "Acted on the results."
