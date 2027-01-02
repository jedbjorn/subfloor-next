"""Durable steps from integration.py --conductor.

A sprint or a reviewed Build runs as steps (src/conductor): it survives a
server restart and an in-app update, each step holds a seat of its own role,
and cancelling the work stops its step. Fixture turns hold on HOLD:name until
the test creates the file; unit two of UNITS_SECOND_HOLD waits for a steer.
"""
import json
import os
from pathlib import Path
import subprocess
import time
from waiting import until


def exercise(h, project):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs = url + "/runs"
    team = {**project, "mode": "small"}
    request(url, team)
    codex = {"provider": "codex", "workload": "big", "model": "standard"}
    claude = {"provider": "claude", "workload": "medium", "model": "sonnet", "effort": "high"}
    holds = [Path(h.env["CODEX_HOME"]) / "holds", Path(h.env["CLAUDE_CONFIG_DIR"]) / "holds"]
    screenshots = os.environ.get("SF_SCREENSHOTS")

    def sprint(prompt, **extra):
        return request(runs, {"kind": "sprint", "prompt": prompt, "selection": codex, "reviewer": claude,
                              "planner": claude, "max_units": 3, **extra})

    def build(prompt, **extra):
        return request(runs, {"kind": "build", "prompt": prompt, "selection": codex, "reviewer": codex, **extra})

    def current(row):
        return next(r for r in request("state?conversation=" + row["conversation_id"])["runs"] if r["id"] == row["id"])

    def usage(row):
        return sql(f"SELECT string_agg(step,',' ORDER BY recorded_at) FROM model_usage WHERE run_id='{row['id']}'")

    def steps(row, where="true"):
        return sql(f"""SELECT coalesce(string_agg(s.step||coalesce(':'||w.unit,'')||':'||s.status||':'||s.restarts,',' ORDER BY s.created_at),'')
                       FROM runs s LEFT JOIN work_items w ON w.id=s.item_id WHERE s.parent_run='{row['id']}' AND {where}""")

    def open_steps(row):
        return sql(f"SELECT count(*) FROM runs WHERE parent_run='{row['id']}' AND status IN ('queued','running')")

    def started(label, n=1, where=None):
        dirs = [where] if where else holds
        def count():
            return sum(len((d / (label + ".started")).read_text().split())
                       for d in dirs if (d / (label + ".started")).exists())
        until(lambda: count() >= n, f"{label} never started {n} times", timeout=60)

    def alive(label):
        paths = {str(d / (label + ".alive")) for d in holds}
        for fd in Path("/proc").glob("[0-9]*/fd/*"):
            try:
                if os.readlink(fd) in paths:
                    return True
            except OSError:
                pass
        return False

    def release(label, where=None):
        for d in [where] if where else holds:
            d.mkdir(exist_ok=True)
            (d / label).touch()

    def hold(label):
        for d in holds:
            (d / label).unlink(missing_ok=True)

    def unit(turn, n):
        return h.await_input(turn, lambda r: r["delivery"].get("active_unit") == n and r["input_open"], timeout=60)

    def shots(row, label):
        if screenshots:
            subprocess.run(["node", "tests/conductor.mjs", str(h.port), pid, row["id"], label], check=True)

    # 1. A server restart during unit two of three: unit two runs again in
    # the same worktree with its edits, unit one is not run again, no usage
    # is recorded twice, and the sprint finishes.
    h.one_checkout(pid)
    work = sprint("Add the two invoice amounts UNITS_TRAILING UNITS_SECOND_HOLD")
    first = unit(work, 2)
    h.one_checkout(pid, False)
    assert usage(first) == "plan,unit1", usage(first)
    assert steps(work) == "plan:complete:0,unit:1:complete:0,unit:2:running:0", steps(work)
    worktree = Path(first["worktree"])
    assert "a + b" in (worktree / "calculator.py").read_text()
    (worktree / "partial.txt").write_text("Written by unit two before the restart.\n")
    shots(work, "before-restart")
    h.stop()
    h.launch()
    again = unit(work, 2)
    assert again["worktree"] == first["worktree"] and (worktree / "partial.txt").is_file()
    assert usage(again) == "plan,unit1" and again["status"] == "running"
    assert steps(work) == "plan:complete:0,unit:1:complete:0,unit:2:running:1", steps(work)
    shots(work, "after-restart")
    request(f"runs/{work['id']}/steer", {**h.update("Cover fractions and finish now"), "unit": 2})
    done = wait(work, "verified", timeout=90)
    assert usage(done) == "plan,unit1,unit2,unit3,review,conclusion", usage(done)
    assert [u["state"] for u in done["delivery"]["units"]] == ["done"] * 3
    assert "partial.txt" in done["diff"] and "test_total.py" in done["diff"]
    assert steps(done, "s.item_id IS NOT NULL") == "unit:1:complete:0,unit:2:complete:1,unit:3:complete:0"
    assert sql(f"SELECT string_agg(state,',' ORDER BY unit) FROM work_items WHERE run_id='{work['id']}'") == "done,done,done"
    assert sql(f"SELECT count(*) FROM work_items WHERE run_id='{work['id']}' AND approved_tree IS NOT NULL") == "3"
    shots(done, "finished")
    print("✓ A restart during unit two resumed it in the same worktree with its edits; unit one was not rerun, "
          "usage was recorded once and the sprint finished", flush=True)

    # 2. A restart during the host check repeats the check, once, safely.
    slow = {**team, "verify": "sleep 3\n" + h.CHECK}
    request(url, slow)
    checked = build("Fix the totals")
    h.await_input(checked, lambda r: (r["delivery"] or {}).get("stage") == "checking"
                  and r["progress"].startswith("Round 1 · Running the saved check"), timeout=60)
    h.stop()
    h.launch()
    done = wait(checked, "verified", timeout=90)
    assert len(done["delivery"]["rounds"]) == 1 and done["delivery"]["rounds"][0]["verdict"] == "approved"
    assert usage(done) == "lead,review", usage(done)
    assert steps(done) == "develop:complete:0,check:complete:1,review:complete:0", steps(done)
    print("✓ A restart during the host check ran the check again for the same round and the work finished", flush=True)

    # 3. A restart during review runs the review again as the same round.
    # DEV (Codex) and REV (Claude Code) hold on the same name in their own homes.
    codex_holds, claude_holds = holds
    hold("rv")
    reviewed = build("Fix the totals HOLD:rv", reviewer=claude)
    started("rv", 1, codex_holds)
    release("rv", codex_holds)
    started("rv", 1, claude_holds)
    row = current(reviewed)
    assert row["delivery"]["stage"] == "review", (row["delivery"]["stage"], row["progress"], steps(reviewed))
    h.stop()
    h.launch()
    started("rv", 2, claude_holds)
    row = current(reviewed)
    assert row["status"] == "running" and len(row["delivery"]["rounds"]) == 1, row["delivery"]
    assert steps(reviewed) == "develop:complete:0,check:complete:0,review:running:1", steps(reviewed)
    # Check in lists the work once, with the seat of the step it runs.
    listed = [i for i in request("check-in")["active"] if i["conversation_id"] == reviewed["conversation_id"]]
    assert [(i["id"], i["role"]) for i in listed] == [(reviewed["id"], "REV")], listed
    release("rv", claude_holds)
    done = wait(reviewed, "verified", timeout=90)
    assert len(done["delivery"]["rounds"]) == 1 and usage(done) == "lead,review", usage(done)
    request(url, team)
    print("✓ A restart during review ran the review again as round 1", flush=True)

    # 4. Waiting at a review check-in or paused at a usage limit: a restart
    # changes nothing, and the operator's go or the reset still continues.
    # Its seven review rounds and six repairs also show that every turn's
    # tokens count once, and a review that is marked is not repeated: the server
    # dies after round 4's review recorded them, before the round was saved.
    h.ask_after(pid, 5)
    reports = holds[1].parent / "reports"
    reports.write_text("")
    sql("""CREATE FUNCTION held_save() RETURNS trigger LANGUAGE plpgsql AS
           $$ BEGIN PERFORM pg_sleep(60); RETURN NEW; END $$""")
    sql("""CREATE TRIGGER held_save BEFORE UPDATE OF delivery ON runs FOR EACH ROW
           WHEN (NEW.delivery#>>'{rounds,3,verdict}' IS NOT NULL AND OLD.delivery#>>'{rounds,3,verdict}' IS NULL)
           EXECUTE FUNCTION held_save()""")
    asked = request(runs, {"kind": "sprint", "prompt": "Cover additions. REV_ROUNDS", "selection": claude,
                           "reviewer": claude})
    saving = until(lambda: sql("SELECT pid FROM pg_stat_activity WHERE wait_event='PgSleep'"),
                   "round 4 was never saved", timeout=120)
    h.crash()
    sql(f"SELECT pg_terminate_backend({saving})")
    assert sql(f"SELECT count(*) FROM model_usage WHERE run_id='{asked['id']}' AND step='recheck2'") == "2"
    sql("DROP TRIGGER held_save ON runs")
    sql("DROP FUNCTION held_save")
    h.launch()
    asked = wait(asked, "blocked", timeout=120)
    assert asked["delivery"]["stage"] == "escalated" and len(asked["delivery"]["rounds"]) == 5
    h.stop()
    h.launch()
    time.sleep(1)
    later = current(asked)
    assert later["status"] == "blocked" and later["question"] == asked["question"] and open_steps(asked) == "0"
    request(f"runs/{asked['id']}/escalation", {"choice": "go", "round": 5})
    done = wait(asked, "verified", timeout=120)
    assert len(done["delivery"]["rounds"]) == 7 and done["delivery"]["rounds"][-1]["verdict"] == "approved"
    spent = [json.loads(line) for line in reports.read_text().splitlines()]
    reports.unlink()
    rows = sql(f"""SELECT string_agg(step||' '||n,',' ORDER BY step) FROM (SELECT step,count(*) AS n
                   FROM model_usage WHERE run_id='{asked['id']}' GROUP BY step) by_step""")
    assert rows == "lead 1,recheck 1,recheck2 5,repair 1,repair2 5,review 1", rows
    # Round 4's review was marked before the crash: it did not run again.
    assert len(spent) == 14 and all(report == spent[0] for report in spent), spent
    total = sql(f"""SELECT sum(input_tokens),sum(cached_input_tokens),sum(output_tokens)
                    FROM model_usage WHERE run_id='{asked['id']}'""")
    assert total == "|".join(str(len(spent) * spent[0][k]) for k in
                             ("input_tokens", "cache_read_input_tokens", "output_tokens")), (total, spent[0])
    limited = request(runs, {"kind": "sprint", "prompt": "Fix addition. LIMIT_DEV_CLAUDE_MID", "selection": claude,
                             "reviewer": codex})
    limited = wait(limited, "blocked", timeout=90)
    assert limited["delivery"]["stage"] == "limited" and limited["delivery"]["paused"]["seat"] == "DEV"
    h.stop()
    h.launch()
    time.sleep(1)
    later = current(limited)
    assert later["status"] == "blocked" and later["question"] == limited["question"] and open_steps(limited) == "0"
    sql(f"""UPDATE runs SET delivery=jsonb_set(jsonb_set(delivery,'{{paused,reset_at}}',
            to_jsonb(extract(epoch FROM now())::bigint-1)),'{{limits,0,reset_at}}',
            to_jsonb(extract(epoch FROM now())::bigint-1)),resume_at=now() WHERE id='{limited['id']}'""")
    # The worker resumes it within a few seconds.
    until(lambda: current(limited)["status"] != "blocked", "still paused after the reset")
    done = wait(limited, "verified", timeout=120)
    assert "partial.txt" in done["diff"] and len(done["delivery"]["rounds"]) == 1
    sql("UPDATE rate_windows SET reset_at=1 WHERE login='local'")
    print("✓ Seven review rounds and six repairs counted every turn's tokens, a restarted review once", flush=True)
    print("✓ A restart at a review check-in or a usage-limit pause changed nothing; go and the reset continued", flush=True)

    # 5. Update when idle goes ahead between two steps: the next step waits
    # for the update, the server restarts into it, and the work continues.
    hold("up")
    updated = build("Fix the totals HOLD:up")
    started("up", 1)
    assert request("server-update")["idle"] is False
    folder = h.state / "update"
    folder.mkdir(exist_ok=True)
    updater = subprocess.Popen(["sh", "-c", "sleep 600; true", "scripts/update"])
    try:
        (folder / "status.json").write_text(json.dumps({"state": "waiting", "pid": updater.pid}))
        release("up")
        row = h.await_input(updated, lambda r: r["progress"] == "Waiting for the server update", timeout=30)
        assert row["status"] == "running" and row["delivery"]["stage"] == "checking"
        assert sql(f"SELECT held FROM runs WHERE parent_run='{updated['id']}' AND status='queued'") == "Waiting for the server update"
        until(lambda: request("server-update")["idle"] is True, "never idle between steps")
        # The updater restarts the server into the new version.
        h.stop()
        (folder / "status.json").unlink()
    finally:
        updater.kill()
        updater.wait()
    h.launch()
    done = wait(updated, "verified", timeout=90)
    assert usage(done) == "lead,review" and len(done["delivery"]["rounds"]) == 1
    assert steps(done) == "develop:complete:0,check:complete:0,review:complete:0", steps(done)
    print("✓ Update when idle went ahead between two steps of running work, which continued after the restart",
          flush=True)

    # 6. A Small team (two DEV seats, one REV seat) with two pieces of work:
    # both develop steps run together, the two reviews never at once.
    hold("da")
    hold("db")
    pair = [build("Fix the totals HOLD:da REV_SLOW"), build("Fix the totals HOLD:db REV_SLOW")]
    started("da", 1)
    started("db", 1)
    running = sql(f"""SELECT string_agg(s.seat||s.lane,',' ORDER BY s.lane) FROM runs s
                      WHERE s.parent_run IN ('{pair[0]['id']}','{pair[1]['id']}') AND s.status='running'""")
    assert running == "DEV1,DEV2", running
    release("da")
    release("db")
    most, waited = 0, False

    def over():
        nonlocal most, waited
        reviews = sql(f"""SELECT count(*) FILTER (WHERE s.status='running'),
                                 count(*) FILTER (WHERE s.status='queued' AND s.held='Waiting for a REV seat')
                          FROM runs s JOIN runs e ON e.id=s.parent_run JOIN conversations c ON c.id=e.conversation_id
                          WHERE c.project_id='{pid}' AND s.step='review'""").split("|")
        most = max(most, int(reviews[0]))
        waited = waited or int(reviews[1]) > 0
        return all(current(t)["status"] not in ("queued", "running") for t in pair)

    until(over, "the two sprints", timeout=90)
    assert most == 1 and waited, (most, waited)
    for t in pair:
        assert wait(t, "verified")["delivery"]["rounds"][0]["verdict"] == "approved"
    print("✓ Two develop steps ran together on DEV 1 and DEV 2; the two reviews took the one REV seat in turn",
          flush=True)

    # 7. Cancelling the work stops its running step and queues nothing more.
    hold("cx")
    cancelled = build("Fix the totals HOLD:cx")
    started("cx", 1)
    request(f"runs/{cancelled['id']}/cancel", {})
    wait(cancelled, "cancelled")
    until(lambda: not alive("cx"), "the cancelled step kept running")
    time.sleep(2)
    assert open_steps(cancelled) == "0" and steps(cancelled) == "develop:cancelled:0", steps(cancelled)
    release("cx")
    print("✓ Cancelling the work stopped its running step and queued nothing more", flush=True)

    # Stopped host steps keep the same work reference and candidate on retry.
    sql("""CREATE FUNCTION example_step_failure() RETURNS trigger LANGUAGE plpgsql AS
           $$ BEGIN RAISE EXCEPTION 'example saved evidence failed'; END $$;
           CREATE TRIGGER example_step_failure BEFORE UPDATE ON runs FOR EACH ROW
           WHEN (NEW.progress='Recording dev evidence') EXECUTE FUNCTION example_step_failure()""")
    failed = wait(build("Fix the example totals"), "blocked", timeout=60)
    cancelled = wait(build("Fix other example totals"), "blocked", timeout=60)
    h.cli("cancel", cancelled["id"])
    wait(cancelled, "cancelled")
    sql("DROP TRIGGER example_step_failure ON runs; DROP FUNCTION example_step_failure()")
    h.cli("resume", failed["id"])
    done = wait(failed, "verified", timeout=60)
    assert done["worktree"] == failed["worktree"] and done["id"] == failed["id"]
    assert usage(done) == "lead,review" and "calculator.py" in done["diff"]

    # One open DEV seat must not make one sprint's completion depend on
    # another sprint releasing that seat.
    sql(f"UPDATE project_seats SET state='closed' WHERE project_id='{pid}' AND role='DEV' AND lane=2")
    try:
        waiting = request(runs, {"kind": "sprint", "prompt": "Example totals HOLD:example-seat",
                                 "planner": None, "selection": codex, "reviewer": claude})
        started("example-seat", where=codex_holds)
        example = request(runs, {"kind": "sprint", "prompt": "Example independent totals",
                                 "planner": None, "selection": codex, "reviewer": claude})
        wait(example, "verified", timeout=60)
        assert current(waiting)["status"] == "running"
        release("example-seat")
        wait(waiting, "verified", timeout=60)
    finally:
        sql(f"UPDATE project_seats SET state='open' WHERE project_id='{pid}' AND role='DEV' AND lane=2")

    # An idle model reports the wait and keeps its turn when asked.
    patience = h.state.parent / "example-stall-wait"
    patience.write_text("6")
    waiting = build("Fix the example totals HOLD:example-idle")
    started("example-idle", where=codex_holds)
    card = until(lambda: next((row for row in request("check-in").get("standstills", [])
                                if row["kind"] == "chat_stall"), None),
                 "example model stall in Check in", timeout=20)
    assert card["buttons"]["go"] == "Keep waiting"
    request(f"standstills/{card['id']}/answer", {"choice": "go"})
    time.sleep(7)
    assert current(waiting)["status"] == "running" and alive("example-idle")
    assert not any(row["kind"] == "chat_stall" for row in request("check-in").get("standstills", []))
    sql(f"UPDATE standstills SET answered_at=now()-interval '31 minutes' WHERE id='{card['id']}'")
    next_card = until(lambda: next((row for row in request("check-in").get("standstills", [])
                                     if row["kind"] == "chat_stall"), None),
                      "the quiet turn after the extra wait", timeout=20)
    assert next_card["id"] != card["id"] and next_card["buttons"]["go"] == "Keep waiting"
    h.stop()
    patience.unlink()
    h.launch()
    started("example-idle", n=2, where=codex_holds)
    request(f"standstills/{next_card['id']}/answer", {"choice": "stop"}, status=409)
    release("example-idle")
    wait(waiting, "verified", timeout=60)

    patience.write_text("3")
    quiet = sprint("Fix example totals HOLD:example-quiet-sprint", planner=None, max_units=1)
    started("example-quiet-sprint", where=codex_holds)
    def quiet_card(kind):
        return next((row for row in request("check-in").get("standstills", [])
                     if row["kind"] == kind and row["href"].endswith(quiet["id"])), None)
    stop = until(lambda: quiet_card("chat_stall"), "the quiet sprint step", timeout=20)
    request(f"standstills/{stop['id']}/answer", {"choice": "stop"})
    blocked = wait(quiet, "blocked")
    assert not blocked["cancel_requested"] and steps(quiet) == "develop:cancelled:0"
    retry = until(lambda: quiet_card("host_failure"), "the stopped sprint step", timeout=20)
    assert retry["buttons"]["go"] == "Try again"
    patience.unlink()
    release("example-quiet-sprint")
    request(f"standstills/{retry['id']}/answer", {"choice": "go"})
    wait(quiet, "verified", timeout=60)

    # 8. A record from before steps (no child runs, no work items) opens as before.
    legacy = current(work)
    sql(f"DELETE FROM runs WHERE parent_run='{work['id']}'; DELETE FROM work_items WHERE run_id='{work['id']}'")
    reread = current(work)
    for key in ("status", "delivery", "diff", "answer", "timing", "progress"):
        assert reread[key] == legacy[key], key
    assert [s["state"] for s in reread["timing"]["steps"]] and request(f"runs/{work['id']}/patch", raw=True)[1]
    shots(work, "legacy")
    print("✓ A record without step runs still opens with its timeline", flush=True)

    # 9. Work running as one turn when the older version stopped has no step
    # to resume: it ends as an interrupted turn always did.
    h.stop()
    sql(f"""DELETE FROM runs WHERE parent_run='{cancelled['id']}';
            DELETE FROM work_items WHERE run_id='{cancelled['id']}';
            UPDATE runs SET status='running',cancel_requested=false,finished_at=NULL,interrupted=false,
              progress='Working on your request' WHERE id='{cancelled['id']}'""")
    h.launch()
    old = wait(cancelled, "blocked")
    assert "host stopped" in old["progress"], old["progress"]
    assert sql(f"SELECT interrupted FROM runs WHERE id='{cancelled['id']}'") == "t"
    time.sleep(2)
    assert steps(cancelled) == "" and current(cancelled)["status"] == "blocked"
    print("✓ Work running as one turn before this version ends interrupted after a restart, as before", flush=True)
