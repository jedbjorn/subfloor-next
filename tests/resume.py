"""Only run via integration.py --resume, on its disposable host and database.
Work outlives the server: it is killed with SIGKILL (and once with its
database) in the middle of things and started again, with no click in between.
Then the same turns at a usage limit, in the order fallback, another model,
by itself. Fixture turns stop at CUT:name (tests/fixture-codex)."""
import json
import os
import signal
import socket
import subprocess
import time
from pathlib import Path

NOTE = "The server restarted during this turn. Look at what is already done, then go on."
STOPPED = "Stopped: the server went down three times in a row during this turn. Send a message to go on."
CODEX = {"provider": "codex", "workload": "question", "model": "first"}
CLAUDE = {"provider": "claude", "workload": "question", "model": "sonnet"}


def exercise(h, project, fresh):
    api, sql = h.request, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs = url + "/runs"
    api(url, {**project, "mode": "large"})
    homes = {"codex": Path(h.env["CODEX_HOME"]), "claude": Path(h.env["CLAUDE_CONFIG_DIR"])}
    holds = {name: home / "holds" for name, home in homes.items()}
    for folder in holds.values():
        folder.mkdir()

    def submit(kind, prompt, selection=CODEX, remote=None, **extra):
        return api(runs, {"kind": kind, "prompt": prompt, "selection": selection, **extra}, remote=remote)

    def row(turn, remote=None):
        found = api("state?conversation=" + turn["conversation_id"], remote=remote)["runs"]
        return next(r for r in found if r["id"] == turn["id"])

    def until(check, what, timeout=40):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            found = check()
            if found:
                return found
            time.sleep(.05)
        raise AssertionError(what() if callable(what) else what)

    def ended(turn, expected, remote=None, timeout=60):
        # A turn that goes on after a pause passes through blocked.
        return until(lambda: (r := row(turn, remote))["status"] == expected and r,
                     lambda: f"not {expected}: " + str({k: row(turn, remote)[k] for k in ("status", "progress", "answer")}),
                     timeout)

    def halfway(turn, remote=None):
        return until(lambda: (r := row(turn, remote))["live_message"].startswith("I’m halfway") and r, "never got halfway")

    def told(provider):
        log = holds[provider] / "turns.jsonl"
        return [json.loads(line) for line in log.read_text().splitlines()] if log.exists() else []

    def crash(database=False):
        h.crash(database)

    def cut(database=False):
        crash(database)
        h.launch()

    # 1. A Build with edits so far goes on in its checkout and native session.
    # Server and database lose power together.
    build = submit("build", "Fix addition. CUT:build")
    before = halfway(build)
    partial = Path(before["worktree"]) / "partial.txt"
    until(lambda: partial.exists(), "no edit yet")
    cut(database=True)
    done = ended(build, "verified")
    assert (Path(done["worktree"]) / "continued.txt").exists() and "before the cut" in done["diff"], done["diff"]
    assert done["resume"] == "restart" and not done.get("resume_ms"), done
    first, second = told("codex")
    assert not first["note"] and second["note"] and second["resumed"], second
    assert NOTE in second["prompt"], second["prompt"]
    assert "Current operator request" not in second["prompt"], second["prompt"]
    assert len(api("state?conversation=" + build["conversation_id"])["runs"]) == 1
    after = ended(submit("build", "Now repeat context", conversation_id=build["conversation_id"]), "verified")
    assert after["context_stats"]["resumed"] and after["resume"] is None, after["context_stats"]
    print("✓ A Build cut off with its edits, server and database killed together, goes on in its own session and checkout", flush=True)

    # 2. Recover the queued update, without repeating a possibly delivered one.
    ask = submit("ask", "Long running CUT:ask", CLAUDE)
    halfway(ask)
    (holds["claude"] / "listen").touch()
    (holds["claude"] / "ask").touch()
    for body in ("hold acknowledgement", "round to cents and finish now"):
        api(f"runs/{ask['id']}/steer", h.update(body))
    until(lambda: "Correction received" in row(ask)["live_message"], "steer not taken")
    assert [i["status"] for i in row(ask)["inputs"]] == ["sending", "pending"]
    cut()
    done = ended(ask, "complete")
    assert done["answer"].endswith("Applied round to cents and finish now"), done["answer"]
    assert [i["status"] for i in done["inputs"]] == ["unconfirmed", "accepted"], done["inputs"]
    assert told("claude")[-1]["resumed"] and NOTE in told("claude")[-1]["prompt"]
    (holds["claude"] / "listen").unlink()
    print("✓ An Ask resumes with its queued message and never repeats an unconfirmed update", flush=True)

    # 3. Before the model said anything there is nothing to go on from.
    early = submit("ask", "repeat context HOLD:early")
    until(lambda: (holds["codex"] / "early.started").exists(), "did not start")
    crash()
    (holds["codex"] / "early").touch()
    h.launch()
    done = ended(early, "complete")
    assert "server restarted" not in done["answer"] and done["answer"].count("HOLD:early") == 1, done["answer"]
    # Without a session to go on in, the turn starts again from the
    # transcript, the note, what was added and its own request.
    lost = submit("build", "Fix it. CUT:lost")
    halfway(lost)
    crash()
    (homes["codex"] / "resume-fault").write_text("gone")
    h.launch()
    ended(lost, "verified")
    (homes["codex"] / "resume-fault").unlink()
    (homes["codex"] / "resume-attempts").unlink()
    again = told("codex")[-1]
    assert again["note"] and not again["resumed"], again["resumed"]
    assert again["prompt"].index("Look at what is already done") < again["prompt"].rindex("Fix it. CUT:lost")
    assert "Your last words before the cut:\nI’m halfway there." in again["prompt"]
    print("✓ A turn cut before its first word starts from its message, and one whose session is gone from the transcript", flush=True)

    # 4. Cancelled stays cancelled, and a removed member's turn ends plainly.
    gone = submit("ask", "CUT:gone")
    (Path(api("connections/profile", {"login": h.USER})["home"]) / "connected").touch()
    theirs = submit("ask", "CUT:theirs", CODEX, remote=h.USER)
    halfway(gone)
    halfway(theirs, h.USER)
    queued = submit("ask", "Fresh question")
    crash()
    sql(f"UPDATE runs SET cancel_requested=true WHERE id='{gone['id']}'")
    sql(f"DELETE FROM members WHERE login='{h.USER}' AND project_id='{pid}'")
    h.launch()
    ended(gone, "cancelled")
    ended(queued, "complete")
    until(lambda: sql(f"SELECT status FROM runs WHERE id='{theirs['id']}'") == "failed", "still going")
    assert sql(f"SELECT progress FROM runs WHERE id='{theirs['id']}'") == "Project access removed"
    print("✓ Cancelled work stays cancelled, queued work starts and a removed member's turn ends", flush=True)

    def reason(turn):
        return sql(f"SELECT session_reason FROM runs WHERE id='{turn['id']}'")

    assert reason(lost) == "session_gone"
    for pick in (CODEX, CLAUDE):
        provider = pick["provider"]
        home = homes[provider]
        first = submit("ask", "Remember the amber invoice.", pick)
        ended(first, "complete")
        cid = first["conversation_id"]
        saved = sql(f"SELECT session_id FROM runs WHERE id='{first['id']}'")
        assert saved and reason(first) == "new"

        def follow(prompt="repeat context", status="complete"):
            turn = submit("ask", prompt, pick, conversation_id=cid)
            return h.wait_for(turn, status)

        # The upgrade records the grant in force; the old session has
        # only an opaque opening digest and no part marks or reason.
        sql(f"""UPDATE runs SET session_parts=NULL,session_reason=NULL,session_scope=md5('old prefix')
                WHERE id='{first['id']}'""")
        adopted = follow()
        assert adopted["context_stats"]["resumed"] and reason(adopted) == "continued"
        assert not any(word in adopted["answer"] for word in ("Subfloor. Role", "Task type", "Tools now:", "Working folder now:"))

        fault, attempts = home / "resume-fault", home / "resume-attempts"
        fault.write_text("busy")
        failed = follow("Keep this stopped request", "failed")
        assert attempts.read_text().splitlines() == [saved, saved]
        assert "Send again" in failed["progress"] and "start a new chat" in failed["progress"]
        fault.unlink()
        after = follow()
        assert after["context_stats"]["resumed"] and "Keep this stopped request" in after["answer"]
        assert "Files may be half edited" in after["answer"] and reason(after) == "continued"

        name = "cancel-" + provider
        active = submit("ask", "CUT:" + name, pick, conversation_id=cid)
        halfway(active)
        api("runs/" + active["id"] + "/cancel", {})
        ended(active, "cancelled")
        assert sql(f"SELECT live_session FROM runs WHERE id='{active['id']}'") == saved
        after = follow()
        assert "Files may be half edited" in after["answer"] and "CUT:" not in after["answer"]
        assert reason(after) == "continued"
        (holds[provider] / name).touch()

        early = submit("ask", "HOLD:early-" + name, pick, conversation_id=cid)
        # Cancel before the model speaks. The host must supply its request.
        until(lambda: sql(f"SELECT status FROM runs WHERE id='{early['id']}'") in ("queued","running"), "not active")
        api("runs/" + early["id"] + "/cancel", {})
        ended(early, "cancelled")
        assert reason(early) == "continued"
        (holds[provider] / ("early-" + name)).touch()
        after = follow()
        assert "HOLD:early-" + name in after["answer"] and reason(after) == "continued"

        fault.write_text("gone")
        fresh = follow()
        fault.unlink()
        assert attempts.read_text().splitlines() == [saved] * 3
        assert reason(fresh) == "session_gone" and not fresh["context_stats"]["resumed"]
        assert "amber invoice" in fresh["answer"] and "[Stopped;" in fresh["answer"]
        assert reason(follow()) == "continued"

        # A reviewed Build's first DEV launch is a turn of this same chat.
        reviewer = CLAUDE if pick == CODEX else CODEX
        start = submit("ask", "Remember the violet invoice.", pick)
        ended(start, "complete")
        cid = start["conversation_id"]
        saved = sql(f"SELECT session_id FROM runs WHERE id='{start['id']}'")
        attempts.unlink()
        log = home / "posture.log"
        log.touch()
        fault.write_text("busy")
        blocked = ended(submit("build", "Check the invoice", pick, reviewer=reviewer,
                               conversation_id=cid), "blocked")
        fault.unlink()
        assert attempts.read_text().splitlines() == [saved, saved]
        assert "Send again" in blocked["progress"] and "start a new chat" in blocked["progress"], blocked["progress"]
        assert reason(blocked) == "continued"
        fault.write_text("gone")
        built = h.wait_for(submit("build", "Fix the invoice total", pick, reviewer=reviewer,
                                  conversation_id=cid), "verified", timeout=60)
        fault.unlink()
        assert attempts.read_text().splitlines() == [saved] * 3
        # Claude logs the failed resume prompt too; Codex refuses the
        # thread before it reads a prompt. Count fresh launches on both.
        fresh_prompts = [entry["prompt"] for entry in map(json.loads, log.read_text().splitlines())
                         if not entry["resumed"] and "Current operator request:\nFix the invoice total" in entry["prompt"]]
        assert len(fresh_prompts) == 1
        assert "violet invoice" in fresh_prompts[0] and "[Stopped;" in fresh_prompts[0]
        assert reason(built) == "session_gone" and not built["context_stats"]["resumed"]
        dev = sql(f"SELECT session_id FROM runs WHERE parent_run='{built['id']}' AND step='develop'")
        after = follow("require resume")
        assert dev and dev != saved and sql(f"SELECT session_id FROM runs WHERE id='{after['id']}'") == dev
        print(f"✓ {provider}: reviewed Build retries in place, replays once on loss and hands back DEV's session", flush=True)
    print("✓ Legacy adoption, failed and cancelled turns, one retry in place, transcript only on confirmed loss", flush=True)

    # 5. Background jobs run again from the start and wake their chat once.
    asked = submit("build", "queue background slowly", {"provider": "codex", "workload": "big"})
    job = ended(asked, "verified")["jobs"][0]["id"]
    until(lambda: "calculation started" in (api(f"jobs/{job}").get("log") or ""), "job did not start")
    cut()
    assert api(f"jobs/{job}")["state"] in ("queued", "running")
    end = until(lambda: (j := api(f"jobs/{job}"))["state"] not in ("queued", "running") and j, "job still open")
    assert end["state"] == "succeeded" and end["restarts"] == 1 and end["log"].count("calculation started") == 1, end
    until(lambda: len(api("state?conversation=" + asked["conversation_id"])["runs"]) == 2, "no follow-up")
    time.sleep(6)
    history = api("state?conversation=" + asked["conversation_id"])["runs"]
    assert len(history) == 2 and history[1]["status"] == "verified" and history[0]["jobs"][0]["restarts"] == 1, history
    print("✓ A background job runs again from the start and wakes its chat once, with the final result", flush=True)

    # 6. Research starts again with the same question.
    found = api("research", {"question": "What is the latest Rust? HOLD"})
    until(lambda: api("research/" + found["id"])["status"] == "running", "research did not start")
    time.sleep(1)
    cut()
    (homes["claude"] / "research-release").touch()
    (homes["codex"] / "research-release").touch()
    report = until(lambda: (r := api("research/" + found["id"]))["status"] not in ("queued", "running") and r, "research open")
    assert report["status"] == "complete" and report["restarts"] == 1 and report["report"], report
    print("✓ Research starts again with the same question", flush=True)

    # 7. A turn that takes the server down each time stops at the third crash
    # in a row. A clean stop in between is no crash.
    loop = submit("ask", "CUT:loop")
    halfway(loop)
    (holds["codex"] / "again").touch()
    started = holds["codex"] / "again.started"
    started.unlink(missing_ok=True)

    def rounds(n):
        until(lambda: started.exists() and len(started.read_text().split()) >= n, f"did not go on {n} times")
        halfway(loop)
    cut()
    rounds(1)
    h.stop()
    h.launch()
    rounds(2)
    assert "not the first time in a row" not in told("codex")[-1]["prompt"]
    cut()
    rounds(3)
    assert "took the server down, do it another way" in told("codex")[-1]["prompt"]
    crash()
    h.launch()
    end = ended(loop, "blocked")
    assert end["progress"] == STOPPED and end["resume"] == "restart", end
    (holds["codex"] / "again").unlink()
    ended(submit("ask", "Go on", conversation_id=loop["conversation_id"]), "complete")
    print("✓ Three crashes in a row stop a turn with one line; a clean restart does not count", flush=True)

    # 8. A provider connection lost while the computer slept.
    asleep = Path(h.env["SF_TEST_ASLEEP"])
    slept = submit("ask", "CUT:slept")
    halfway(slept)
    asleep.write_text("900")
    (holds["codex"] / "slept").write_text("die")
    done = ended(slept, "complete")
    assert done["resume"] == "sleep", done
    print("✓ A turn whose connection died while the computer slept goes on", flush=True)

    power_cut(h)
    limits(h, submit, row, until, ended, holds, told, url, (pid, build["conversation_id"], asked["conversation_id"]))


