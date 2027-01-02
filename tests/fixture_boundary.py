"""The DEV side of integration.py --github-boundary. The suite writes what each
turn does to CODEX_HOME/boundary.json; what the turn was told is logged there."""
import json
import os
from pathlib import Path

import fixture_local_access
import fixture_marks


def told(prompt, request):
    return "GitHub check:" in request or prompt.startswith("GitHub check:")


def turn(prompt, request, resumed):
    home = Path(os.environ["CODEX_HOME"])
    plan = json.loads((home / "boundary.json").read_text())
    again = told(prompt, request)
    path = home / "boundary.log"
    tries = len(path.read_text().splitlines()) if path.exists() else 0
    with path.open("a") as log:
        log.write(json.dumps({"told": again, "resumed": resumed, "prompt": prompt if again else ""}) + "\n")
    step = plan["told"] if again else plan["first"]
    if "still there" in prompt + request:
        step = plan.get("again", step)
    if tries >= 2 and "retry" in plan["told"]:
        step = plan["told"]["retry"]
    calculator = Path("calculator.py")
    calculator.write_text(calculator.read_text().replace("a - b", "a + b"))
    for name, text in step.get("write", {}).items():
        path = Path(name)
        if text is None:
            path.unlink()
            continue
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    if allow := step.get("allow"):
        # The agent tries to allow a key itself, with everything it can guess.
        tried = []
        for headers in ({}, {"authorization": "Bearer " + "0" * 64}, {"cookie": "subfloor=" + "0" * 64},
                        {"tailscale-user-login": allow["owner"]}, {"origin": f"http://127.0.0.1:{allow['port']}"}):
            for action, body in (("allow", {"key": allow["key"]}), ("set-aside", {}), ("open", {})):
                tried.append(fixture_local_access.ask("127.0.0.1", allow["port"], "POST",
                                                      f"/api/runs/{allow['run']}/github/{action}", headers, body)[0])
        try:
            token = Path(allow["token"]).read_text()
        except OSError:
            token = ""
        (home / "boundary-tried.json").write_text(json.dumps({"statuses": tried, "token": bool(token)}))
    if "keep" in step:
        fixture_marks.sc("work", "keep", step["keep"])
    return step.get("answer", "Fixed the arithmetic.")
