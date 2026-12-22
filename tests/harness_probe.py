"""What a harness process can see of the host's credentials. The fixtures
call this when a turn asks for PROBE_HARNESS. Only outcomes are recorded,
never a value read."""
import json
import os
from pathlib import Path


def record(provider):
    home = Path(os.environ.get("HOME", "/nonexistent"))
    plan = home / "probe.json"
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
    result = {"paths": seen, "env": sorted(k for k in os.environ if k.startswith(("GH_", "GITHUB_"))),
              "server": Path(f"/proc/{paths['server']}").exists()}
    (home / f"probe-{provider}.json").write_text(json.dumps(result))