def power_cut(h):
    """The real lifecycle script on its own state folder, after server and
    database went down with the computer. What they left names processes that
    are gone, or that belong to another program since the reboot."""
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        port = str(sock.getsockname()[1])
    state = h.state.parent / "cut"
    state.mkdir(mode=0o700)
    env = {**h.env, "SF_STATE": str(state), "SF_PORT": port}
    env.pop("SF_DATABASE_URL", None)

    def run(action, code=0):
        # The server it starts keeps the output open: a file, not a pipe.
        with (state.parent / "cut.log").open("w+") as log:
            done = subprocess.run(["scripts/subfloor", action], env=env, stdout=log, stderr=log, timeout=90)
            log.seek(0)
            said = log.read()
        assert done.returncode == code, said
        return said

    daemon, base = state / "subfloord.pid", state / "postgres/postmaster.pid"
    lock = state / "pg/.s.PGSQL.5432.lock"
    other = subprocess.Popen(["sleep", "300"])
    try:
        run("start")
        for reused in (False, True):
            for file in (base, daemon):
                os.kill(int(file.read_text().split()[0]), signal.SIGKILL)
            time.sleep(1)
            assert lock.exists() and base.exists() and daemon.exists()
            if reused:
                daemon.write_text(f"{other.pid}\n")
                assert "does not match" in run("start", 1)
                for file in (base, lock):
                    file.write_text("\n".join([str(other.pid), *file.read_text().split("\n")[1:]]))
                for file in (daemon, base, lock):
                    os.utime(file, (1, 1))
            run("start")
            assert "is running" in run("status")
        assert "Stopped Subfloor and its database." in run("stop") and other.poll() is None
    finally:
        run("stop")
        other.kill()
        other.wait()
    print("✓ After a power cut the server and its database start again, also when their process numbers were reused", flush=True)


