"""Browser download and local import in disposable repositories via --git-handoff-ui."""
import json
import os
from pathlib import Path
import subprocess
import tempfile
import uuid


def exercise(h, project):
    path = "projects/" + project["id"]
    editor = {"provider": "codex", "workload": "medium"}
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}

    def turn(prompt, status="verified", **options):
        created = h.request(path + "/runs", {
            "kind": "build", "prompt": prompt, "selection": editor, **options,
        })
        return h.wait_for(created, status)

    quick = turn("Correct addition", reviewer=reviewer)
    later = turn("Cover negative numbers\nREV_LATER", conversation_id=quick["conversation_id"])
    stalled = turn("Check the sum\nREV_STALL", "blocked", reviewer=reviewer)
    assert quick["git_handoff"] and not any(r.get("git_handoff") for r in (later, stalled))
    h.request(path, {**project, "mode": "small"})
    run = turn("Fix the calculator and test fractional amounts\nUNITS_CHAIN REV_REPAIR REV_LOW",
               kind="sprint", reviewer=reviewer, planner=reviewer, max_units=3)
    first, final = run["delivery"]["rounds"]
    assert run["git_handoff"] and first["tree"] != final["tree"]
    with tempfile.TemporaryDirectory(prefix="subfloor git browser ") as home:
        (Path(home) / "Downloads").mkdir()
        fixture = {"home": home, "project": project["id"], "later": later["id"],
                   "stalled": stalled["id"], "quick": quick["id"], "run": run["id"],
                   "tree": final["tree"], "parent": final["base"]}
        subprocess.run(["node", "tests/git_handoff.mjs", str(h.port), json.dumps(fixture)], check=True)
        check_commands(h.repo, Path(home), run["id"], final)


def check_commands(repo, home, run_id, approved):
    # Only execute known literal snippets copied from our own synthetic fixture.
    run_id = str(uuid.UUID(run_id))
    file = f"subfloor-{run_id}.bundle"
    branch = "subfloor-" + run_id[:8]
    create, compare = json.loads((home / "commands.json").read_text())
    assert create == (
        f'file="$HOME/Downloads/{file}"\n'
        'git bundle verify "$file" &&\n'
        'tip=$(git bundle unbundle "$file" refs/heads/subfloor-reviewed) &&\n'
        f'git branch {branch} "${{tip%% *}}"'
    )
    assert compare == f'ref=refs/heads/{branch}\ngit rev-parse "$ref^{{tree}}" "$ref^" HEAD'
    env = {"HOME": str(home), "PATH": os.environ["PATH"], "GIT_CONFIG_NOSYSTEM": "1",
           "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_ALLOW_PROTOCOL": "file",
           "GIT_CONFIG_COUNT": "1", "GIT_CONFIG_KEY_0": "core.hooksPath", "GIT_CONFIG_VALUE_0": "/dev/null"}
    clone = home / "operator clone"

    def command(*args, fail=False):
        result = subprocess.run(args, cwd=clone, env=env, text=True, capture_output=True, timeout=10)
        assert bool(result.returncode) == fail, (args, result.stderr)
        return result.stdout.strip()

    clone.mkdir()
    command("git", "clone", "--no-local", "-q", str(repo), ".")
    command("git", "-c", "user.name=Test", "-c", "user.email=test@example.test",
            "commit", "--allow-empty", "-qm", "Branch moved")
    current = command("git", "symbolic-ref", "HEAD")
    moved = command("git", "rev-parse", "HEAD")
    assert moved != approved["base"]
    local = clone / "calculator.py"
    local.write_text("uncommitted local edits")
    command("/bin/sh", "-ec", create)
    assert command("/bin/sh", "-ec", compare).splitlines() == [approved["tree"], approved["base"], moved]
    tip = command("git", "rev-parse", branch)
    assert command("git", "bundle", "list-heads", str(home / "Downloads" / file)) == tip + " refs/heads/subfloor-reviewed"
    command("/bin/sh", "-ec", create, fail=True)
    assert command("git", "rev-parse", branch) == tip and command("git", "rev-parse", "HEAD") == moved
    assert command("git", "symbolic-ref", "HEAD") == current
    assert local.read_text() == "uncommitted local edits" and not (clone / ".git/FETCH_HEAD").exists()
    print("✓ Browser bundle and copied commands create a fresh local branch at the approved tree, preserve a dirty checkout and reject reuse.")
