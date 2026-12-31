"""A usage limit pauses reviewed work instead of failing it, and the model of a
running sprint can be switched by the operator or, on their word, by PLN."""
import subprocess
import time
from pathlib import Path


def exercise(h, project):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs = url + "/runs"
    request(url, {**project, "mode": "small"})
    codex = {"provider": "codex", "workload": "big", "model": "standard"}
    claude = {"provider": "claude", "workload": "medium", "model": "sonnet", "effort": "high"}
    lists = request("models/available")
    codex_model = lists["codex"]["models"][0]["id"]
    claude_ids = [m["id"] for m in lists["claude"]["models"]]
    assert "sonnet" in claude_ids and "haiku" in claude_ids, claude_ids

    def launch(prompt, selection=claude, reviewer=codex, **extra):
        return request(runs, {"kind": "sprint", "prompt": prompt, "selection": selection,
                              "reviewer": reviewer, **extra})

    def current(row):
        return next(r for r in request("state?conversation=" + row["conversation_id"])["runs"] if r["id"] == row["id"])

    def answer(row, body, status=200):
        return request(f"runs/{row['id']}/limit", body, status=status)

    def route(row, body, status=200):
        return request(f"runs/{row['id']}/route", body, status=status)

    def reset_windows():
        sql("UPDATE rate_windows SET reset_at=1 WHERE login='local'")

    def paused(row, seat, provider, timeout=90):
        row = wait(row, "blocked", timeout=timeout)
        d = row["delivery"]
        assert d["stage"] == "limited" and d["paused"]["seat"] == seat and d["paused"]["provider"] == provider, d
        assert row["question"] == row["progress"] and "\n" not in row["question"], row
        # Waiting on the operator, not a failure: no step stopped.
        states = [s["state"] for s in row["timing"]["steps"]]
        assert "stopped" not in states and "paused" in states, states
        item = next(i for i in request("check-in")["questions"] if i["id"] == row["id"])
        assert item["question"] == row["question"] and item["limit"]["seat"] == seat
        assert not item.get("live_question_id") and not item.get("expires_ms")
        return row

    def woken(row, timeout=30):
        """The worker resumes a paused step on its own within a few seconds."""
        until = time.monotonic() + timeout
        while current(row)["status"] == "blocked":
            assert time.monotonic() < until, "still paused"
            time.sleep(.5)
        return wait(row, "verified", timeout=120)

    def number(row):
        return int(sql(f"SELECT number FROM work_labels WHERE run_id='{row['id']}'"))

    # 1. DEV meets Codex's limit mid-turn: the preset's fallback continues the
    # same step in the same checkout, and the record says why.
    request(url + "/presets", {"role": "DEV", **codex,
            "fallback": {"provider": "claude", "model": "sonnet", "allow_unknown": True}})
    fell = wait(launch("Fix addition. LIMIT_DEV_CODEX_MID LIMIT_MARKED", selection={"workload": "big"}, reviewer=claude),
                "verified", timeout=120)
    d = fell["delivery"]
    assert len(d["rounds"]) == 1 and d["rounds"][0]["verdict"] == "approved", d
    assert d["rounds"][0]["developer"]["provider"] == "claude", d["rounds"][0]
    assert d["rounds"][0]["dev_route_reason"] == "fallback after limit", d["rounds"][0]
    assert d["limits"][0]["provider"] == "codex" and d["limits"][0]["reset_at"] > time.time()
    assert "partial.txt" in fell["diff"] and "continued on claude" in fell["diff"]
    assert fell["provider"] == "claude" and not fell.get("question")
    # What DEV marked before the limit moved with it, once.
    assert sql(f"""SELECT count(*),min(provider),min(marks#>>'{{work,mark,tested,0,name}}'),min(liberties->0->>'what')
        FROM runs WHERE parent_run='{fell['id']}' AND liberties<>'[]'""") == "1|claude|early.py|Kept a partial file"
    assert not any(i["id"] == fell["id"] for i in request("check-in")["questions"])
    request(url + "/presets", {"role": "DEV", "provider": "codex", "workload": "big"})
    reset_windows()
    print("✓ A limit mid-step moves DEV to the fallback in the same checkout, edits kept, recorded as fallback after limit",
          flush=True)

    # 2. No fallback: the step pauses with no model turn held, survives a
    # restart, and resumes by itself once the reset passes.
    row = paused(launch("Fix addition. LIMIT_DEV_CLAUDE_MID"), "DEV", "claude")
    question = row["question"]
    assert question.startswith("DEV paused: Claude Code usage limit until "), question
    assert question.endswith(" UTC. Continue with another model, or wait and it resumes by itself."), question
    assert row["delivery"]["paused"]["reset_at"] > time.time() + 3000
    assert not row["delivery"]["rounds"]
    subprocess.run(["node", "tests/limits.mjs", str(h.port), pid, row["id"], fell["id"]], check=True)
    answer(row, {"choice": "go"}, status=400)
    answer(row, {"choice": "wait"})
    assert current(row)["delivery"]["paused"]["choice"] == "wait"
    sql(f"UPDATE runs SET finished_at=finished_at-interval '1 hour' WHERE id='{row['id']}'")
    h.stop()
    h.launch()
    time.sleep(6)
    later = current(row)
    assert later["status"] == "blocked" and later["question"] == question
    assert sql(f"SELECT count(*) FROM run_questions WHERE run_id='{row['id']}'") == "0"
    sql(f"""UPDATE runs SET delivery=jsonb_set(jsonb_set(delivery,'{{paused,reset_at}}',
            to_jsonb(extract(epoch FROM now())::bigint-1)),'{{limits,0,reset_at}}',
            to_jsonb(extract(epoch FROM now())::bigint-1)),resume_at=now() WHERE id='{row['id']}'""")
    resumed = woken(row)
    d = resumed["delivery"]
    assert len(d["rounds"]) == 1 and d["rounds"][0]["developer"]["provider"] == "claude"
    assert not d["rounds"][0].get("dev_route_reason") and not resumed.get("question")
    assert "partial.txt" in resumed["diff"] and "continued on claude" in resumed["diff"]
    reset_windows()
    print("✓ With no fallback the step pauses as needs-you, outlasts a restart and resumes by itself after the reset",
          flush=True)

    # 3. A limit at the start of a turn with no reset time: it tries again by
    # itself, and the operator's pick from the live list resumes it at once.
    row = paused(launch("Fix addition. LIMIT_DEV_CLAUDE_START LIMIT_RESET_UNKNOWN"), "DEV", "claude")
    assert row["question"].startswith("DEV paused: Claude Code hit its usage limit and did not say when it resets. "
                                      "It tries again by itself at "), row["question"]
    assert row["question"].endswith(" UTC, or continue with another model."), row["question"]
    assert 600 < row["resume_ms"] / 1000 - time.time() <= 900, row["resume_ms"]
    assert "reset_at" not in row["delivery"]["paused"]
    answer(row, {"choice": "wait"})
    error = answer(row, {"choice": "continue", "pick": {"provider": "codex", "model": "not-listed"}}, status=400)
    assert error["error"] == "That model is not in the current list. Refresh the list and pick again.", error
    answer(row, {"choice": "continue", "pick": {"provider": "opencode", "model": "x"}}, status=400)
    assert [m["id"] for m in h.cli("models")["codex"]["models"]][0] == codex_model
    assert h.cli("limit", row["id"], "continue", "--provider", "codex", "--model", codex_model,
                 "--effort", "high") == {"ok": True}
    answer(row, {"choice": "continue", "pick": {"provider": "codex", "model": codex_model}}, status=409)
    switched = wait(row, "verified", timeout=120)
    r = switched["delivery"]["rounds"][0]
    assert r["developer"] == {"provider": "codex", "model": codex_model, "effort": "high"}, r
    assert r["dev_route_reason"] == "switched by you" and "continued on codex" in switched["diff"]
    reset_windows()
    print("✓ With an unknown reset the step tries again by itself; a model picked from the list resumes it at once", flush=True)

    # Trying again: still at the limit it waits longer, then it gets through.
    # Questions asked in the sprint's own chat meanwhile do not end the wait.
    row = paused(launch("Fix addition. LIMIT_DEV_CLAUDE_START LIMIT_RESET_UNKNOWN"), "DEV", "claude")
    said = wait(request(runs, {"kind": "ask", "prompt": "How is it going?", "selection": claude,
                               "conversation_id": row["conversation_id"]}), "complete", timeout=60)
    assert said["conversation_id"] == row["conversation_id"] and current(row)["status"] == "blocked"
    sql(f"UPDATE runs SET resume_at=now() WHERE id='{row['id']}'")
    woken(row)
    assert len(request("state?conversation=" + row["conversation_id"])["runs"]) == 2
    reset_windows()
    print("✓ A question in the sprint's own chat does not cancel its recovery", flush=True)

    # 4. REV meets a limit mid-review: the round it was reviewing stays the
    # same round when another model takes it.
    row = paused(launch("Fix addition. LIMIT_REV_CODEX_MID"), "REV", "codex")
    assert row["question"].startswith("REV paused: Codex usage limit until "), row["question"]
    assert len(row["delivery"]["rounds"]) == 1 and not row["delivery"]["rounds"][0].get("verdict")
    answer(row, {"choice": "continue", "pick": {"provider": "claude", "model": "sonnet", "effort": "medium"}})
    done = wait(row, "verified", timeout=120)
    rounds = done["delivery"]["rounds"]
    assert len(rounds) == 1 and rounds[0]["verdict"] == "approved", rounds
    assert rounds[0]["reviewer"]["model"] == "sonnet" and rounds[0]["route_reason"] == "switched by you"
    assert not done["delivery"].get("escalations")
    # A verdict marked before the limit counts: nobody reviews it again.
    row = paused(launch("Fix addition. LIMIT_REV_CODEX_MID LIMIT_MARKED"), "REV", "codex")
    answer(row, {"choice": "continue", "pick": {"provider": "claude", "model": "sonnet", "effort": "medium"}})
    done = wait(row, "verified", timeout=120)
    only, = done["delivery"]["rounds"]
    assert only["verdict"] == "approved" and only["evidence"] == "REV marked this without a message.", only
    assert done["git_handoff"] and only["reviewer"]["provider"] == "codex" and not only.get("route_reason"), only
    assert sql(f"SELECT string_agg(route->>'provider',',') FROM model_usage WHERE run_id='{row['id']}' AND step='review'") == "codex"
    # The same at the start of Codex's turn.
    start = paused(launch("Fix addition. LIMIT_REV_CODEX_START"), "REV", "codex")
    answer(start, {"choice": "continue", "pick": {"provider": "claude", "model": "haiku", "effort": "low"}})
    assert len(wait(start, "verified", timeout=120)["delivery"]["rounds"]) == 1
    reset_windows()
    print("✓ A limit during review, mid-turn or at its start, never adds a review round", flush=True)

    # 5. The operator switches REV while DEV works: the next review runs on it.
    row = launch("hold for steering. Fix addition.")
    route(row, {"role": "OPS", "provider": "claude", "model": "haiku"}, status=400)
    route(row, {"role": "REV", "unit": 1, "provider": "claude", "model": "haiku"}, status=400)
    route(row, {"role": "REV", "provider": "claude", "model": "not-listed"}, status=400)
    route(row, {"role": "PLN", "provider": "claude", "model": "haiku"}, status=400)
    # The CLI says the same as the API.
    assert h.cli("route", row["id"], "--role", "REV", "--provider", "claude", "--model", "haiku",
                 "--effort", "low") == {"ok": True, "stopping": False}
    done = wait(row, "verified", timeout=120)
    r = done["delivery"]["rounds"][0]
    assert r["reviewer"] == {"provider": "claude", "model": "haiku", "effort": "low"} and r["route_reason"] == "switched by you"
    route(done, {"role": "REV", "provider": "claude", "model": "haiku"}, status=409)
    def switching(steering=False):
        """A running step that has already written a file."""
        def written():
            return set((h.state / "worktrees").glob("*/partial.txt"))
        before = written()
        row = launch("Fix addition. SWITCH_HOLD" + (" hold for steering" if steering else ""))
        h.await_input(row, lambda item: item["status"] == "running" and item["delivery"]["stage"] == "development")
        end = time.monotonic() + 25
        while not written() - before:
            assert time.monotonic() < end, "the step wrote nothing"
            time.sleep(.1)
        return row

    # Stop the running step and continue it on the pick, in the same checkout.
    row = switching(steering=True)
    assert route(row, {"role": "DEV", "provider": "codex", "model": codex_model, "now": True}) == \
        {"ok": True, "stopping": True}
    live = h.await_input(row, lambda r: r["provider"] == "codex" and r["input_open"])
    assert live["delivery"]["stage"] == "development"
    message = "Use cents and finish now"
    steer = {**h.update(message), "stage": "development", "round": 1}
    request(f"runs/{row['id']}/steer", steer)
    done = wait(row, "verified", timeout=120)
    r = done["delivery"]["rounds"][0]
    assert r["developer"]["provider"] == "codex" and r["dev_route_reason"] == "switched by you", r
    assert "partial.txt" in done["diff"] and not done["delivery"].get("paused")
    assert message in done["answer"] and done["inputs"][0]["status"] == "accepted"
    assert request(f"runs/{row['id']}/steer", steer)["status"] == "accepted"
    # OpenCode, from the vault's list, takes over a running Claude Code step.
    row = switching()
    opencode_model = request("models/available")["opencode"]["models"][0]
    error = route(row, {"role": "REV", "provider": "opencode", "model": "demo/not-listed"}, status=400)["error"]
    assert "not in the current list" in error, error
    route(row, {"role": "DEV", "provider": "opencode", "model": "demo/unlisted", "now": True}, status=400)
    assert h.cli("route", row["id"], "--role", "DEV", "--provider", "opencode", "--model", opencode_model,
                 "--now") == {"ok": True, "stopping": True}
    done = wait(row, "verified", timeout=120)
    r = done["delivery"]["rounds"][0]
    assert (r["developer"]["provider"], r["developer"]["model"]) == ("opencode", opencode_model), r
    assert r["dev_route_reason"] == "switched by you" and "partial.txt" in done["diff"], r
    print("✓ The operator's pick applies from the seat's next step, or stops the running one to continue on it, "
          "OpenCode included", flush=True)

    # 6. PLN sets a seat on the operator's word, from the live list, while a
    # sprint waits or runs. The operator's own pick still comes first, then
    # PLN's, then the preset.
    def plan(text):
        return wait(request(runs, {"kind": "ask", "role": "PLN", "prompt": text, "selection": claude}),
                    "complete", timeout=60)

    def reset_now(row):
        sql(f"""UPDATE runs SET delivery=jsonb_set(jsonb_set(delivery,'{{paused,reset_at}}',
                to_jsonb(extract(epoch FROM now())::bigint-1)),'{{limits,0,reset_at}}',
                to_jsonb(extract(epoch FROM now())::bigint-1)),resume_at=now() WHERE id='{row['id']}'""")

    first = paused(launch("Fix addition. LIMIT_REV_CODEX_MID"), "REV", "codex")
    n = number(first)
    # A pick for the seat that waits continues it, without a separate answer.
    route(first, {"role": "REV", "provider": "claude", "model": "haiku", "effort": "low"})
    by_you = woken(first)["delivery"]["rounds"]
    assert len(by_you) == 1 and by_you[0]["reviewer"]["model"] == "haiku", by_you
    assert by_you[0]["route_reason"] == "switched by you"
    reset_windows()

    second = paused(launch("Fix addition. LIMIT_REV_CODEX_MID"), "REV", "codex")
    m = number(second)
    refused = {
        f"ROUTE_DIRECTIVE sprint={m} role=REV provider=claude model=not-listed":
            "Nothing changed. That model is not in the current list. Refresh the list and pick again.",
        "ROUTE_DIRECTIVE sprint=999 role=REV provider=claude model=sonnet":
            "Nothing changed. #999 is not active work of yours in this project with a seat to set.",
        f"ROUTE_DIRECTIVE sprint={m} role=OPS provider=claude model=sonnet":
            "Nothing changed. Pick PLN, DEV or REV, and a unit only for DEV.",
        f"ROUTE_DIRECTIVE sprint={m} role=REV provider=opencode model=demo/not-listed":
            "Nothing changed. That model is not in the current list. Refresh the list and pick again.",
    }
    for text, expected in refused.items():
        assert plan(text)["answer"] == expected, text
    assert sql(f"SELECT count(*) FROM route_overrides WHERE run_id='{second['id']}'") == "0"
    # Another seat's model changes later; the paused seat's goes on at once.
    plan(f"ROUTE_DIRECTIVE sprint={m} role=DEV provider=claude model=sonnet effort=medium")
    time.sleep(6)
    assert current(second)["status"] == "blocked"
    (Path(h.env["CLAUDE_CONFIG_DIR"]) / "posture.log").touch()
    said = plan(f"ROUTE_DIRECTIVE sprint={m} role=REV provider=claude model=sonnet effort=medium")
    assert said["answer"] == (f"REV of Sprint #{m} runs on Claude Code · sonnet · medium and goes on now. "
                              "Your own picks still come first.\n\nDone."), said["answer"]
    told = (Path(h.env["CLAUDE_CONFIG_DIR"]) / "posture.log").read_text()
    assert "waits on a usage limit" in told and r'\"paused_at_limit\":[{\"provider\":\"codex\",\"seat\":\"REV\"' in told, told[-3000:]
    by_planner = woken(second)["delivery"]["rounds"]
    assert len(by_planner) == 1 and by_planner[0]["reviewer"]["provider"] == "claude", by_planner
    assert by_planner[0]["reviewer"]["model"] == "sonnet" and by_planner[0]["route_reason"] == "switched by planner"
    planner_run = sql(f"SELECT set_by_run FROM route_overrides WHERE run_id='{second['id']}' AND role='REV'")
    assert sql(f"SELECT c.role FROM runs r JOIN conversations c ON c.id=r.conversation_id "
               f"WHERE r.id='{planner_run}'") == "PLN"
    # The preset, with no pick: REV stayed on Codex in the sprints above.
    assert resumed["delivery"]["rounds"][0]["reviewer"]["provider"] == "codex"
    assert not resumed["delivery"]["rounds"][0].get("route_reason")
    # With no active sprint nothing is offered, so nothing can be set.
    quiet = plan(f"ROUTE_DIRECTIVE sprint={n} role=REV provider=claude model=sonnet")
    assert "This turn has no sc sprint." in quiet["answer"], quiet["answer"]
    assert sql("SELECT count(*) FROM route_overrides WHERE set_by='planner'") == "2"
    reset_windows()
    print("✓ PLN sets a seat only from the live list for an active sprint of this project in the operator's turn; "
          "operator over planner over preset", flush=True)

    # PLN's chat turn runs beside a running sprint step (src/scheduler.rs) and
    # sets REV for that sprint's next step.
    busy = launch("Fix addition. SWITCH_HOLD")
    h.await_input(busy, lambda item: item["status"] == "running" and item["delivery"]["stage"] == "development")
    k = number(busy)
    said = plan(f"ROUTE_DIRECTIVE sprint={k} role=REV provider=claude model=sonnet effort=medium")
    assert said["answer"] == (f"REV of Sprint #{k} runs on Claude Code · sonnet · medium from its next step. "
                              "Your own picks still come first.\n\nDone."), said["answer"]
    route(busy, {"role": "REV", "provider": "claude", "model": "haiku", "effort": "low"})
    row = current(busy)
    assert row["status"] == "running" and row["delivery"]["stage"] == "development", row["delivery"]["stage"]
    beside = wait(busy, "verified", timeout=120)["delivery"]["rounds"][0]
    assert beside["reviewer"]["model"] == "haiku" and beside["route_reason"] == "switched by you", beside
    reset_windows()
    print("✓ PLN's turn ran while the sprint's DEV step ran and set its REV from the next step", flush=True)

    # 7. An Ask or unreviewed Build pauses in one line and keeps its work
    # (tests/resume.py takes it from there).
    for kind in ("ask", "build"):
        turn = wait(request(runs, {"kind": kind, "prompt": "LIMIT_TURN Fix addition.", "selection": claude}),
                    "blocked", timeout=60)
        line = turn["progress"]
        assert line.startswith("Paused: Claude Code usage limit until ") and line.endswith(
            " UTC. It goes on by itself then, or now on another model."), line
        assert turn["limited"]["provider"] == "claude" and turn["limited"]["reset_at"] > time.time()
        assert not turn.get("question") and not turn["delivery"]
        if kind == "build":
            # The edit stays in the conversation's checkout for the next turn.
            assert (Path(turn["worktree"]) / "partial.txt").read_text() == "before the limit\n"
    reset_windows()
    print("✓ An Ask or unreviewed Build at a usage limit pauses in one line with the reset and keeps its work",
          flush=True)
