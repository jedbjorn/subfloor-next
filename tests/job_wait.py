"""DEV ends its turn while a job runs, from integration.py --job-wait: the app
watches the job and goes on with the step when there is something to say
(Decision #159). A job that shows nothing for three seconds stands still here."""
import json
from pathlib import Path
import time

DEV = {"provider": "codex", "workload": "big", "model": "standard"}
REV = {"provider": "claude", "workload": "medium", "model": "sonnet", "effort": "high"}


def exercise(h, project):
    api, sql, pid = h.request, h.sql, project["id"]
    api("projects/" + pid, {**project, "mode": "small"})
    log = Path(h.env["CODEX_HOME"]) / "job-wait.jsonl"

    def launch(prompt, kind="build", **extra):
        log.unlink(missing_ok=True)
        return api(f"projects/{pid}/runs", {"kind": kind, "prompt": "Fix the arithmetic. " + prompt,
                                            "selection": DEV, "reviewer": REV, **extra})

    def turns():
        return [json.loads(line) for line in log.read_text().splitlines()]

    def until(check, what, timeout=30):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if found := check():
                return found
            time.sleep(.05)
        raise AssertionError((what, sql("SELECT kind,step,status,job_wake,progress FROM runs ORDER BY created_at DESC LIMIT 6")))

    def jobs(run):
        rows = sql(f"SELECT id,state,restarts,coalesce(trouble,'') FROM background_jobs WHERE source_run='{run['id']}' ORDER BY id")
        return [row.split("|") for row in rows.splitlines()]

    def parked(run):
        until(lambda: sql(f"SELECT count(*) FROM runs WHERE parent_run='{run['id']}' AND status='queued' AND job_wake='pending'") == "1",
              "the step does not wait")

    def usage(run):
        return sql(f"SELECT string_agg(step,',' ORDER BY recorded_at) FROM model_usage WHERE run_id='{run['id']}'")

    # 1. The step waits without a seat and goes on in its own session.
    run = launch("JOB_WAIT:passes")
    parked(run)
    until(lambda: sql("SELECT count(*) FROM seat_work") == "0", "a seat is held")
    until(lambda: h.await_input(run, lambda r: True)["progress"] == "Waiting for background jobs", "the chat does not say why")
    assert jobs(run)[0][1] == "running", jobs(run)
    done = h.wait_for(run, "verified")
    turn, = turns()
    assert turn["resumed"] and '"Talks" passed' in turn["prompt"] and "all good" in turn["prompt"], turn
    assert "Current operator request" not in turn["prompt"] and len(turn["prompt"]) < 2000, turn
    assert "The jobs run." in done["answer"] and "Acted on the results." in done["answer"], done["answer"]
    assert usage(done) == "lead,review" and done["delivery"]["stage"] == "approved"
    print("✓ A step waits for its job without a seat and goes on in the same session with the result", flush=True)

    # Its developer took other work meanwhile, and so did the only other one.
    # It goes on with the first that is free, in its own checkout and session.
    run = launch("JOB_WAIT:passes", lane=1)
    parked(run)
    tree = h.await_input(run, lambda r: True)["worktree"]
    asks = [api(f"projects/{pid}/runs", {"kind": "ask", "lane": n, "prompt": "Long running look around", "selection": DEV})
            for n in (1, 2)]
    for ask in asks:
        h.await_input(ask, lambda r: r["input_open"])
    assert sql(f"SELECT status FROM runs WHERE parent_run='{run['id']}'") == "queued", "the job ended too soon"
    until(lambda: h.await_input(run, lambda r: True)["progress"] == "Waiting for a DEV seat", "it does not wait for any developer")
    api(f"runs/{asks[1]['id']}/steer", h.update("finish now"))
    done = h.wait_for(run, "verified")
    turn, = turns()
    assert turn["resumed"] and '"Talks" passed' in turn["prompt"] and done["worktree"] == tree, (turn, done["worktree"])
    lanes = "SELECT string_agg(step||coalesce(lane::text,'-'),',' ORDER BY created_at) FROM runs WHERE parent_run='%s'"
    assert sql(lanes % run["id"]) == "develop2,check-,review1", sql(lanes % run["id"])
    assert sql(f"SELECT lane FROM conversations WHERE id='{run['conversation_id']}'") == "1"
    api(f"runs/{asks[0]['id']}/steer", h.update("finish now"))
    for ask in asks:
        h.wait_for(ask, "complete")
    print("✓ With its developer busy it goes on with another, in the same checkout and session", flush=True)

    # 2. A failure comes back while the other job runs, a large session starts fresh.
    run = launch("JOB_WAIT:fails CONTEXT=150000")
    done = h.wait_for(run, "verified")
    turn, = turns()
    text = turn["prompt"]
    assert not turn["resumed"] and '"Fails" failed with exit code 3' in text and "broken" in text, text
    assert "Still running: #" in text and "calculator.py |" in text and "The jobs run." in text, text
    assert "Fix the arithmetic." in text and ".subfloor-outputs/full/job-" in text, text
    until(lambda: [j[1] for j in jobs(run)] == ["failed", "cancelled"], jobs(run))
    # What the person said to the first turn goes with it.
    run = launch("JOB_WAIT:passes CONTEXT=150000 hold for steering")
    h.await_input(run, lambda r: r["input_open"])
    api(f"runs/{run['id']}/steer", h.update("Keep the name add and finish now"))
    h.wait_for(run, "verified")
    turn, = turns()
    assert not turn["resumed"] and "Keep the name add and finish now" in turn["prompt"], turn
    print("✓ A failure comes back at once, and a large session makes way for a fresh one with a brief", flush=True)

    # 3. A failing suite and a job that stands still: told, never stopped.
    for name, words in (("suites", "a part of it failed"), ("hangs", "uses no processor")):
        run = launch("JOB_WAIT:" + name)
        h.wait_for(run, "verified")
        turn, = turns()
        assert turn["resumed"] and "still runs" in turn["prompt"] and words in turn["prompt"], turn
        until(lambda: jobs(run)[0][1] == "cancelled", jobs(run))
    run = launch("JOB_WAIT:works")
    parked(run)
    until(lambda: jobs(run)[0][3] or jobs(run)[0][1] != "running", "the quiet job did not end")
    h.wait_for(run, "verified")
    turn, = turns()
    assert '"Works quietly" passed' in turn["prompt"] and "counted" in turn["prompt"], turn
    print("✓ A failed suite and a stall come back while the job runs; a quiet command at work is no stall", flush=True)

    # 4. The wait outlasts the server, and ends with a cancelled job.
    run = launch("JOB_WAIT:passes")
    parked(run)
    until(lambda: jobs(run)[0][1] == "running", "the job did not start")
    h.stop()
    h.launch()
    h.wait_for(run, "verified")
    turn, = turns()
    assert '"Talks" passed' in turn["prompt"] and "server restarted" not in turn["prompt"], turn
    assert jobs(run)[0][1:3] == ["succeeded", "1"], jobs(run)
    run = launch("JOB_WAIT:passes")
    parked(run)
    api(f"jobs/{jobs(run)[0][0]}/kill", {})
    h.wait_for(run, "verified")
    turn, = turns()
    assert '"Talks" was cancelled before it ended' in turn["prompt"], turn
    run = launch("JOB_WAIT:hangs")
    parked(run)
    api(f"runs/{run['id']}/cancel", {})
    h.wait_for(run, "cancelled")
    until(lambda: jobs(run)[0][1] == "cancelled", jobs(run))
    assert sql(f"SELECT count(*) FROM runs WHERE parent_run='{run['id']}' AND job_wake='pending'") == "0"
    until(lambda: sql(f"SELECT chat_in_use('{run['conversation_id']}')") == "f", "the chat stays in use")
    print("✓ A restart keeps the wait, a cancelled job ends it, and cancelling the work ends both", flush=True)

    # 5. Repairs wait the same way, and leave a large session behind too.
    run = launch("REV_REPAIR JOB_REPAIR JOB_WAIT:passes")
    done = h.wait_for(run, "verified")
    turn, = turns()
    assert turn["resumed"] and usage(done) == "lead,review,repair,repair,recheck", (turn, usage(done))
    assert "test_add.py" in done["diff"]
    sessions = "SELECT count(DISTINCT session_id) FROM runs WHERE parent_run='%s' AND step IN ('develop','repair')"
    assert sql(sessions % run["id"]) == "1"
    run = launch("REV_REPAIR CONTEXT=150000")
    h.wait_for(run, "verified")
    assert sql(sessions % run["id"]) == "2"
    print("✓ A repair waits for its job; after a large session it starts fresh", flush=True)

    # 6. So does each unit of a sprint, in runs of their own and, in work from
    # before the sprint branch, one after the other in one session. There only
    # the first unit's prompt has the request, and with it the job.
    for earlier in (False, True):
        if earlier:
            h.earlier_flow()
        run = launch("UNITS_PAIR JOB_WAIT:passes", kind="sprint", planner=DEV, max_units=4)
        if earlier:
            h.earlier_flow(False)
        done = h.wait_for(run, "verified", timeout=120)
        count = 1 if earlier else 2
        assert len(turns()) == count and all(t["resumed"] for t in turns()), (earlier, turns())
        assert done["answer"].count("Acted on the results.") == count, (earlier, done["answer"])
        if earlier:
            assert usage(done) == "plan,unit1,unit1,unit2,review,conclusion", usage(done)
            assert sql(f"SELECT count(DISTINCT session_id) FROM runs WHERE parent_run='{run['id']}' AND step='unit'") == "1"
    print("✓ Every unit of a sprint waits for its own job", flush=True)

    # 7. In an ordinary chat a job that ended before the answer brings its
    # result too, unless the agent saw its end itself.
    for name, follows in (("ASK_JOB_UNSEEN", True), ("ASK_JOB_LIST", False)):
        turn = h.wait_for(api(f"projects/{pid}/runs", {"kind": "ask", "prompt": "Look around " + name, "selection": DEV}), "complete")
        job, = turn["jobs"]
        assert api(f"jobs/{job['id']}")["finished_at"] < turn["finished_at"], turn
        chat = lambda: api("state?conversation=" + turn["conversation_id"])["runs"]
        if follows:
            until(lambda: len(chat()) == 2 and chat()[1]["status"] == "complete", "no follow-up")
            assert chat()[1]["job_parent"] == turn["id"] and "Job said over." in chat()[1]["answer"], chat()
        else:
            assert turn["job_wake"] == "off" and len(chat()) == 1, chat()
    print("✓ A chat gets the result of a job its agent never looked at, and only then", flush=True)

    # 8. Every ended job reaches the chat once: with its next message, or by
    # waking it. A lost or a stopped one, or a newer message, keeps none back.
    def ask(prompt, chat=None):
        return h.wait_for(api(f"projects/{pid}/runs", {"kind": "ask", "prompt": prompt, "selection": DEV,
                                                       **({"conversation_id": chat} if chat else {})}), "complete")

    def told():
        return [json.loads(line) for line in (log.parent / "told.jsonl").read_text().splitlines()]

    def ended(job):
        until(lambda: api(f"jobs/{job['id']}")["state"] not in ("queued", "running"), "a job did not end")

    first = ask("Look around ASK_JOB_SECONDS 1,8,60")
    chat = first["conversation_id"]
    short, late, stopped = sorted(first["jobs"], key=lambda j: j["id"])
    ended(short)
    sql(f"UPDATE background_jobs SET state='lost',exit_code=NULL WHERE id={short['id']}")
    newer = ask("What else is new?", chat)
    text = told()[-1]
    assert '"Slept 1" was lost' in text and "slept-1" in text and "slept-8" not in text, text
    assert "Still running: " in text and '"Slept 8"' in text, text
    api(f"jobs/{stopped['id']}/kill", {})
    ended(late)
    runs = lambda: api("state?conversation=" + chat)["runs"]
    until(lambda: len(runs()) == 3 and runs()[2]["status"] == "complete", "a newer message kept the result back")
    text = told()[-1]
    assert '"Slept 8" passed' in text and '"Slept 60" was cancelled' in text and "Slept 1\"" not in text, text
    assert runs()[2]["job_parent"] == first["id"] and runs()[1]["id"] == newer["id"], runs()
    # The next jobs of the chat wake it again.
    again = ask("Look around ASK_JOB_SECONDS 1", chat)
    until(lambda: len(runs()) == 5 and runs()[4]["status"] == "complete", "no second follow-up")
    assert runs()[4]["job_parent"] == again["id"] and "Slept 8" not in told()[-1], runs()
    assert sql(f"SELECT count(*) FROM background_jobs j JOIN runs r ON r.id=j.source_run WHERE r.conversation_id='{chat}' AND NOT result_read") == "0"
    print("✓ Lost, stopped and passed jobs reach their chat once, also after a newer message and a second time", flush=True)
