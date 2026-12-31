"""Solo, Small team and Large team from integration.py --team.

Seats follow the mode, sprints need a team, a smaller team drains seats and
lets their work finish, and an earlier Team project upgrades to a Small team.
"""
import json
import os
from pathlib import Path
import subprocess
import uuid

SOLO = [("PLN", 1, "open"), ("DEV", 1, "open"), ("REV", 1, "open")]
SMALL = [("PLN", 1, "open"), ("DEV", 1, "open"), ("DEV", 2, "open"), ("REV", 1, "open")]
LARGE = [("PLN", 1, "open"), ("PLN", 2, "open")] + [("DEV", n, "open") for n in range(1, 5)] + \
    [("REV", n, "open") for n in range(1, 4)]


def seat_work(migrations):
    """The latest seat_work view, replayed after 0065: only running turns hold
    a seat (0067), and a step holds a seat of its own role (0070)."""
    text = (migrations / "0070_conductor.sql").read_text()
    return text[text.index("-- seat_work begin"):text.index("-- seat_work end")]


def seats(migrations):
    """The latest team_size (0106), which gives a Solo project its PLN seat."""
    text = (migrations / "0106_planned_work.sql").read_text()
    return text[text.index("CREATE OR REPLACE FUNCTION team_size"):text.index("-- A mini-sprint names a planner")]


