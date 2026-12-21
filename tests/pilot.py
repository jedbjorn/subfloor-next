"""Rehearse a two-project Linux pilot using the launcher, CLI and public host API."""
import ctypes
import json
import os
from pathlib import Path
import subprocess
import tempfile
import uuid

import defaults
import integration as host
import launcher
import legacy_export


def repository(path):
    path.mkdir()
    (path / ".test-repository").write_text("Subfloor integration test")
    (path / "calculator.py").write_text("def add(a, b):\n    return a - b\n")
    for args in (["init", "-q"], ["add", "."],
                 ["-c", "user.name=Trial", "-c", "user.email=trial@example.test", "commit", "-qm", "Start"]):
        subprocess.run(["git", *args], cwd=path, check=True, timeout=5)
    (path / "local.txt").write_text("Local notes outside the committed snapshot.\n")
    return host.request("projects", {"path": str(path), "verify": host.CHECK})


def trial_environment(home):
    # The fixtures and Git use a disposable home and no user configuration.
    os.environ.clear()
    os.environ.update(PATH="/usr/bin:/bin", LANG="C.UTF-8", HOME=str(home), GIT_CONFIG_GLOBAL="/dev/null",
                      GIT_CONFIG_NOSYSTEM="1", GIT_TEMPLATE_DIR="", GIT_ALLOW_PROTOCOL="file")
    number = launcher.port("39171")
    host.port = int(number)
    tools = Path(__file__).resolve().parent
    provider = home / "fixture-codex-home"
    provider.mkdir(mode=0o700)
    env = dict(os.environ, SF_TRIAL_PORT=number, SF_CODEX=str(tools / "fixture-codex"),
               SF_CLAUDE=str(tools / "fixture-claude"), CODEX_HOME=str(provider), SF_TIMEOUT="45")
    # Earlier pilot builds have no trial cli command. The upgrade rehearsal
    # uses the original explicit port for both halves of those comparisons.
    host.env = dict(env, SF_PORT=number)
    return env


