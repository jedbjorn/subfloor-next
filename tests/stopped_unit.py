"""A stopped unit on a local sprint branch. fixture_parallel supplies the models."""
import json
from pathlib import Path

from merge import git
from pr_watch import until


def exercise(h, project):
    request, sql = h.request, h.sql
    path = "projects/" + project["id"]
    request(path, {**project, "mode": "small"})
    source = h.repo / "calculator.py"
    source.write_text(source.read_text().replace("a - b", "a + b"))
    git(h.repo, "add", "calculator.py")
    git(h.repo, "commit", "-qm", "Correct addition")
    holds = [Path(h.env[k]) / "holds" for k in ("CODEX_HOME", "CLAUDE_CONFIG_DIR")]
    for folder in holds:
        folder.mkdir(exist_ok=True)
    codex = {"provider": "codex", "workload": "medium"}
    reviewer = {"provider": "claude", "model": "sonnet", "workload": "medium"}

    def cards():
        return request("check-in").get("standstills", [])

    def unit(name, marker="", requires=()):
        work = {"write": {name + ".txt": name + "\n"}}
        return {"title": name, "kind": "build", "task": marker + " DO " + json.dumps(work),
                "requires": list(requires)}

    for action in ("go", "skip", "stop", "chat"):
        # The planner drops ~ so only the relevant unit sees each marker.
        plan = [unit("Independent", "HOLD~:" + action), unit("Blocked", "REV~_REPAIR"),
                unit("Dependent", requires=[2])]
        sprint = request(path + "/runs", {
            "prompt": "Keep notes beside the calculator.\nPARALLEL " + json.dumps(plan),
            "kind": "sprint", "selection": codex, "reviewer": reviewer, "planner": codex,
            "max_units": 3, "repairs": 0})
        sid = sprint["id"]
        items = f"FROM work_items WHERE run_id='{sid}'"

        def stopped():
            line = sql(f"SELECT progress FROM runs WHERE id='{sid}' AND status NOT IN ('running','queued')")
            assert not line, line
            return sql("SELECT state " + items + " AND unit=2") == "stopped"

        until(stopped, 40, .1, "unit 2 stopped")
        assert sql("SELECT state " + items + " ORDER BY unit").splitlines() == ["active", "stopped", "pending"]
        assert not cards()
        for folder in holds:
            (folder / action).touch()
        card, = until(cards, 40, .1, "the sprint question")
        assert "unit 2 stopped" in card["what"] and sid in card["href"]
        assert card["what"] == sql(f"SELECT progress FROM runs WHERE id='{sid}' AND sprint_branch IS NOT NULL")
        assert "Add the missing note." in card["why"], card
        assert "1 of 3 units landed. Unit 3 waits for unit 2." in card["meanwhile"]
        assert card["buttons"] == {"go": "Go on with unit 2", "skip": "Leave it out", "stop": "Stop the sprint"}
        second = sql("SELECT unit_run " + items + " AND unit=2")
        if action == "chat":
            chat = sql("SELECT conversation_id " + items + " AND unit=2")
            request(path + "/runs", {"conversation_id": chat, "prompt": "Yes, please.",
                                     "kind": "build", "selection": codex, "reviewer": reviewer})
            until(lambda: not cards(), 10, .1, "the card closes on takeover")
            assert sql(f"SELECT state,answer IS NULL FROM standstills WHERE id='{card['id']}'") == "closed|t"
        else:
            request("standstills/" + card["id"] + "/answer", {"choice": action})
        done = h.wait_for(sprint, "cancelled" if action == "stop" else "verified", timeout=60)
        assert not cards()
        if action == "go":
            assert sql("SELECT unit_run " + items + " AND unit=2") == second
            steps = sql(f"SELECT step FROM runs WHERE parent_run='{second}' ORDER BY created_at").splitlines()
            assert steps == ["develop", "check", "review", "repair", "check", "review"], steps
            assert sql(f"SELECT delivery#>>'{{rounds,0,verdict}}' FROM runs WHERE id='{second}'") == "changes_requested"
        if action == "skip":
            assert "Left out: Blocked, Dependent." in done["delivery"]["conclusion"]["summary"]
        print("✓ Stopped unit: " + action, flush=True)