def exercise(h, project):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    path = f"projects/{pid}"
    runs = path + "/runs"
    team = path + "/team"
    codex = {"provider": "codex", "workload": "medium"}
    claude = {"provider": "claude", "workload": "medium", "model": "sonnet"}

    def roster(expected_mode=None):
        found = request(team)
        if expected_mode:
            assert found["mode"] == expected_mode, found
        listed = next(p for p in request("state?project=" + pid)["projects"] if p["id"] == pid)
        assert listed["mode"] == found["mode"] and listed["seats"] == found["seats"]
        return [(s["role"], s["lane"], s["state"]) for s in found["seats"]]

    def busy():
        return [(s["role"], s["lane"]) for s in request(team)["seats"] if s["busy"]]

    def lane(turn):
        return sql(f"SELECT coalesce(lane::text,'') FROM conversations WHERE id='{turn['conversation_id']}'")

    def running(turn):
        return h.await_input(turn, lambda row: row["status"] == "running" and row["input_open"], timeout=20)

    def finish(turn, **extra):
        request(f"runs/{turn['id']}/steer", {**h.update("finish now"), **extra})

    # Solo: one PLN seat to plan, one DEV seat to build and the REV seat for reviews.
    assert roster("solo") == SOLO
    _, body = request(runs, {"kind": "sprint", "prompt": "Add the two invoice amounts"}, status=400, raw=True)
    assert b"Sprints require Team mode." in body, body
    # Solo has REV chats: the person can ask REV about something directly.
    asked = request(runs, {"kind": "ask", "role": "REV", "prompt": "Review the totals"})
    wait(asked, "complete")
    assert lane(asked) == "1"
    request(path, {**project, "mode": "team"}, status=400)
    request(team, {"mode": "medium"}, status=400)
    # Only a project admin changes the team.
    request(team, {"mode": "large"}, remote=h.USER, status=403)

    # The project form and the team route set the same mode, and each mode fills its seats.
    request(path, {**project, "mode": "small"})
    assert roster("small") == SMALL
    request(team, {"mode": "large"})
    assert roster("large") == LARGE
    # sf team shows and sets the mode. Shrinking with nothing running closes
    # the lanes above the new count at once.
    assert h.cli("team", pid) == request(team)
    assert h.cli("team", pid, "small")["seats"] == request(team)["seats"]
    assert roster("small") == SMALL
    assert sql(f"SELECT string_agg(role||lane,',' ORDER BY role,lane) FROM project_seats "
               f"WHERE project_id='{pid}' AND state='closed'") == "DEV3,DEV4,PLN2,REV2,REV3"
    print("✓ Solo, Small team and Large team fill their seats; Solo still refuses sprints", flush=True)

    # Two DEV chats at once take DEV 1 and DEV 2 and run side by side (src/scheduler.rs).
    first = request(runs, {"kind": "ask", "prompt": "Long running first look", "selection": codex})
    running(first)
    second = request(runs, {"kind": "ask", "prompt": "Long running second look", "selection": codex})
    running(second)
    assert (lane(first), lane(second)) == ("1", "2")
    assert sorted(busy()) == [("DEV", 1), ("DEV", 2)]
    # Solo drains DEV 2 and lets its queued turn finish.
    assert request(team, {"mode": "solo"})["mode"] == "solo"
    assert roster("solo") == [("PLN", 1, "open"), ("DEV", 1, "open"), ("DEV", 2, "draining"), ("REV", 1, "open")]
    # A draining seat takes no new turns: a third chat queues on DEV 1.
    third = request(runs, {"kind": "ask", "prompt": "Which file adds the numbers?", "selection": codex})
    assert lane(third) == "1"
    finish(first)
    assert wait(first, "complete")["status"] == "complete"
    running(second)
    assert roster() == [("PLN", 1, "open"), ("DEV", 1, "open"), ("DEV", 2, "draining"), ("REV", 1, "open")]
    finish(second)
    wait(second, "complete")
    wait(third, "complete")
    assert roster() == SOLO
    threads = {t["id"]: t for t in request("state?project=" + pid)["conversations"]}
    assert threads[second["conversation_id"]]["lane"] == 2 and threads[first["conversation_id"]]["lane"] == 1
    print("✓ Solo drained DEV 2: its queued turn ran and finished, then the seat closed; chats kept", flush=True)

    # Sprints run in Small and Large. One that began there concludes after a switch to Solo.
    request(team, {"mode": "small"})
    sprint = request(runs, {"kind": "sprint", "prompt": "Add the two invoice amounts\nREV_HOLD_DEV",
                            "selection": codex, "planner": claude, "reviewer": claude})
    h.await_input(sprint, lambda row: row["input_open"] and row["delivery"].get("stage") == "development",
                  timeout=30)
    # The sprint's develop step holds a DEV seat (DEV 1, the chat's); its PLN
    # and REV steps take seats of their own roles only while they run.
    assert busy() == [("DEV", 1)] and lane(sprint) == "1", (busy(), lane(sprint))
    request(team, {"mode": "solo"})
    assert roster("solo") == SOLO
    finish(sprint, stage="development")
    done = wait(sprint, "verified", timeout=60)
    assert done["delivery"]["stage"] == "concluded" and done["delivery"]["rounds"][-1]["verdict"] == "approved"
    assert roster() == SOLO
    request(team, {"mode": "large"})
    big = request(runs, {"kind": "sprint", "prompt": "Add the two invoice amounts", "selection": codex})
    assert wait(big, "verified", timeout=60)["kind"] == "sprint"
    print("✓ Sprints run in Small and Large; a sprint under way concluded in Solo", flush=True)

    # A sprint releases the named developer while REV works. The repair
    # then goes to another free developer, in the same worktree.
    task = request(runs, {"kind": "sprint", "prompt": "Add the two invoice amounts REV_SLOW REV_REPAIR",
                          "lane": 2, "planner_lane": 2, "selection": codex,
                          "planner": claude, "reviewer": claude, "repairs": 1})
    reviewing = h.await_input(task, lambda r: any(s["role"] == "REV" and s["status"] == "running"
                                                  for s in r.get("assignments", [])), timeout=35)
    before_tree = reviewing["worktree"]
    assert lane(task) == "2" and before_tree
    other = request(runs, {"kind": "ask", "lane": 2, "prompt": "Long running separate development", "selection": codex})
    other_row = running(other)
    assert other_row["worktree"] != before_tree and other["conversation_id"] != task["conversation_id"]
    # DEV 1's verified sprints leave no result while DEV 2 is working.
    activity_rows = request("state?project=" + pid)["agent_work"]
    assigned, = [r for r in activity_rows if r["role"] == "DEV" and r.get("work")]
    assert not any(r["role"] == "DEV" and r.get("lane") == 1 and r["results"] for r in activity_rows)
    assert assigned["lane"] == 2 and assigned["work"]["id"] == other["id"]
    request("runs/" + task["id"] + "/hold", {"paused": True})
    request("runs/" + task["id"] + "/hold", {"paused": False})
    repaired = wait(task, "verified", timeout=60)
    steps = repaired["assignments"]
    assert repaired["worktree"] == before_tree and lane(task) == "2", repaired
    assert [(s["step"], s["lane"]) for s in steps if s["role"] == "DEV"] == [("develop", 2), ("repair", 1)], steps
    assert sql(f"SELECT DISTINCT seat IS NULL AND lane IS NULL FROM runs WHERE parent_run='{task['id']}' AND step='check'") == "t"
    assert request("state?conversation=" + other["conversation_id"])["runs"][0]["status"] == "running"
    finish(other)
    wait(other, "complete")
    assert {s["lane"] for s in steps if s["role"] == "PLN"} == {2}
    assert len({s["lane"] for s in steps if s["role"] == "REV"}) == 1
    print("✓ Named sprint hands off by stage. With DEV 2 busy its repair ran on DEV 1, in the same worktree and chat", flush=True)

    # An agreed direct Build in a numbered DEV chat keeps that developer.
    # Its check must still run once a lower-numbered seat is free.
    agreed = request(runs, {"kind": "build", "prompt": "Add the two invoice amounts",
                            "lane": 2, "selection": codex, "planner": claude, "reviewer": claude})
    wait(agreed, "verified", timeout=45)
    assert sql(f"SELECT string_agg(DISTINCT lane::text, ',') FROM runs WHERE parent_run='{agreed['id']}' "
               "AND seat='DEV'") == "2"

    # A busy selected planner keeps the next turn. Automatic work and
    # another window must never replace a deliberate return address.
    def planner(prompt, lane, **extra):
        return request(runs, {"kind": "ask", "role": "PLN", "lane": lane,
                              "selection": codex, "prompt": prompt, **extra})

    def browser(phase, **data):
        fixture = {"project": pid, "phase": phase, **data}
        subprocess.run(["node", "tests/browser.mjs", str(h.port), "--team", json.dumps(fixture)], check=True)

    def marker(lane):
        return sql(f"SELECT conversation_id FROM current_chats WHERE project_id='{pid}' "
                   f"AND login='local' AND role='PLN' AND lane={lane}")

    first_plan = planner("Common phrase one", 1)
    wait(first_plan, "complete")
    a = first_plan["conversation_id"]
    request(f"conversations/{a}/close", {})

    def activity():
        return sql(f"""SELECT count(*),sum((session_id IS NOT NULL)::int),
                        (SELECT count(*) FROM chat_closings),(SELECT count(*) FROM chat_compactions),
                        (SELECT count(*) FROM model_usage)
                       FROM runs""")

    quiet = activity()
    browser("empty", a=a)
    assert marker(1) == a and marker(2) == "" and activity() == quiet
    first_two = planner("Common phrase older", 2)
    wait(first_two, "complete")
    b = first_two["conversation_id"]
    assert lane(first_two) == "2"
    request(f"conversations/{b}/current", {})
    request(f"conversations/{b}/current", {}, remote=h.USER, status=404)
    assert not request("state?project=" + pid, remote=h.USER)["agent_history"]
    request(runs, {"conversation_id": b, "kind": "ask", "lane": 1, "prompt": "Wrong planner"}, status=409)
    request(runs, {"kind": "ask", "role": "PLN", "lane": 3, "prompt": "No such seat"}, status=409)
    busy_plan = planner("Long running Common phrase newer", 2)
    running(busy_plan)
    c = busy_plan["conversation_id"]
    assert lane(busy_plan) == "2"
    token = str(uuid.uuid4())
    queued_plan = planner("Return to my session", 2, conversation_id=b, request_id=token)
    assert queued_plan == planner("Return to my session", 2, conversation_id=b, request_id=token)
    assert marker(2) == b and lane(queued_plan) == "2"
    h.await_input(queued_plan, lambda row: row["status"] == "queued" and "Waiting for PLN 2" in row["progress"])
    assert ("PLN", 1) not in busy()
    activity_rows = request("state?project=" + pid)["agent_work"]
    queued_work, = [r for r in activity_rows if r["role"] == "PLN"]
    assert queued_work["lane"] == 2 and queued_work["queued"] == 1
    assert (queued_work["work"]["id"], queued_work["next"]["id"]) == (busy_plan["id"], queued_plan["id"])
    assert not request("state?project=" + pid, remote=h.USER)["agent_work"]
    browser("busy", b=b, c=c)
    finish(busy_plan)
    wait(busy_plan, "complete")
    follow = wait(queued_plan, "complete")
    assert follow["context_stats"]["resumed"], follow["context_stats"]
    assert sql(f"SELECT count(*), count(DISTINCT session_id),count(DISTINCT worktree),min(lane),max(lane) "
               f"FROM runs WHERE conversation_id='{b}'") == "2|1|1|2|2"
    assert marker(2) == b
    # A separate agent has more recent conversations than the global page.
    sql(f"""WITH many AS (
                INSERT INTO conversations(project_id,owner_login,title,role,lane)
                SELECT '{pid}','local','Other chat '||n,'DEV',4 FROM generate_series(1,501) n
                UNION ALL SELECT '{pid}'::uuid,'local','Unnumbered planner','PLN',NULL RETURNING id)
             INSERT INTO runs(conversation_id,kind,prompt,answer,status,dev,verify)
             SELECT id,'ask','Standalone','Unrelated','complete','Local','' FROM many""")
    assert b not in {row["id"] for row in request("state?project=" + pid)["conversations"]}
    history = request(path + "/history?role=PLN&lane=2")
    assert [row["id"] for row in history] == [b, c] and history[0]["current"]
    assert not request(path + "/history?role=PLN&lane=2", remote=h.USER)
    quiet = activity()
    browser("history", a=a, b=b, c=c)
    assert activity() == quiet
    print("✓ Private numbered histories, Current, empty navigation, closed chats and one same-agent resume", flush=True)

    # The browser: the three choices with their counts, a switch down with work running,
    # the roster with a draining seat and chats labelled DEV 1 and DEV 2.
    request(team, {"mode": "small"})
    busy_turn = request(runs, {"kind": "ask", "prompt": "Long running export check", "selection": codex})
    running(busy_turn)
    queued = request(runs, {"kind": "ask", "prompt": "Long running import check", "selection": codex})
    running(queued)
    assert (lane(busy_turn), lane(queued)) == ("1", "2")
    fixture = {"project": pid, "first": busy_turn["conversation_id"], "second": queued["conversation_id"]}
    subprocess.run(["node", "tests/browser.mjs", str(h.port), "--team", json.dumps(fixture)], check=True)
    assert roster("solo") == [("PLN", 1, "open"), ("DEV", 1, "open"), ("DEV", 2, "draining"), ("REV", 1, "open")]
    finish(busy_turn)
    wait(busy_turn, "complete")
    running(queued)
    finish(queued)
    wait(queued, "complete")
    assert roster() == SOLO
    request(runs, {"kind": "ask", "conversation_id": b, "prompt": "Stay on PLN 2"}, status=409)
    print("✓ Browser switch to Solo drained DEV 2 without cancelling its turn", flush=True)

    # An earlier Team project upgrades to a Small team with PLN 1, DEV 2 and REV 1.
    # Replay migration 0065 over the earlier schema in this private cluster.
    request(team, {"mode": "large"})
    chats = sql(f"SELECT count(*) FROM conversations WHERE project_id='{pid}'")
    h.stop()
    migrations = Path(os.environ.get("SF_TEST_MIGRATIONS", "migrations"))
    # These later views and the history index depend on conversations.lane,
    # and 0065 cannot replace the later view of follow-ups by its own.
    # Save the exact installed definitions, then put them back after the
    # real pre-seat upgrade, while the disposable host is still stopped.
    activity = "".join(f"CREATE VIEW {view} AS " + sql(f"SELECT pg_get_viewdef('{view}'::regclass)") + "\n"
                       for view in ("work_activity", "chat_activity", "visible_activity"))
    follow_ups = "DROP VIEW eligible_job_follow_ups;" + "".join(
        f"CREATE VIEW {view} AS " + sql(f"SELECT pg_get_viewdef('{view}'::regclass)") + "\n"
        for view in ("eligible_job_follow_ups", "machine_work"))
    history = sql("SELECT pg_get_indexdef('agent_chats'::regclass)") + ";"
    sql("""
        BEGIN;
        SET CONSTRAINTS ALL IMMEDIATE;
        DROP TRIGGER team_roster ON projects;
        DROP TRIGGER release_seats ON runs;
        DROP FUNCTION team_roster(),release_seats(),resize_team(uuid),choose_seat(uuid),
            team_seats(uuid),close_drained_seats(uuid);
        DROP VIEW seat_work;
        DROP FUNCTION team_size(text,text);
        DROP TABLE project_seats;
        DROP VIEW visible_activity;
        DROP VIEW chat_activity;
        DROP VIEW work_activity;
        DROP VIEW machine_work;
        DROP VIEW eligible_job_follow_ups;
        ALTER TABLE conversations DROP COLUMN lane;
        DROP TRIGGER disarm_event_environment ON projects;
        CREATE TRIGGER disarm_event_environment AFTER UPDATE OF environment_revision,mode ON projects
            FOR EACH ROW WHEN ((OLD.environment_revision,OLD.mode)<>(NEW.environment_revision,NEW.mode))
            EXECUTE FUNCTION disarm_maintenance_events();
        ALTER TABLE projects DROP CONSTRAINT projects_mode_check;
        UPDATE projects SET mode=CASE WHEN mode='solo' THEN 'solo' ELSE 'team' END;
        ALTER TABLE projects ADD CONSTRAINT projects_mode_check CHECK (mode IN ('solo','team'));
        -- The follow-up view in 0065 uses the column name from before 0145.
        ALTER TABLE runs RENAME COLUMN job_follow_up TO wake_on_jobs;
    """ + (migrations / "0065_team.sql").read_text() + seat_work(migrations) + seats(migrations) + """
        ALTER TABLE runs RENAME COLUMN wake_on_jobs TO job_follow_up;
    """ + follow_ups + history + activity + "COMMIT;")
    h.launch()
    assert roster("small") == SMALL
    assert sql(f"SELECT count(*) FROM conversations WHERE project_id='{pid}'") == chats
    assert sql("SELECT count(*) FROM project_seats WHERE state<>'open'") == "0"
    # Every other project of that day is Solo and has its PLN seat now.
    assert sql("SELECT count(*) FROM projects p WHERE mode='solo' AND NOT EXISTS("
               "SELECT FROM project_seats s WHERE s.project_id=p.id AND s.role='PLN' AND s.state='open')") == "0"
    print("✓ An earlier Team project upgraded to a Small team with PLN 1, DEV 2 and REV 1", flush=True)