def pilot(home):
    env = trial_environment(home)

    def launch(*args):
        return subprocess.run(["scripts/subfloor", "trial", *args], env=env, check=True, timeout=45)

    def cli(*args):
        assert "SF_PORT" not in env
        return json.loads(subprocess.check_output(["scripts/subfloor", "trial", "cli", *args],
                                                  env=env, timeout=30))

    def snapshot(pid):
        return host.request("state?project=" + pid)

    def report(turn):
        return host.request(f"runs/{turn['id']}/report", raw=True)[1]

    launch()
    try:
        assert not host.request("state")["projects"]
        solo = repository(home / "Quick fixes")
        team = repository(home / "Existing app")
        one, two = solo["id"], team["id"]
        solo_path, team_path = "projects/" + one, "projects/" + two
        knowledge = legacy_export.export_fixture(home / "transfer")
        transfer = team_path + "/legacy/"
        preview = host.request(transfer + "preview?activate=true", knowledge)
        receipt = host.request(transfer + "import?activate=true", knowledge,
                               headers={"X-Legacy-Preview": preview["token"]})
        assert receipt["can_undo"] and len(snapshot(two)["decisions"]) == 2
        assert not snapshot(one)["decisions"] and not snapshot(two)["runs"]
        host.request("preferences", {"theme": "Light", "converter_style": "terminal"})
        plan = snapshot(one)
        before = plan["delivery_defaults"]
        saved = {**before, "quick": defaults.QUALITY}
        host.request(solo_path + "/delivery-defaults",
                     dict(project=one, user=plan["user"], expected=before, defaults=saved))
        assert snapshot(two)["delivery_defaults"]["quick"] == defaults.DIRECT

        host.request(team_path, {**team, "mode": "team"})
        feature = host.request(team_path + "/features", dict(title="Fix addition & <totals>", status="next",
                               criteria="The sum of 2 and 3 is 5.", summary="Keep negative inputs working."))
        lookup = next(row for row in cli("features", two) if row["id"] == feature["id"])
        quick = cli("build", one, "Fix the calculation.", "--workload", "quick")
        launch_key = str(uuid.uuid4())
        command = ["sprint", two, f"sprint. feature {lookup['number']}. go", "--request-id", launch_key]
        sprint = cli(*command)
        first = host.wait_for(quick, "verified", one, timeout=60)
        second = host.wait_for(sprint, "verified", two, timeout=60)
        assert first["delivery"]["rounds"][-1]["verdict"] == "approved" and first["git_handoff"]
        assert second["delivery"]["stage"] == "concluded" and second["git_handoff"]
        assert second["feature_id"] == feature["id"]
        for result in (first, second):
            item = result["work_ref"]
            assert item["id"] == result["id"] and item["number"] == 1 and item["title"]
        assert second["feature_ref"] == {key: lookup[key] for key in ("id", "number", "title")}
        summary = report(sprint)
        label = f"Feature #{lookup['number']} · Fix addition &amp; &lt;totals&gt;".encode()
        assert label in summary and b"REV approved" in summary and b"revision 1" in summary
        assert b"<totals>" not in summary and b"<h1>Sprint #1 " in summary
        assert command[2].encode() not in summary
        assert f'/?project={two}&amp;tab=roadmap&amp;feature={feature["id"]}'.encode() in summary
        offline = host.request(f"runs/{sprint['id']}/report?download=true", raw=True)[1]
        assert label in offline and b"tab=roadmap" not in offline
        current = next(row for row in host.request(team_path + "/plan")["features"] if row["id"] == feature["id"])
        host.request(team_path + "/features", {**current, "title": "After completion"})
        assert report(sprint) == summary
        print("✓ Trial launched a Quality quick fix and a numbered Team sprint on two repositories", flush=True)

        launch("stop")
        launcher.reap()
        launch()
        assert cli(*command) == sprint
        assert report(sprint) == summary
        assert snapshot(one)["delivery_defaults"] == saved and not snapshot(one)["decisions"]
        assert snapshot(two)["delivery_defaults"]["quick"] == defaults.DIRECT
        assert len(snapshot(two)["decisions"]) == 2
        assert not host.request(transfer + "report")["receipt"]["can_undo"]
        for pid, turn, name in [(one, quick, "Quick fixes"), (two, sprint, "Existing app")]:
            state = snapshot(pid)
            assert state["preferences"]["converter_style"] == "terminal"
            assert {row["id"] for row in state["conversations"]} == {turn["conversation_id"]}
            saved_run = next(row for row in state["runs"] if row["id"] == turn["id"])
            original = first if pid == one else second
            assert saved_run["work_ref"] == original["work_ref"]
            assert saved_run.get("feature_ref") == original.get("feature_ref")
            assert b"a - b" in (home / name / "calculator.py").read_bytes()
            assert (home / name / "local.txt").read_text().startswith("Local notes")
        print("✓ Trial restart kept v1 decisions, private settings and identical HTML. Neither checkout changed", flush=True)

        # Leave one provider turn in progress and a second waiting for it.
        hold = host.request(solo_path + "/runs", {"kind": "ask", "prompt": "Long running"})
        host.wait_for(hold, "running", one)
        waiting = host.request(solo_path + "/runs", {"kind": "ask", "prompt": "Queued question"})
        host.wait_for(waiting, "queued", one)
        launcher.launch(Path.cwd(), "trial install", env, "busy")
        assert host.request("status")["running"] == 2
        assert not (home / ".local/share/applications/dev.subfloor.next.trial.desktop").exists()
        for turn in (waiting, hold):
            host.request("runs/" + turn["id"] + "/cancel", {})
            host.wait_for(turn, "cancelled", one)
        launcher.install_running(Path.cwd(), env, home / ".local/state/subfloor-next-trial", trial=True)
        print("✓ Trial install preserved running and queued work and succeeded after cancellation", flush=True)
    finally:
        launch("stop")
        launcher.reap()


if __name__ == "__main__":
    if ctypes.CDLL(None).prctl(36, 1, 0, 0, 0):
        raise SystemExit("Cannot reap detached trial processes.")
    with tempfile.TemporaryDirectory(prefix="sf-pilot-") as directory:
        pilot(Path(directory))
