"""Global defaults on a disposable server: integration.py --global-defaults.

Each value is the project's own, else the global one, else the suggested one.
Two projects, a second person, and an upgrade of saved settings."""
from pathlib import Path
import json
import os
import subprocess
import time
import uuid

from defaults import DIRECT, QUALITY

# What the release suggests for a sprint, in the shape somebody saves it.
BUILT_IN_SPRINT = dict(QUALITY)
SPRINT = dict(QUALITY, max_units=3)
SUGGESTED = {part: "suggested" for part in ("quick", "medium", "big", "sprint", "review_rounds")}


def key():
    return str(uuid.uuid4())


def exercise(h, project, fresh):
    api, sql, wait, cli, user = h.request, h.sql, h.wait_for, h.cli, h.USER
    a, b = project["id"], fresh["id"]
    A, B = "projects/" + a, "projects/" + b
    # The fake harness works only in a checkout marked as the test repository.
    (Path(fresh["path"]) / ".test-repository").write_text("Subfloor integration test")

    def state(pid=a, remote=None):
        return api("state?project=" + pid, remote=remote)

    def presets(pid=a, remote=None):
        return {(p["role"], p["workload"]): (p["model"], p.get("source", "project"))
                for p in state(pid, remote)["presets"]}

    def preset(scope, model, role="DEV", workload="quick", provider="codex", remote=None, **extra):
        path = "defaults/presets" if scope is None else scope + "/presets"
        return api(path, dict(role=role, workload=workload, provider=provider, model=model, **extra), remote=remote)

    def ran(pid, workload="quick"):
        """The model of a new DEV chat there, as the command line starts it."""
        return wait(cli("run", pid, "ask", "Look at the calculator", "--workload", workload), "complete", pid)["model"]

    # ---- Nothing is set: every value is the suggested one.
    first = state()
    assert first["presets"] == first["global_presets"] == []
    assert first["delivery_defaults"]["sources"] == SUGGESTED == first["global_delivery"]["sources"]
    assert first["server_defaults"] == dict(draft_prs=True, team="solo",
        sources=dict(draft_prs="suggested", team="suggested", commands="suggested")), first["server_defaults"]
    assert first["commands_default"] == "approve"
    assert ran(a) is None

    # ---- Model presets: suggested, global, project, and back, both ways.
    preset(None, "everywhere")
    assert presets(a) == presets(b) == {("DEV", "quick"): ("everywhere", "global")}
    assert [p["model"] for p in state()["global_presets"]] == ["everywhere"]
    assert ran(a) == ran(b) == "everywhere"
    preset(A, "here")
    assert presets(a) == {("DEV", "quick"): ("here", "project")}
    assert presets(b) == {("DEV", "quick"): ("everywhere", "global")}
    preset(None, "later")
    assert (ran(a), ran(b)) == ("here", "later")
    preset(A, None, reset=True)
    assert presets(a) == presets(b) == {("DEV", "quick"): ("later", "global")}
    preset(None, None, reset=True)
    assert presets(a) == presets(b) == {} and ran(a) is None
    # The project first, then the global one.
    preset(A, "here")
    preset(None, "after")
    assert (ran(a), ran(b)) == ("here", "after")
    preset(None, None, reset=True)
    assert presets(a) == {("DEV", "quick"): ("here", "project")} and presets(b) == {}
    preset(A, None, reset=True)
    assert sql("SELECT count(*) FROM model_presets") == sql("SELECT count(*) FROM global_presets") == "0"
    # A second person keeps their own global presets, and nobody else's reach them.
    preset(None, "owners")
    assert presets(a, user) == {}
    preset(None, "guests", remote=user)
    assert presets(a, user) == {("DEV", "quick"): ("guests", "global")}
    assert presets(a) == {("DEV", "quick"): ("owners", "global")}
    preset(None, None, remote=user, reset=True)
    assert presets(a, user) == {} and presets(a) == {("DEV", "quick"): ("owners", "global")}
    preset(None, "guests", remote=user)
    preset(None, None, reset=True)
    assert presets(a, user) == {("DEV", "quick"): ("guests", "global")} and presets(a) == {}
    preset(None, None, remote=user, reset=True)
    api("defaults/presets", dict(role="OPS", workload="quick", provider="codex", model="x"), status=400)
    print("✓ Presets: suggested, global, project and back, per project and per person", flush=True)

    # ---- A chat another role's message opens runs on the person's preset too.
    api(A, {**project, "mode": "small"})
    preset(None, "gpt-advisor", role="ADM", workload="medium")
    escalation = {"to": "ADM", "kind": "escalation", "body": "Which runner image?\nROLE_MSG answer"}
    wait(api(A + "/runs", {"kind": "ask", "prompt": "Check. ROLE_MSG send " + json.dumps(escalation)}), "complete")
    woken = f"""SELECT r.model||'|'||r.workload FROM runs r JOIN conversations c ON c.id=r.conversation_id
        WHERE c.project_id='{a}' AND c.role='ADM' AND r.status='complete'"""
    until(lambda: sql(woken), "the ADM chat")
    assert sql(woken) == "gpt-advisor|medium", sql(woken)
    preset(None, None, role="ADM", workload="medium", reset=True)
    print("✓ A chat opened by a role message uses the person's preset", flush=True)

    # ---- Delivery defaults, one part at a time.
    def own(pid=a, remote=None):
        return state(pid, remote)["delivery_defaults"]

    def everywhere(remote=None, status=200, **defaults):
        data = state(remote=remote)
        api("defaults/delivery", dict(user=data["user"], expected=data["global_delivery"], defaults=defaults),
            remote=remote, status=status)

    def here(pid=a, remote=None, status=200, **defaults):
        data = state(pid, remote)
        api(f"projects/{pid}/delivery-defaults", dict(project=pid, user=data["user"],
            expected=data["delivery_defaults"], defaults=defaults), remote=remote, status=status)

    def part(found, name):
        return found[name], found["sources"][name]

    assert part(own(), "quick") == (DIRECT, "suggested") and part(own(), "review_rounds") == (5, "suggested")
    assert part(own(), "sprint") == (None, "suggested")
    stale = state()["global_delivery"]
    everywhere(quick=QUALITY, sprint=SPRINT, review_rounds=2)
    api("defaults/delivery", dict(user=h.OWNER, expected=stale, defaults=dict(quick=DIRECT)), status=409)
    for pid in (a, b):
        assert part(own(pid), "quick") == (QUALITY, "global") and part(own(pid), "review_rounds") == (2, "global")
        assert part(own(pid), "sprint") == (SPRINT, "global") and part(own(pid), "medium") == (DIRECT, "suggested")
    here(quick=DIRECT, review_rounds=4)
    assert part(own(a), "quick") == (DIRECT, "project") and part(own(a), "review_rounds") == (4, "project")
    assert part(own(a), "sprint") == (SPRINT, "global")
    assert part(own(b), "quick") == (QUALITY, "global") and part(own(b), "review_rounds") == (2, "global")
    everywhere(quick=dict(QUALITY, repairs=0), big=QUALITY, sprint=SPRINT, review_rounds=3)
    assert part(own(a), "quick") == (DIRECT, "project") and part(own(a), "big") == (QUALITY, "global")
    assert part(own(b), "quick") == (dict(QUALITY, repairs=0), "global")
    here()  # Use global default, for every part.
    assert own(a)["sources"] == own(b)["sources"]
    assert part(own(a), "quick") == (dict(QUALITY, repairs=0), "global")
    assert sql("SELECT count(*) FROM delivery_defaults") == "0"
    here(medium=QUALITY, sprint=BUILT_IN_SPRINT)
    everywhere()  # Use suggested.
    assert part(own(a), "medium") == (QUALITY, "project") and part(own(b), "medium") == (DIRECT, "suggested")
    assert part(own(a), "sprint") == (BUILT_IN_SPRINT, "project")
    here()
    assert own(a)["sources"] == SUGGESTED and sql("SELECT count(*) FROM global_delivery_defaults") == "0"
    # Each person has their own.
    everywhere(quick=QUALITY)
    assert part(own(a, user), "quick") == (DIRECT, "suggested")
    everywhere(user, medium=QUALITY)
    assert part(own(a, user), "medium") == (QUALITY, "global") and part(own(a), "medium") == (DIRECT, "suggested")
    everywhere(user)
    everywhere()
    # Mixed helpers need saved DEV presets where the default applies.
    helped = dict(QUALITY, helpers=["medium"])
    everywhere(status=400, quick=helped)
    preset(None, "advice", workload="medium")
    everywhere(quick=helped)
    here(quick=helped)
    assert part(own(b), "quick") == (helped, "global")
    here()
    everywhere()
    preset(None, None, workload="medium", reset=True)
    print("✓ Delivery and sprint defaults: suggested, global, project and back, per part, project and person",
          flush=True)

    # ---- New work captures what applies when it starts.
    def build(*extra):
        return wait(cli("build", a, "Fix the calculation", "--workload", "quick", *extra), "verified", timeout=90)

    assert build()["delivery"] is None
    everywhere(quick=QUALITY, sprint=dict(SPRINT, max_units=2), review_rounds=2)
    reviewed = build()
    assert reviewed["delivery"]["repairs"] == 1 and reviewed["delivery"]["review_rounds"] == 2
    here(quick=DIRECT)
    assert build()["delivery"] is None
    here(review_rounds=7)
    assert build()["delivery"]["review_rounds"] == 7
    api(A + "/features", dict(title="Verify the total", criteria="Two plus three is five.", status="next"))

    def sprint():
        run = wait(cli("sprint", a, "1", "--request-id", key()), "verified", timeout=120)
        return run["delivery"]["max_units"], run["delivery"]["review_rounds"]

    assert sprint() == (2, 7)
    # Work that ran keeps what it captured.
    everywhere()
    here()
    assert wait(reviewed, "verified")["delivery"]["review_rounds"] == 2
    print("✓ Builds and sprints start on the value that applies, and keep it", flush=True)

    # ---- What only the server owner sets.
    def shared(**change):
        return api("server/defaults", change)

    def drafts(pid):
        found = api(f"projects/{pid}/merge-settings")
        return found["draft_prs"], found["draft_prs_source"]

    for path, change in (("server/defaults", dict(draft_prs=False)), ("server/defaults", dict(team="large")),
                         ("server/commands", dict(mode="full"))):
        api(path, change, remote=user, status=403)
    assert state(remote=user)["server_defaults"] == first["server_defaults"]
    assert drafts(a) == drafts(b) == (True, "suggested")
    shared(draft_prs=False)
    assert drafts(a) == drafts(b) == (False, "global")
    api(A + "/merge-settings", dict(draft_prs=True))
    assert drafts(a) == (True, "project") and drafts(b) == (False, "global")
    shared(draft_prs=True)
    assert drafts(a) == (True, "project") and drafts(b) == (True, "global")
    api(A + "/merge-settings", dict(draft_prs=None))
    assert drafts(a) == (True, "global")
    shared(draft_prs=None)
    assert drafts(a) == drafts(b) == (True, "suggested")
    api(A + "/merge-settings", dict(draft_prs=False))
    shared(draft_prs=True)
    assert drafts(a) == (False, "project") and drafts(b) == (True, "global")
    api(A + "/merge-settings", dict(follow_checkout=True))  # Another setting leaves it.
    assert drafts(a) == (False, "project")
    api(A + "/merge-settings", dict(draft_prs=None))
    shared(draft_prs=None)

    # The team a new project starts with. Existing projects keep theirs.
    def teams():
        return {p["name"]: p["mode"] for p in state()["projects"]}

    folder = Path(project["path"]).parent
    before = teams()
    shared(team="large")
    assert state()["server_defaults"]["team"] == "large" and teams() == before
    created = api("projects", dict(path=str(folder / "third"), create=True))
    assert created["mode"] == "large"
    adopted = folder / "fourth"
    subprocess.run(["git", "init", "-q", "-b", "main", str(adopted)], check=True)
    subprocess.run(["git", "-C", str(adopted), "-c", "user.name=Test", "-c", "user.email=test@example.test",
                    "-c", "core.hooksPath=/dev/null", "commit", "-q", "--allow-empty", "-m", "start"], check=True)
    assert api("projects", dict(path=str(adopted)))["mode"] == "large"
    assert api("projects", dict(path=str(folder / "fifth"), create=True, mode="solo"))["mode"] == "solo"
    api("server/defaults", dict(team="huge"), status=400)
    shared(team=None)
    assert api("projects", dict(path=str(folder / "sixth"), create=True))["mode"] == "solo"
    assert {name: mode for name, mode in teams().items() if name in before} == before

    def commands():
        found = state()
        return found["commands_default"], found["server_defaults"]["sources"]["commands"]

    api("server/commands", dict(mode="full"))
    assert commands() == ("full", "global")
    api("server/commands", dict(mode=None))
    assert commands() == ("approve", "suggested")
    print("✓ Draft PRs, team size and Commands: owner only, and only new projects take the team", flush=True)

    # ---- The global Medium feature REV preset reviews maintenance events.
    for number, pid in enumerate((a, b), 1):
        sql(f"""INSERT INTO github_projects(project_id,revision,repository,ci,required)
                VALUES('{pid}',1,'owner/repo{number}','off','[]');
            INSERT INTO maintenance_projects(project_id,mode) VALUES('{pid}','prepare');
            UPDATE maintenance_projects SET event_action='sync',event_pin='x',event_repository={number},
                event_installation=1,event_enabled=now() WHERE project_id='{pid}'""")
    armed = "SELECT string_agg(event_action,',' ORDER BY event_repository NULLS LAST) FROM maintenance_projects"
    preset(A, "own-reviewer", role="REV", workload="medium")
    sql(f"""UPDATE maintenance_projects SET event_action='sync',event_pin='x',event_repository=1,
            event_installation=1,event_enabled=now() WHERE project_id='{a}'""")
    preset(None, "reviewer", role="REV", workload="medium", remote=user)
    preset(None, "reviewer", role="REV", workload="quick")
    assert sql(armed) == "sync,sync", sql(armed)
    preset(None, "reviewer", role="REV", workload="medium")
    assert sql(f"SELECT event_action FROM maintenance_projects WHERE project_id='{a}'") == "sync"
    assert sql(f"SELECT event_action FROM maintenance_projects WHERE project_id='{b}'") == "off"
    sql("DELETE FROM maintenance_projects; DELETE FROM github_projects; DELETE FROM global_presets")
    preset(A, None, role="REV", workload="medium", reset=True)
    print("✓ A changed global reviewer disarms maintenance events of the projects that use it", flush=True)

    upgrade(h, a, b)