def limits(h, submit, row, until, ended, holds, told, url, pages):
    api, sql = h.request, h.sql
    past = "UPDATE rate_windows SET reset_at=1 WHERE login='local'"

    def paused(turn):
        found = until(lambda: (r := row(turn))["status"] == "blocked" and r["resume_ms"] and r, "not paused")
        assert not found.get("question") and "\n" not in found["progress"], found
        # It holds no seat and no turn.
        assert api("status")["running"] == 0
        return found

    def reset(turn):
        sql(past)
        sql(f"UPDATE runs SET resume_at=now() WHERE id='{turn['id']}'")

    def limit(provider, on=True):
        (holds[provider] / "limited").touch() if on else (holds[provider] / "limited").unlink()

    def click(turn, action):
        subprocess.run(["node", "tests/resume.mjs", str(h.port), pages[0], turn["conversation_id"], action], check=True)

    # 9. The offer itself starts nothing. A click keeps the preset, the
    # checkout and the reason for the new session. The next send stays there.
    api(url + "/presets", {"role": "DEV", "provider": "codex", "workload": "big", "model": "standard",
                           "fallback": {"provider": "claude", "model": "sonnet", "allow_unknown": True}})
    big = {"workload": "big"}
    before = len(told("claude"))
    limit("codex")
    turn = submit("build", "Fix addition. LIMIT_ONCE", big)
    wait = paused(turn)
    assert wait["provider"] == "codex" and wait["limited"]["offer"]["model"] == "sonnet"
    assert len(told("claude")) == before
    click(turn, "Continue")
    fell = ended(turn, "verified")
    assert fell["provider"] == "claude" and fell["route_reason"] == "switched by you", fell
    assert "before the limit" in fell["diff"] and fell["resume"] == "switch"
    assert len(told("claude")) == before + 1 and not told("claude")[-1]["resumed"]
    assert sql(f"SELECT session_reason FROM runs WHERE id='{turn['id']}'") == "limit_continue"
    limit("codex", False)
    sql(past)
    cid = turn["conversation_id"]
    click(turn, "Follow")
    follow = until(lambda: len(rs := api("state?conversation=" + cid)["runs"]) > 1 and rs[-1], "no follow-up")
    follow = ended(follow, "complete")
    assert follow["provider"] == "claude" and follow["context_stats"]["resumed"]
    assert sql(f"SELECT count(DISTINCT session_id) FROM runs WHERE conversation_id='{cid}'") == "1"
    click(turn, "Back")
    back = until(lambda: len(rs := api("state?conversation=" + cid)["runs"]) > 2 and rs[-1], "no switch back")
    back = ended(back, "complete")
    assert back["provider"] == "codex" and not back["context_stats"]["resumed"]
    print("✓ Continue sends once; the next message stays in the fallback session until switched back", flush=True)

    # Close and no click across the same reset. Only the unanswered
    # turn has a timer. The closed one keeps the file and unfinished edit.
    import attach
    limit("codex")
    sent = attach.put(h, url + "/files?name=plan.txt", b"Keep this plan.")
    closed = submit("build", "Fix addition. LIMIT_ONCE", big, files=[sent["id"]])
    wait = paused(closed)
    cid, rid = closed["conversation_id"], closed["id"]
    session = sql(f"SELECT live_session FROM runs WHERE id='{rid}'")
    failures = api("attention")["activity"][pages[0]].get("failed")
    click(closed, "Close")
    activity = api("attention")["activity"][pages[0]]
    assert activity.get("failed") == failures
    assert any(item["detail"] == "build" and item["role"] == "DEV" for item in activity["paused"]["items"])
    assert next(item for item in api("check-in")["recent"] if item["id"] == rid)["paused"]
    api(f"runs/{rid}/limit", {"choice": "continue", "pick": wait["limited"]["offer"]}, status=409)
    sql(past)
    quiet = submit("ask", "LIMIT_ONCE", big)
    assert paused(quiet)["limited"]["offer"]["provider"] == "claude"
    original = sql(f"SELECT live_session FROM runs WHERE id='{quiet['id']}'")
    limit("codex", False)
    reset(quiet)
    done = ended(quiet, "complete")
    assert done["provider"] == "codex" and original and sql(f"SELECT session_id FROM runs WHERE id='{quiet['id']}'") == original
    left = row(closed)
    assert left["status"] == "blocked" and not left["resume_ms"] and left["limited"]["choice"] == "close"
    assert left["prompt"] == wait["prompt"] and not left["cancel_requested"]
    assert (Path(wait["worktree"]) / "partial.txt").read_text() == "before the limit\n"
    assert api("files/" + sent["id"], raw=True)[1] == b"Keep this plan."
    assert len(told("claude")) == before + 1
    click(closed, "Reopen")
    follow = until(lambda: len(rs := api("state?conversation=" + cid)["runs"]) > 1 and rs[-1], "not reopened")
    done = ended(follow, "complete")
    assert done["provider"] == "codex" and done["context_stats"]["resumed"]
    assert "previous turn was paused at a usage limit" in done["answer"]
    assert session and sql(f"SELECT session_id||':'||session_reason FROM runs WHERE id='{follow['id']}'") == session + ":continued"
    print("✓ Only no click retries. Close keeps the request, edit and file; writing resumes the same session", flush=True)

    limit("codex")
    turn = submit("ask", "LIMIT_ONCE", big)
    paused(turn)
    click(turn, "Draft")
    cid = turn["conversation_id"]
    follow = ended(api("state?conversation=" + cid)["runs"][-1], "complete")
    assert follow["prompt"] == "Typed before Continue" and follow["provider"] == "claude"
    assert follow["context_stats"]["resumed"]
    print("✓ A message typed before Continue sends in the same fallback session", flush=True)
    limit("codex", False)
    sql(past)

    # Only the automatic follow-up reads this job label, triggering the
    # fake provider's limit after the job has finished.
    parent = ended(submit("build", "queue background slowly", big), "verified")
    sql(f"UPDATE background_jobs SET label='LIMIT_DEV_CODEX_MID' WHERE source_run='{parent['id']}'")
    child = until(lambda: sql(f"SELECT id FROM runs WHERE job_parent='{parent['id']}'"), "no job follow-up")
    done = ended({"id": child, "conversation_id": parent["conversation_id"]}, "verified")
    assert done["provider"] == "claude" and done["route_reason"] == "fallback after limit", done
    assert sql(f"SELECT session_reason FROM runs WHERE id='{child}'") == "limit_fallback"
    print("✓ A background job's follow-up takes the fallback without a click", flush=True)

    # ADM's own turn waits for a click. One that DEV woke has nobody there.
    sql(past)
    api(url + "/presets", {"role": "ADM", "provider": "codex", "workload": "question", "model": "standard",
                           "fallback": {"provider": "claude", "model": "sonnet", "allow_unknown": True}})
    limit("codex")
    own = submit("ask", "LIMIT_ONCE", {"workload": "question"}, role="ADM")
    assert paused(own)["limited"]["offer"]["provider"] == "claude"
    api(f"runs/{own['id']}/cancel", {})
    sql(past)
    note = {"to": "ADM", "kind": "escalation", "body": "LIMIT_ONCE The box needs a repair.\nROLE_MSG answer"}
    sender = ended(submit("ask", "ROLE_MSG send " + json.dumps(note), CLAUDE), "complete")
    woken = until(lambda: sql(f"SELECT woke_run FROM role_messages WHERE from_run='{sender['id']}'"), "ADM was not woken")
    chat = sql(f"SELECT conversation_id FROM runs WHERE id='{woken}'")
    done = ended({"id": woken, "conversation_id": chat}, "complete")
    assert done["provider"] == "claude" and done["route_reason"] == "fallback after limit", done
    assert sql(f"SELECT setup_grant IS NOT NULL FROM runs WHERE id='{woken}'") == "t"
    limit("codex", False)
    print("✓ ADM woken by DEV takes the fallback without a click; the person's own ADM turn waits", flush=True)

    # Picking the same model while the offer is open is not a switch.
    sql(past)
    original = {"provider": "codex", "model": "owner-model"}
    api(url + "/presets", {"role": "DEV", "workload": "big", **original,
                           "fallback": {"provider": "claude", "model": "sonnet", "allow_unknown": True}})
    first = submit("ask", "Remember this chat", big)
    ended(first, "complete")
    session = sql(f"SELECT session_id FROM runs WHERE id='{first['id']}'")
    limit("codex")
    same = submit("ask", "LIMIT_ONCE", big, conversation_id=first["conversation_id"])
    assert paused(same)["limited"]["offer"]["provider"] == "claude"
    limit("codex", False)
    api(f"runs/{same['id']}/limit", {"choice": "continue", "pick": original})
    done = ended(same, "complete")
    assert done["resume"] == "limit" and not done.get("route_reason")
    assert session and sql(f"SELECT session_id||':'||session_reason FROM runs WHERE id='{same['id']}'") == session + ":continued"
    print("✓ Picking the original model keeps the session and counts as continued", flush=True)

    api(url + "/presets", {"role": "DEV", "provider": "codex", "workload": "big"})
    sql(past)
    limit("codex")

    # 10. A model the person picked stays: the turn pauses and goes on in its
    # own session after the reset, also across a restart.
    pinned = submit("build", "Fix addition. LIMIT_ONCE", {**CODEX, "workload": "big"})
    wait = paused(pinned)
    assert wait["progress"].startswith("Paused: Codex usage limit until ") and wait["progress"].endswith(
        " UTC. It goes on by itself then, or now on another model."), wait["progress"]
    assert wait["resume_ms"] > (time.time() + 3000) * 1000 and wait["provider"] == "codex"
    h.stop()
    h.launch()
    time.sleep(3)
    assert row(pinned)["status"] == "blocked"
    limit("codex", False)
    reset(pinned)
    done = ended(pinned, "verified")
    assert done["resume"] == "limit" and "before the limit" in done["diff"], done
    print("✓ With a picked model it pauses, survives a restart and goes on in its own checkout after the reset", flush=True)

    # 11. No reset given: it tries again by itself, less and less often.
    limit("codex")
    (holds["codex"] / "unknown").touch()
    sql(past)
    unknown = submit("ask", "LIMIT_ONCE", CODEX)
    wait = paused(unknown)
    assert "did not say when it resets. It tries again by itself at " in wait["progress"], wait["progress"]
    until(lambda: sql(f"SELECT limit_tries FROM runs WHERE id='{unknown['id']}'") == "2", "never tried again")
    gap = float(sql(f"SELECT extract(epoch FROM resume_at-finished_at) FROM runs WHERE id='{unknown['id']}'"))
    assert 6 <= gap <= 9, gap
    limit("codex", False)
    assert ended(unknown, "complete")["resume"] == "limit"
    print("✓ With no reset known it tries again with growing gaps until it gets through", flush=True)

    # 12. Another model now, a new message and Cancel each end the wait.
    (holds["codex"] / "unknown").unlink()
    limit("codex")
    moved = submit("ask", "LIMIT_ONCE", CODEX)
    paused(moved)
    path = f"runs/{moved['id']}/limit"
    api(path, {"choice": "go"}, status=400)
    api(path, {"choice": "wait"})
    api(path, {"choice": "continue", "pick": {"provider": "claude", "model": "not-listed"}}, status=400)
    subprocess.run(["node", "tests/resume.mjs", str(h.port), *pages, moved["conversation_id"]], check=True)
    done = ended(moved, "complete")
    assert done["provider"] == "claude" and done["route_reason"] == "switched by you" and done["resume"] == "switch"
    api(path, {"choice": "wait"}, status=409)
    talked = submit("ask", "LIMIT_ONCE", CODEX)
    paused(talked)
    ended(submit("ask", "Something else", CLAUDE, conversation_id=talked["conversation_id"]), "complete")
    left = row(talked)
    assert left["status"] == "blocked" and not left["resume_ms"] and left["progress"] == "Stopped at a usage limit", left
    dropped = submit("ask", "LIMIT_ONCE", CODEX)
    paused(dropped)
    api(f"runs/{dropped['id']}/cancel", {})
    assert row(dropped)["status"] == "cancelled" and not row(dropped)["resume_ms"]
    print("✓ Another model continues a paused turn at once; a new message or Cancel ends the wait", flush=True)

    # 13. Many waiting turns do not all start in the second the limit resets.
    many = [submit("ask", f"LIMIT_ONCE {n}", CODEX) for n in range(4)]
    for turn in many:
        paused_row = until(lambda: (r := row(turn))["resume_ms"] and r, "not paused")
        assert paused_row["status"] == "blocked"
    limit("codex", False)
    sql(past)
    sql("UPDATE runs SET resume_at=now() WHERE resume_at IS NOT NULL")
    for turn in many:
        ended(turn, "complete")
    starts = sorted(float(sql(f"SELECT extract(epoch FROM started_at) FROM runs WHERE id='{t['id']}'")) for t in many)
    assert all(b - a >= 1.5 for a, b in zip(starts, starts[1:])), starts
    print("✓ Turns waiting on the same limit go on one after the other", flush=True)
