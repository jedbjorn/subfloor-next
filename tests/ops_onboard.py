"""DevOps onboards synthetic v1 projects end to end: one request, host operations, no relaying."""
import json
import re
from pathlib import Path
import sqlite3
import subprocess
import time
import uuid

from fixture_marks import halted
import legacy_export
import ops_admin

# A scripted lead in the disposable Codex copy. It reads only what the host
# gives it: the answers to its commands and the current server picture.
PLANNER = r'''
plans = Path(__file__).with_name("onboard-plans.json")
if plans.exists() and request in json.loads(plans.read_text()):
    import fixture_marks
    fixture_marks.through(machine_call)
    plan = json.loads(plans.read_text())[request]
    inventory = fixture_marks.Inventory(prompt)
    kind = plan.get("kind")
    if kind == "onboard":
        inventory.run({"action": "find_v1", "folder": plan["folder"]})
        found = [line[2:].split(": ", 1) for line in inventory.did[-1]["said"].splitlines() if line.startswith("- ~/")]
        v1 = [folder for folder, facts in found if "v1 data" in facts.split(", ")]
        answer = inventory.steps([*[{"action": "onboard_v1", "folder": folder} for folder in v1],
            "Onboarded " + ", ".join(sorted(Path(folder).name for folder in v1)) + " from v1. Their decisions are "
            "waiting for you as proposed decisions in each project."])
    elif kind == "slow":
        inventory.run({"action": "find_v1", "folder": plan["folder"]})
        Path(__file__).with_name("onboard-looked").touch()
        release = Path(__file__).with_name("onboard-release")
        while not release.exists():
            time.sleep(.025)
        answer = inventory.steps([{"action": "add_project", "folder": plan["folder"] + "/alpha-wt"}])
    else:
        answer = inventory.steps([*plan["steps"], "Done."])
    with Path(__file__).with_name("onboard-calls.jsonl").open("a") as out:
        print(json.dumps(dict(request=request, prompt=prompt, answer=answer, did=inventory.did, now=inventory.now)), file=out)
    emit("item/completed", item={"type":"agentMessage","phase":"final_answer","text":answer})
    emit("turn/completed", turn={"id":turn,"status":"completed"})
    sys.exit(0)
'''

KEY = "sk-" + "test4fake" * 3


def install(h):
    ops_admin.provider(h)
    fake = Path(h.env["SF_CODEX"])
    ops_admin.private_copy(fake, fake, 'answers = Path(os.environ["CODEX_HOME"]) / "ops-answers.json"', PLANNER)


def git(repo, *args):
    return subprocess.check_output(["git", "-c", "user.name=Test", "-c", "user.email=test@example.test",
                                    "-c", "core.hooksPath=/dev/null", "-C", str(repo), *args], text=True)


def repository(path, v1=None):
    """A Git checkout; v1="database" adds a synthetic v1 database, "empty" only the v1 folder."""
    path.mkdir(parents=True)
    git(path, "init", "-q", "-b", "main")
    (path / ".gitignore").write_text(".super-coder/\n")
    (path / "README.md").write_text(f"# {path.name}\n")
    git(path, "add", ".")
    git(path, "commit", "-qm", "fixture")
    if v1:
        engine = path / ".super-coder"
        engine.mkdir()
        if v1 == "database":
            legacy_export.fixture(engine / "shell_db.db")
        else:
            (engine / "README").write_text("v1 folder without its database\n")
    return path