def until(found, what, seconds=30):
    end = time.monotonic() + seconds
    while not found():
        assert time.monotonic() < end, what
        time.sleep(.1)


def upgrade(h, a, b):
    """Migration 0137 over settings saved before it, in this private database."""
    sql, api, user = h.sql, h.request, h.USER

    def saved(**parts):
        return json.dumps(dict(quick=DIRECT, medium=DIRECT, big=DIRECT, sprint=None, review_rounds=5) | parts)

    h.stop()
    sql(f"""BEGIN;
        DROP VIEW effective_presets;
        DROP TABLE global_presets, global_delivery_defaults, server_defaults;
        DROP FUNCTION disarm_following_events(), draft_prs_on(boolean);
        UPDATE projects SET draft_prs=true WHERE draft_prs IS NULL;
        ALTER TABLE projects ALTER draft_prs SET DEFAULT true, ALTER draft_prs SET NOT NULL;
        UPDATE command_settings SET mode='full';
        ALTER TABLE command_settings ALTER mode SET DEFAULT 'approve', ALTER mode SET NOT NULL;
        UPDATE projects SET draft_prs=false WHERE id='{b}';
        INSERT INTO model_presets(project_id,login,role,workload,provider,model)
            VALUES('{a}','local','DEV','quick','codex','kept');
        DELETE FROM delivery_defaults;
        INSERT INTO delivery_defaults(project_id,login,policies) VALUES
            ('{a}','local','{saved(medium=QUALITY)}'),
            ('{a}','{user}','{saved(sprint=BUILT_IN_SPRINT)}'),
            ('{b}','local','{saved(quick=QUALITY, sprint=SPRINT, review_rounds=3)}');
        DELETE FROM _sqlx_migrations WHERE version=137;
        COMMIT""")
    h.launch()

    def parts(pid, login):
        found = sql(f"SELECT coalesce((SELECT policies FROM delivery_defaults WHERE project_id='{pid}' "
                    f"AND login='{login}'),'null')")
        return json.loads(found)

    assert parts(a, "local") == dict(medium=QUALITY)
    assert parts(a, user) is None
    assert parts(b, "local") == dict(quick=QUALITY, sprint=SPRINT, review_rounds=3)
    state = api("state?project=" + a)
    assert [(p["model"], p.get("source")) for p in state["presets"]] == [("kept", None)]
    assert state["delivery_defaults"]["sources"] == dict(SUGGESTED, medium="project")
    assert sql(f"SELECT coalesce(draft_prs::text,'follows') FROM projects WHERE id='{a}'") == "follows"
    assert sql(f"SELECT coalesce(draft_prs::text,'follows') FROM projects WHERE id='{b}'") == "false"
    assert state["server_defaults"]["draft_prs"] is True
    assert state["server_defaults"]["sources"]["draft_prs"] == "suggested"
    assert state["commands_default"] == "full" and state["server_defaults"]["sources"]["commands"] == "global"
    print("✓ An upgrade keeps what somebody chose; what was never a choice follows", flush=True)
