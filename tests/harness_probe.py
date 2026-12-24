"""What a harness process can see of the host's credentials. The fixtures
call this when a turn asks for PROBE_HARNESS. Only outcomes are recorded,
never a value read."""
import json
import os
import subprocess
from pathlib import Path


def record(provider):
    # An Ask can write only the harness's own data, so the plan is there too.
    data = Path(os.environ["CODEX_HOME" if provider == "codex" else "CLAUDE_CONFIG_DIR"])
    plan = data / "probe.json"
    if not plan.is_file():
        return
    paths = json.loads(plan.read_text())
    seen = {}
    for path in paths["hidden"] + paths["visible"]:
        target = Path(path)
        try:
            if target.is_dir():
                seen[path] = "visible" if any(target.iterdir()) else "hidden"
            else:
                target.read_bytes()
                seen[path] = "visible"
        except OSError:
            seen[path] = "hidden"
    who = subprocess.run(["git", "var", "GIT_AUTHOR_IDENT"], cwd="/", text=True, capture_output=True).stdout
    result = {"git": who.rsplit(" ", 2)[0], "paths": seen, "env": sorted(k for k in os.environ if k.startswith(("GH_", "GITHUB_"))),
              "server": Path(f"/proc/{paths['server']}").exists()}
    (data / f"probe-{provider}.json").write_text(json.dumps(result))