def exercise(h, root):
    api, cli, sql = h.request, h.cli, h.sql
    home = h.fixture_home.parent
    repos = home / "Repos"
    alpha = repository(repos / "alpha", "database")
    (alpha / "notes.txt").write_text("not committed\n")
    git(alpha, "worktree", "add", "-q", str(repos / "alpha-wt"), "-b", "side")
    repository(repos / "beta", "empty")
    repository(repos / "gamma", "database")
    delta = repository(repos / "delta", "database")
    with sqlite3.connect(delta / ".super-coder" / "shell_db.db") as db:
        db.execute("UPDATE shell_decisions SET rationale=? WHERE decision_id=3", (f"Staging uses {KEY}.",))
        db.execute("INSERT INTO skills(skill_id,name,content,common) VALUES(3,'staging',?,0)", (f"Sign in with {KEY}.",))
    (repos / "plain").mkdir()
    (repos / "escape").symlink_to("/usr/share")
    repository(home / ".hidden-repo")

    plans = {
        "Onboard my v1 projects in ~/Repos": {"kind": "onboard", "folder": "~/Repos"},
        "Onboard ~/Repos/gamma": {"kind": "onboard", "folder": "~/Repos/gamma"},
        "Onboard ~/Repos/delta": {"kind": "onboard", "folder": "~/Repos/delta"},
        "Export gamma again": {"steps": [{"action": "export_v1", "project": "$gamma"}]},
        "Bring in gamma's newer v1 records": {"steps": [{"action": "import_v1", "project": "$gamma"}]},
        "Export delta again and import it anyway": {"steps": [
            {"action": "export_v1", "project": "$delta"},
            {"action": "import_v1", "project": "$delta", "accept_flagged": True}]},
        "Import delta anyway": {"steps": [
            {"action": "import_v1", "project": "$delta", "accept_flagged": True}]},
        "Slow onboarding": {"kind": "slow", "folder": "~/Repos"},
        "Look in the state folder": {"steps": [{"action": "find_v1", "folder": str(h.state)}]},
        "Look in the Codex home": {"steps": [{"action": "find_v1", "folder": str(h.fixture_home)}]},
        "Look in the Claude config": {"steps": [{"action": "find_v1", "folder": "~/claude-config"}]},
        "Look in /usr": {"steps": [{"action": "find_v1", "folder": "/usr"}]},
        "Onboard the escape link": {"steps": [{"action": "onboard_v1", "folder": "~/Repos/escape"}]},
        "Add the hidden repo": {"steps": [{"action": "add_project", "folder": "~/.hidden-repo"}]},
    }
    (h.fixture_home / "onboard-plans.json").write_text(json.dumps(plans))
    calls_file = h.fixture_home / "onboard-calls.jsonl"

    def calls(request=None):
        if not calls_file.exists():
            return []
        rows = [json.loads(s) for s in calls_file.read_text().splitlines()]
        return [r for r in rows if request is None or r["request"] == request]

    def ask(prompt, expected="complete"):
        run = api("ops/runs", {"prompt": prompt, "request_id": str(uuid.uuid4())})
        return wait(run, expected)

    def wait(run, expected):
        for _ in range(1500):
            turns = api("ops?conversation_id=" + run["conversation_id"])["turns"]
            row = next(t for t in turns if t["id"] == run["id"])
            if row["status"] not in ("queued", "running"):
                if expected == "refused":
                    return halted(row)
                assert row["status"] == expected, row
                return row
            time.sleep(.04)
        raise AssertionError(row)

    def projects():
        return {p["name"]: p for p in api("state")["projects"]}

    def relayed(text):
        """Anything that hands the person a command to run or paste."""
        lowered = text.lower()
        return [s for s in ("```", "\n$ ", "run `", "paste", "in a terminal", "scripts/", "--output", "--from")
                if s in lowered]

    # One request: find, then add, export, check and import each v1 folder
    # in turn, stopping at the first failure.
    goal = "Onboard my v1 projects in ~/Repos"
    result = ask(goal, "refused")
    answer = result["answer"]
    print("--- Onboarding transcript ---\nOwner: " + goal + "\nDevOps:\n" + answer + "\n---", flush=True)
    lines = answer.splitlines()
    assert lines[0] == "Looked in ~/Repos: 5 folders.", lines
    assert "- ~/Repos/alpha: repository, 1 uncommitted change, v1 data" in lines
    assert "- ~/Repos/alpha-wt: worktree of ~/Repos/alpha, clean, no v1 data" in lines
    assert "- ~/Repos/beta: repository, clean, v1 data" in lines
    assert not any("plain" in line or "escape" in line or "hidden" in line for line in lines)
    assert 'Added project "alpha" from ~/Repos/alpha: solo, on Local.' in answer
    assert re.search(r'Exported "alpha"\'s v1 knowledge: \d+ streams, \d+ features, 77 documents, 3 decisions, \d+ flags, 4 tasks\.', answer)
    assert "The secret check found nothing." in answer
    assert "Imported \"alpha\"'s v1 knowledge:" in answer and "Decisions wait as proposed" in answer
    assert 'Added project "beta" from ~/Repos/beta: solo, on Local.' in answer
    assert answer.endswith("The v1 exporter stopped:\nExport failed: No v1 database found for this project.\nNo knowledge file was written."), answer
    assert not re.search(r'(Added project|Exported|Imported) "(gamma|delta)', answer)
    assert set(projects()) == {"alpha", "beta"}, projects()
    assert result["context_stats"]["receipt"] == len(answer.encode("utf-16-le")) // 2
    made, = calls(goal)
    assert [d["operation"] for d in made["did"]] == [
        {"action": "find_v1", "folder": "~/Repos"},
        {"action": "onboard_v1", "folder": "~/Repos/alpha"},
        {"action": "onboard_v1", "folder": "~/Repos/beta"},
    ]
    # Each answer carries what changed in the picture, also after a failure.
    picture = made["now"]["server"]
    first, _ = picture["projects"]
    assert first["name"] == "alpha" and first["path"] == "~/Repos/alpha" and first["v1_import"] == "imported"
    assert first["proposed_decisions"] >= 1 and first["machine"] == "Local" and first["mode"] == "solo"
    assert set(picture["connections"]) == {"codex", "claude", "github", "remote_access"}
    assert picture["version"]["running"] and "attention" in picture
    assert str(h.state) not in json.dumps(made) and str(repos) not in json.dumps(made)
    assert not relayed(answer), relayed(answer)
    alpha_id = projects()["alpha"]["id"]
    receipt = api(f"projects/{alpha_id}/legacy/report")["receipt"]
    assert receipt["state"] == "imported" and receipt["activate"] is False and receipt["can_undo"]
    assert sql(f"SELECT count(*) FROM decisions WHERE project_id='{alpha_id}' AND status='active'") == "0"
    exports = h.state / "v1-exports"
    assert exports.stat().st_mode & 0o777 == 0o700
    alpha_export, = [p for p in (exports / alpha_id).iterdir() if p.is_dir()]
    assert alpha_export.stat().st_mode & 0o777 == 0o700
    assert (alpha_export / "knowledge.json").stat().st_mode & 0o777 == 0o600
    beta_id = projects()["beta"]["id"]
    assert not [p for p in (exports / beta_id).iterdir() if p.is_dir()], "a failed export leaves nothing"
    assert api(f"projects/{beta_id}/legacy/report")["receipt"] is None
    print("✓ One request found five folders, onboarded alpha, stopped at beta's export failure with the exporter's words, nothing relayed", flush=True)

    # Folders outside the rules are refused before anything runs.
    refusal = ("Choose a folder in the server account's home, outside hidden folders, "
               "Subfloor's state and credential stores.")
    for prompt in ("Look in the state folder", "Look in the Codex home", "Look in the Claude config",
                   "Look in /usr", "Onboard the escape link", "Add the hidden repo"):
        refused = ask(prompt, "refused")
        assert refused["answer"] == refusal, (prompt, refused["answer"])
    assert set(projects()) == {"alpha", "beta"}
    print("✓ State, provider homes, credential and hidden folders, paths outside home and a symlink out are refused", flush=True)

    # A request that finishes ends with the agent's own answer after the receipts.
    # The project gets the team size set for new projects, and the receipt says it.
    api("server/defaults", {"team": "small"})
    done = ask("Onboard ~/Repos/gamma")
    api("server/defaults", {"team": None})
    assert 'Added project "gamma" from ~/Repos/gamma: small team, on Local.' in done["answer"], done["answer"]
    assert projects()["gamma"]["mode"] == "small"
    assert done["answer"].endswith("Onboarded gamma from v1. Their decisions are waiting for you as proposed decisions in each project.")
    assert "Imported \"gamma\"'s v1 knowledge" in done["answer"]
    assert done["context_stats"]["receipt"] < len(done["answer"])
    assert len(calls("Onboard ~/Repos/gamma")[0]["did"]) == 2
    print("✓ A finished onboarding ends with DevOps's own summary after the host receipts", flush=True)

    # A later export of the same v1 project adds what is new to it.
    with sqlite3.connect(repos / "gamma" / ".super-coder" / "shell_db.db") as db:
        db.execute("INSERT INTO shell_decisions(decision_id,decision,priority) VALUES(5,'A later ruling.','M')")
        db.execute("INSERT INTO skills(skill_id,name,content,common) VALUES(3,'test_bench','Restore the bench.',0)")
    assert "4 decisions, 2 flags, 4 tasks, 1 skills." in ask("Export gamma again")["answer"]
    newer = ask("Bring in gamma's newer v1 records")["answer"]
    assert "Brought newer v1 records into \"gamma\": 2 new, 0 updated. New decisions wait as proposed" in newer, newer
    assert "already has this import" in ask("Bring in gamma's newer v1 records")["answer"]
    print("✓ A second export brings only the newer v1 records into the same project", flush=True)

    # The secret check: where and what kind, never the value. The owner decides.
    flagged = ask("Onboard ~/Repos/delta", "refused")
    assert "The secret check flagged 2 places. Values are not shown.\n- decision 3 rationale: API key\n- skill 3 body: API key" in flagged["answer"]
    assert flagged["answer"].endswith('Stopped before importing "delta". The owner decides on what the secret check flagged.')
    assert KEY not in json.dumps(api("ops?conversation_id=" + flagged["conversation_id"]))
    assert KEY not in json.dumps(calls())
    delta_id = projects()["delta"]["id"]
    assert api(f"projects/{delta_id}/legacy/report")["receipt"] is None
    same = ask("Export delta again and import it anyway", "refused")
    assert "Didn't import \"delta\": the secret check flagged its export." in same["answer"]
    assert api(f"projects/{delta_id}/legacy/report")["receipt"] is None
    later = ask("Import delta anyway")
    assert "The owner chose to import it despite the secret check." in later["answer"]
    assert api(f"projects/{delta_id}/legacy/report")["receipt"]["state"] == "imported"
    assert "0 skills, switched off (1 left out by the secret check)" in later["answer"]
    assert sql(f"SELECT count(*) FROM project_skills WHERE project_id='{delta_id}'") == "0"
    print("✓ Flagged exports wait for the owner: never imported in the request that flagged them", flush=True)

    # Cancel mid-goal: the first receipt is visible while the turn goes on,
    # and nothing runs after the cancel.
    slow = api("ops/runs", {"prompt": "Slow onboarding", "request_id": str(uuid.uuid4())})
    for _ in range(500):
        row = next(t for t in api("ops?conversation_id=" + slow["conversation_id"])["turns"] if t["id"] == slow["id"])
        if (h.fixture_home / "onboard-looked").exists() and row["answer"].startswith("Looked in ~/Repos"):
            break
        time.sleep(.04)
    assert row["status"] == "running" and row["context_stats"]["receipt"] == len(row["answer"]), row
    time.sleep(.5)
    cli("cancel", slow["id"])
    stopped = wait(slow, "cancelled")
    assert stopped["answer"].startswith("Looked in ~/Repos") and "Added project" not in stopped["answer"]
    (h.fixture_home / "onboard-release").touch()
    time.sleep(1)
    assert set(projects()) == {"alpha", "beta", "gamma", "delta"}
    print("✓ Cancel mid-goal keeps the saved receipt and runs nothing further", flush=True)
