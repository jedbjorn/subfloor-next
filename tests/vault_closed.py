"""What waits while the vault is closed, run via integration.py --vault-closed.

The computer starts again and nobody has given the password yet: what needs no
vault value goes on, the rest waits without a failure, and all of it goes on by
itself once the vault is open. git_push.py's file:// repository and the gh
fixture stand in for GitHub. Research and releases have their part in their own
suites."""
import json
from pathlib import Path
import time
import uuid

import dependabot
import event_intake
import git_push
import merge
import opencode
import position
import pr_watch
from vault_password import protect, reboot, unlock
from waiting import until

REPO = git_push.REPO
WAITS = "Waits for the vault password"


def install(h):
    pr_watch.install(h)


def exercise(h, project, fresh):
    request, root, sql = h.request, h.state.parent, h.sql
    path, env_log, calls = "projects/" + project["id"], root / "gh-env.log", root / "github-calls.log"
    remote = git_push.remote_root(h) / f"{REPO}.git"
    origin = f"https://github.com/{REPO}.git"

    def work(prompt):
        return request(path + "/runs", {"prompt": prompt, "kind": "build", "selection": opencode.CODEX,
                       "reviewer": {"provider": "claude", "model": "sonnet", "workload": "medium"}})

    def pull(run):
        return request(path + "/pull-requests")["pull_requests"].get(run["id"])

    def current(run):
        return next(r for r in request("state?conversation=" + run["conversation_id"])["runs"] if r["id"] == run["id"])

    def gh():
        """The gh calls since the last look: what they asked, and with which token."""
        asked = calls.read_text().splitlines() if calls.exists() else []
        seen = [json.loads(line) for line in env_log.read_text().splitlines()] if env_log.exists() else []
        calls.unlink(missing_ok=True)
        env_log.unlink(missing_ok=True)
        return asked, [("GH_TOKEN" in c["names"], c["token_ok"]) for c in seen if c["api"]]

    # A project with a GitHub token of its own, and one that uses the owner's sign-in.
    if merge.git(h.repo, "symbolic-ref", "--short", "HEAD") != "main":
        merge.git(h.repo, "branch", "-m", "main")
    git_push.git("--git-dir", str(remote), "fetch", "-q", str(h.repo), "HEAD:refs/heads/main")
    merge.git(h.repo, "remote", "add", "origin", origin)
    own = "ghp_example" + git_push.made_up("")[1:]
    request("vault/entries", {"name": "GitHub", "kind": "github", "value": own, "project_id": project["id"]})
    (root / "gh-token").write_text(own)
    git_push.expect(h, own)
    saved = request(path + "/github")
    request(path + "/github", {"revision": saved["revision"], "repository": REPO, "ci": "off", "required": []})
    # Keep the maintenance attempt's local base fixed while the merge proceeds.
    request(path + "/merge-settings", {"draft_prs": True, "merge_deploys": False, "follow_checkout": False})
    (root / "ci.json").write_text("{}")
    first = h.wait_for(work("Correct addition"), "verified")
    until(lambda: (p := pull(first)) and p["reviewed"], "the first pull request")
    assert set(gh()[1]) == {(True, True)}

    # Queue maintenance with the project's own token while two Asks hold DEV.
    alert = dependabot.alert(REPO, package="example-dependency")

    def maintenance_reads(*alerts):
        prefix = f"/repos/{REPO}"
        (root / "maintenance-reads.json").write_text(json.dumps({
            prefix: event_intake.IDENTITY | {"default_branch": "main", "private": True},
            prefix + "/dependabot/alerts?state=open&per_page=100": alerts,
            prefix + "/pulls?state=open&per_page=100": [],
        }))

    maintenance_reads(alert)
    # Before event intake is armed: a change of the team size disarms it.
    request(path, {**project, "mode": "small"})
    request("maintenance", {"revision": 0, "lead": event_intake.LEAD})
    event_intake.mode(h, project["id"], "prepare")
    events = event_intake.state(h, project["id"])["events"]
    request(path + "/maintenance/events", {"action": "sync", "revision": events["revision"],
            "repository_id": event_intake.REPO_ID, "installation_id": event_intake.INSTALLATION_ID})
    # A small team has two DEV seats.
    blockers = [request(path + "/runs", {"kind": "ask", "prompt": "Long running example maintenance blocker",
                        "selection": opencode.CODEX}) for _ in range(2)]
    for blocker in blockers:
        h.await_input(blocker)
    board = request("maintenance")
    saved = event_intake.state(h, project["id"], board)
    queued = request(path + "/maintenance", {
        **{key: saved[key] for key in ("revision", "environment_revision", "github_revision")},
        "operation": "pickup", "request_id": str(uuid.uuid4()), "model_revision": board["revision"],
    })
    item, = event_intake.state(h, project["id"], queued)["items"]
    upkeep = {"id": item["run_id"], "conversation_id": item["conversation_id"]}
    assert current(upkeep)["status"] == "queued"
    prior = position.Suite(h, project).ask("Record the example decision. " + position.noted("Example note."),
                                           selection=opencode.DEV)

    def closing():
        return sql(f"SELECT status FROM chat_closings WHERE conversation_id='{prior['conversation_id']}'")

    # The first password, then a start of the computer.
    protect(h)
    reboot(h, launch=False)
    merge.git(fresh["path"], "remote", "add", "origin", origin)
    (root / "can-push.json").write_text(json.dumps({REPO: REPO}))
    gh()
    h.launch()
    assert request("vault")["lock"] == "password"
    position.Suite(h, project).press()
    until(lambda: closing() == "queued", closing)
    for blocker in blockers:
        request("runs/" + blocker["id"] + "/cancel", {})
    until(lambda: current(upkeep)["progress"] == WAITS, lambda: current(upkeep))
    assert current(upkeep)["status"] == "queued"
    event, packet = event_intake.alert(h, 2)
    maintenance_reads(alert, event)
    refused = request(event_intake.IMPORT, packet, headers=event_intake.HEADERS, status=503)
    assert refused["error"].startswith("The vault is closed. Send the delivery again"), refused
    assert sql("SELECT count(*) FROM maintenance_event_keys") == "0"
    tip = git_push.git("--git-dir", str(remote), "rev-parse", "main")
    asks = request(path + "/runs", {"kind": "ask", "prompt": "Which operation does add use?", "selection": opencode.DEV})
    until(lambda: current(asks)["progress"] == WAITS, lambda: current(asks))
    request(f"{path}/pull-requests/{pull(first)['number']}/merge", {})
    second = h.wait_for(work("Correct addition once more"), "verified")
    # The other project is found on GitHub with the owner's sign-in, as always.
    found = f"SELECT repository FROM github_projects WHERE project_id='{fresh['id']}'"
    until(lambda: sql(found) == REPO, "the other project's repository")
    (root / "can-push.json").unlink()
    time.sleep(5)
    assert closing() == "queued"
    asked, tokens = gh()
    assert set(asked) == {f"GET /repos/{REPO}"} and set(tokens) == {(False, False)}, (asked, tokens)
    assert current(asks)["status"] == "queued" and pull(second) is None and pull(first)["state"] == "open"
    assert request(path + "/pull-requests")["notes"][second["id"]] == WAITS
    assert pull(first)["merge"]["held"] == WAITS
    assert sql("SELECT coalesce(sum(failures),0) FROM draft_pulls") == "0"
    assert sql("SELECT count(*) FROM pull_requests WHERE failures>0 OR failure_class IS NOT NULL") == "0"
    assert git_push.git("--git-dir", str(remote), "rev-parse", "main") == tip
    assert "error" in request("runs/" + second["id"] + "/github/open", {}, status=409)
    assert not gh()[0]
    print("✓ Closed: a build with Codex and Claude Code ends; an OpenCode turn, a draft and a merge wait; a project with"
          " its own token is never read with the owner's sign-in", flush=True)

    units = [
        {"kind": "build", "title": "Fix example addition", "requires": [],
         "task": 'DO {"write":{"calculator.py":"def add(a, b):\\n    return a + b\\n"}}'},
        {"kind": "build", "title": "Add example notes", "requires": [1],
         "task": 'DO {"write":{"example.txt":"Example notes"}}'},
    ]
    sprint = request(path + "/runs", {"kind": "sprint", "prompt": "PARALLEL " + json.dumps(units),
                     "selection": opencode.CODEX, "planner": opencode.CODEX,
                     "reviewer": {"provider": "claude", "model": "sonnet", "workload": "medium"}, "max_units": 3})
    until(lambda: sql(f"SELECT count(*) FROM work_items WHERE run_id='{sprint['id']}' AND landed IS NOT NULL") == "2",
          lambda: current(sprint))
    until(lambda: current(sprint)["progress"] == WAITS, lambda: current(sprint))
    assert not gh()[0]
    request("runs/" + sprint["id"] + "/cancel", {})

    # Routes chosen inside a turn wait too. A reserve with no usable vault
    # fallback and a limit on a seat without a fallback keep their own reasons.
    routes = "projects/" + fresh["id"]
    # Discovery already ran above. Keep these Builds local so their drafts
    # cannot mix the owner's GitHub calls into the project-token check.
    merge.git(fresh["path"], "remote", "remove", "origin")
    saved = request(routes + "/github")
    request(routes + "/github", {"revision": saved["revision"], "repository": "", "ci": "off", "required": []})
    meter = Path(h.env["CODEX_HOME"]) / "simulated-percent"
    claude = {"provider": "claude", "model": "sonnet", "workload": "medium"}
    fallback = {"provider": "opencode", "model": opencode.MODEL}
    request(routes + "/presets", {"role": "DEV", **claude, "fallback": fallback})
    sql(f"""INSERT INTO rate_windows(login,provider,bucket,minutes,used,reset_at)
            VALUES('local','claude','five_hour',300,97,{int(time.time()) + 3600})
            ON CONFLICT (login,provider,bucket,minutes)
            DO UPDATE SET used=97,reset_at=excluded.reset_at,checked_at=now()""")
    routed = request(routes + "/runs", {"kind": "ask", "prompt": "Check the example total",
                     "selection": {"workload": "medium"}})
    until(lambda: current(routed)["progress"] == WAITS, lambda: current(routed))
    assert current(routed)["status"] == "queued" and not current(routed).get("reserve_held")

    meter.write_text("96")
    request(routes + "/presets", {"role": "DEV", **claude, "fallback": {"provider": "codex"}})
    reserved = request(routes + "/runs", {"kind": "ask", "prompt": "Check the example reserve",
                       "selection": {"workload": "medium"}})
    held = h.wait_for(reserved, "blocked", fresh["id"])
    assert held["reserve_held"] and "at 90% usage or more" in held["progress"], held
    meter.unlink()
    sql("DELETE FROM rate_windows WHERE login='local' AND provider='codex'")

    codex = {"provider": "codex", "workload": "big", "model": "standard"}
    request(routes + "/presets", {"role": "DEV", **codex, "fallback": fallback})
    step = request(routes + "/runs", {"kind": "build", "prompt": "Fix example addition. LIMIT_DEV_CODEX_MID",
                   "selection": {"workload": "big"}, "reviewer": claude})
    until(lambda: current(step)["progress"] == WAITS, lambda: current(step))
    assert current(step)["delivery"]["stage"] == "continuing"
    assert sql(f"SELECT count(*) FROM runs WHERE parent_run='{step['id']}' AND status='queued' AND held='{WAITS}'") == "1"
    limited = request(routes + "/runs", {"kind": "build", "prompt": "Fix example addition. LIMIT_REV_CLAUDE_START",
                      "selection": opencode.CODEX, "reviewer": claude})
    paused = h.wait_for(limited, "blocked", fresh["id"])
    assert paused["delivery"]["stage"] == "limited" and "Claude Code usage limit" in paused["progress"], paused

    unlock(h)
    opened = time.monotonic()
    h.wait_for(asks, "complete")
    until(lambda: (p := pull(second)) and p["reviewed"], "the second pull request")
    until(lambda: pull(first)["state"] == "merged", "the merge")
    assert "held" not in pull(first)["merge"]
    assert time.monotonic() - opened < 30
    assert git_push.git("--git-dir", str(remote), "rev-parse", "main") != tip
    asked, tokens = gh()
    assert set(tokens) == {(True, True)}, (asked, tokens)
    assert own not in (root / "daemon.log").read_text(errors="replace")
    assert h.wait_for(upkeep, "verified", project["id"])["delivery"]["rounds"]
    until(lambda: closing() == "done", closing)
    accepted = request(event_intake.IMPORT, packet, headers=event_intake.HEADERS)
    assert accepted["status"] == "synced", accepted
    print("✓ Maintenance waited for the project token and the same signed delivery was accepted after opening",
          flush=True)
    assert h.wait_for(routed, "complete", fresh["id"])["provider"] == "opencode"
    continued = h.wait_for(step, "verified", fresh["id"])
    assert continued["delivery"]["rounds"][0]["developer"]["provider"] == "opencode"
    print("✓ Opened: all of it goes on by itself, with the project's own token", flush=True)
