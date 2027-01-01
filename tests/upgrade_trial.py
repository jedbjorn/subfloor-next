"""Rehearse upgrading a Linux trial with both active and untouched projects.

Run against two trusted Linux trial archives. All state, providers, networks
and repositories used for assignments belong to this temporary fixture.
"""
import argparse
from contextlib import contextmanager
import ctypes
import os
from pathlib import Path
import shutil
import subprocess
import uuid

import integration as host
import launcher
import pilot
from upgrade_review import previous_tools, unpack


@contextmanager
def trial(package, env):
    previous = Path.cwd()
    os.chdir(package)
    try:
        launcher.launch(package, "trial", env)
        try:
            yield
        finally:
            state = Path(env["HOME"]) / ".local/state/subfloor-next-trial"
            if (state / "subfloord.pid").exists() or (state / "postgres/postmaster.pid").exists():
                launcher.launch(package, "trial stop", env)
            launcher.reap()
    finally:
        os.chdir(previous)


def check(previous, candidate, root, source=None):
    old = unpack(previous, root / "previous")
    new = unpack(candidate, root / "candidate")
    home = root / "home"
    home.mkdir(mode=0o700)
    env = pilot.trial_environment(home)
    if source:
        shutil.copytree(source / "tests", root / "previous-tools")
    prior_env = dict(env, **previous_tools(root / "previous-tools"))
    state = home / ".local/state/subfloor-next-trial"
    backup = root / "stopped-copy"
    with trial(old, prior_env):
        passive = pilot.repository(home / "Untouched")
        active = pilot.repository(home / "In use")
        base = f"projects/{passive['id']}"
        note = host.request(base + "/features", dict(title="Carried over", status="next", criteria=""))
        host.request(base + "/docs", dict(title="Kept notes", kind="doc", body="As before.", feature_id=note["id"]))

        def labels():
            plan = host.request(base + "/plan")
            return [(row["number"], row["title"]) for part in ("features", "docs") for row in plan[part]]

        kept = labels()
        assert len(kept) == 2
        pid = active["id"]
        project = "projects/" + pid
        # The previous server's Team mode. The upgrade makes it a Small team.
        host.request(project, {**active, "mode": "team"})
        card = host.request(project + "/features", dict(title="Original label", status="next",
                            criteria="Verify that two plus three gives five."))
        row = next(item for item in host.cli("features", pid) if item["id"] == card["id"])
        command = ["sprint", pid, f"sprint. feature {row['number']}. go", "--request-id", str(uuid.uuid4())]
        sprint = host.cli(*command)
        done = host.wait_for(sprint, "verified", pid, timeout=60)
        assert done["delivery"]["stage"] == "concluded" and done["git_handoff"]
        path = f"runs/{done['id']}"
        patch = host.request(path + "/patch", raw=True)[1]
        report = host.request(path + "/report", raw=True)[1]
        assert patch and b"REV approved" in report
        current = next(item for item in host.request(project + "/plan")["features"] if item["id"] == card["id"])
        host.request(project + "/features", {**current, "title": "Changed after close"})
        launcher.launch(old, "trial stop", prior_env)
        print("✓ The previous trial stopped its host and database before the cold backup", flush=True)

    assert not (state / "postgres/postmaster.pid").exists()
    # Use the documented Linux copy, including permissions and socket nodes.
    subprocess.run(["cp", "-a", "--", state, backup], check=True, timeout=60)
    with trial(new, env):
        # A retry cannot start a second paid assignment, even after an update
        # and a feature rename. The old approval must still bind the same diff.
        assert host.cli(*command) == sprint
        restored = host.wait_for(sprint, "verified", pid)
        upgraded_project = next(p for p in host.request("state")["projects"] if p["id"] == pid)
        assert upgraded_project["mode"] == "small", upgraded_project["mode"]
        assert [(s["role"], s["lane"], s["state"]) for s in upgraded_project["seats"]] == [
            ("PLN", 1, "open"), ("DEV", 1, "open"), ("DEV", 2, "open"), ("REV", 1, "open")]
        assert restored["git_handoff"] and restored["work_ref"]["number"] == 1
        assert restored["work_ref"]["id"] == done["id"]
        assert restored["delivery"]["conclusion"] == done["delivery"]["conclusion"]
        assert host.request(path + "/patch", raw=True)[1] == patch
        upgraded = host.request(path + "/report", raw=True)[1]
        assert b"<h1>Sprint #1 " in upgraded and b"Frozen spec #" in upgraded and b"Doc #" in upgraded
        assert b"Changed after close" not in upgraded
        if b"Original label" in report:
            assert b"Original label" in upgraded
        assert labels() == kept
        assert host.request(path + "/report", raw=True)[1] == upgraded
        print("✓ Upgrade preserved sprint replay, approval, report and the untouched project", flush=True)

    with trial(new, env):
        assert labels() == kept
        assert host.request(path + "/report", raw=True)[1] == upgraded
        assert host.wait_for(sprint, "verified", pid)["work_ref"] == restored["work_ref"]

    # Keep the new database out of reach of the old daemon when rehearsing
    # rollback. Restore the entire stopped state at its original path.
    state.rename(root / "new-stopped-copy")
    backup.rename(state)
    with trial(old, prior_env):
        assert labels() == kept
        assert host.request(path + "/report", raw=True)[1] == report
        assert host.request(path + "/patch", raw=True)[1] == patch
        assert host.cli(*command) == sprint
        print("✓ Restored the stopped trial backup and matching original server", flush=True)


if __name__ == "__main__":
    if not __debug__ or ctypes.CDLL(None).prctl(36, 1, 0, 0, 0):
        raise SystemExit("Run with assertions and Linux child process reaping available.")
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--source", type=Path, metavar="FOLDER",
                        help="the previous version's source: its stand-in agents serve the previous host")
    args = parser.parse_args()
    with launcher.trial_folder("sf-trial-upgrade-") as directory:
        check(args.previous.resolve(), args.candidate.resolve(), Path(directory),
              args.source and args.source.resolve())
