"""Personal check-in against integration.py's disposable server and fake providers."""


def final(prompt, request, resumed, answer):
    # The stand-in asks this with sf_question; in a sprint with sc work stop.
    question = request.split("CHECK_IN_QUESTION", 1)[1].split("\n")[0].strip()
    return answer + "\n\nQuestion for you: " + (question or "Which tax rate should I apply?")


def check(h, project, fresh, root):
    from concurrent.futures import ThreadPoolExecutor
    import json
    from pathlib import Path
    import time
    import uuid

    api, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    codex = {"provider": "codex", "workload": "question"}
    claude = {"provider": "claude", "workload": "medium", "model": "sonnet"}
    empty = {"questions": [], "active": [], "recent": [],
             "totals": {"questions": 0, "active": 0, "recent": 0}}

    def launch(prompt, *, project_id=pid, remote=None, **options):
        return api(f"projects/{project_id}/runs", {"kind": "ask", "prompt": prompt, **options},
                   remote=remote)

    def usage(row):
        return sql(f"""SELECT string_agg(step,',' ORDER BY recorded_at)
                      FROM model_usage WHERE run_id='{row['id']}'""")

    def aside(row, **options):
        return api(f"runs/{row['id']}/set-aside", {}, **options)

    def counts(questions, active=0, recent=0, asked=0):
        result = api("check-in")
        assert result["totals"] == dict(questions=questions, active=active, recent=recent), result
        assert sum(q["count"] for q in result.get("asked", [])) == asked, result
        assert api("status") == dict(running=active, action_needed=questions+recent+asked)
        assert api("state?project=" + fresh["id"])["questions"] == questions+asked
        return result

    def settle(count, remote=None):
        """Defers everything open for one person; each chat is woken."""
        rows = [q for q in api("questions", remote=remote)["questions"] if q["status"] == "open"]
        assert len(rows) == count, rows
        for pid in {q["project_id"] for q in rows}:
            api("questions/submit", {"id": str(uuid.uuid4()), "conversation": None, "answers": [
                {"id": q["id"], "version": q["version"], "choice": 0} for q in rows if q["project_id"] == pid]}, remote=remote)
        for _ in range(200):
            if sql("SELECT count(*) FROM question_answers WHERE delivered_at IS NULL") == "0" and not api(
                    "check-in", remote=remote)["active"]:
                return
            time.sleep(.1)
        raise AssertionError("an answer did not arrive")

    assert counts(0) == empty
    # Personal decisions follow current membership, not the membership at creation.
    def standstill(login):
        return sql(f"""INSERT INTO standstills(subject,kind,project_id,owner_login,audience,href,
                       what,why,meanwhile,go_label,stop_label)
                    VALUES(gen_random_uuid(),'host_failure','{pid}','{login}','personal','?project={pid}',
                       'Step stopped','The disk is full.','Other work continues.','Try again','Stop')
                    RETURNING id""").splitlines()[0]

    card = standstill("local")
    path = f"standstills/{card}/answer"
    assert api("check-in")["standstills"][0]["id"] == card
    assert api("state")["questions"] == 1
    assert api("check-in", remote=h.USER) == empty
    assert api("state", remote=h.USER)["questions"] == 0
    api(path, {"choice": "go"}, remote=h.USER, status=404)
    api(path, {"choice": "skip"}, status=400)
    api(path, {"choice": "go"})
    assert "already settled" in api(path, {"choice": "stop"}, status=409)["error"]
    assert sql(f"SELECT answer,answered_by,answered_at IS NOT NULL FROM standstills WHERE id='{card}'") == "go|local|t"
    assert counts(0) == empty
    print("✓ Only the recipient can answer; the first answer is final", flush=True)

    # The prompt and commentary carry a marker. The successful final answer
    # has no signal and the operator should never see a question here.
    chat = launch("hold for steering CHECK_IN_CHATTER\nQuestion for you: User input?")
    h.await_input(chat, lambda r: r["input_open"] and "Question for you:" in r["live_message"])
    busy, = counts(0, 1)["active"]
    assert busy["id"] == chat["id"] and busy["kind"] == "ask" and busy["status"] == "running"
    assert all(t not in json.dumps(busy) for t in ("User input", "commentary", "private", "tool"))
    api(f"runs/{chat['id']}/steer", h.update("finish now"))
    wait(chat, "complete")
    aside(chat, status=404)
    assert counts(0) == empty

    first = wait(launch("Review the estimate\nCHECK_IN_QUESTION Is VAT included?"), "complete")
    cid = first["conversation_id"]
    assert "Question for you:" not in first["answer"] and "question" not in first
    item, = counts(0, asked=1)["asked"]
    assert item["questions"] == ["Is VAT included?"] and item["count"] == 1
    assert item["project_id"] == pid and item["project_name"] == project["name"]
    assert item["title"] == "Review the estimate" and item["role"] == "DEV" and item["conversation_id"] == cid
    assert set(item) == {"project_id", "project_name", "conversation_id", "title", "role", "count", "ids",
                         "questions", "created_ms"}
    state = api("state?conversation=" + cid, remote=h.OWNER)
    assert state["conversations"][0]["open_questions"] == 1
    assert api("check-in", remote=h.USER) == empty
    assert api("state", remote=h.USER)["questions"] == 0
    aside(first, status=404)
    # Age changes nothing: there is no expiry.
    sql("UPDATE questions SET created_at=now()-interval '90 days'")
    assert counts(0, asked=1)["asked"][0]["ids"] == item["ids"]

    # A message about something else leaves the question open, and the agent
    # hears of it again. Retrying the same CLI command is a no-op.
    busy = launch("Long running")
    h.await_input(busy)
    args = ("run", pid, "ask", "require resume\nCHECK_IN_QUESTION Which region?",
            "--conversation", cid, "--request-id", str(uuid.uuid4()))
    reply = h.cli(*args)
    assert h.cli(*args) == reply
    assert {r["id"]: r["status"] for r in counts(0, 2, asked=1)["active"]} == {
        busy["id"]: "running", reply["id"]: "queued"}
    api(f"runs/{busy['id']}/cancel", {})
    wait(busy, "cancelled")
    second = wait(reply, "complete")
    assert second["context_stats"]["resumed"]
    assert h.cli(*args) == reply
    assert counts(0, asked=2)["asked"][0]["questions"] == ["Is VAT included?", "Which region?"]
    switched = wait(launch("repeat context", conversation_id=cid, selection=claude), "complete")
    assert switched["context_stats"]["switched"] and switched["context_stats"]["turns"] == 2
    assert "Still open with the person" in switched["answer"] and "Is VAT included?" in switched["answer"]
    settle(2)
    assert counts(0) == empty
    print("✓ Open questions stay through other messages, a CLI replay and a provider switch, without expiry", flush=True)

    # Every role and project in one place.
    (Path(fresh["path"])/".test-repository").write_text("Subfloor integration test")
    wait(launch("Audit\nCHECK_IN_QUESTION Which machine?", project_id=fresh["id"], selection=claude, role="ADM"), "complete")
    team = {**project, "mode": "small"}
    api(url, team)
    wait(launch("Scope\nCHECK_IN_QUESTION Which version?", role="PLN", selection=claude), "complete")
    wait(launch("Quality\nCHECK_IN_QUESTION Which standard?", role="REV", selection=claude), "complete")
    assert {q["role"] for q in counts(0, asked=3)["asked"]} == {"ADM", "PLN", "REV"}
    settle(3)
    assert counts(0) == empty

    profile = Path(api("connections/profile", {"login": h.USER})["home"])
    (profile / "connected").touch()
    launch("Personal\nCHECK_IN_QUESTION Guest choice?", remote=h.USER)
    for _ in range(150):
        view = api("check-in", remote=h.USER)
        if view.get("asked") and not view["active"]:
            break
        time.sleep(.05)
    private = view["asked"]
    assert private[0]["questions"] == ["Guest choice?"]
    assert counts(0) == empty
    card = standstill(h.USER)
    path = f"standstills/{card}/answer"
    assert api("check-in", remote=h.USER)["standstills"][0]["id"] == card
    api(url + "/members", {"login": h.USER, "role": "remove"})
    api("check-in", remote=h.USER, status=403)
    api(path, {"choice": "go"}, remote=h.USER, status=403)
    api(url + "/members", {"login": h.USER, "role": "user"})
    assert api("check-in", remote=h.USER) == empty
    assert api("state", remote=h.USER)["questions"] == 0
    api(path, {"choice": "go"}, remote=h.USER, status=404)
    api("questions/submit", {"id": str(uuid.uuid4()), "answers": [{"id": private[0]["ids"][0], "version": 1, "choice": 0}]},
        remote=h.USER, status=404)
    invitation, = api("state", remote=h.USER)["invitations"]
    api("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)
    assert api("check-in", remote=h.USER)["asked"] == private
    api(path, {"choice": "stop"}, remote=h.USER)
    print("✓ Login, membership, invitation and project isolation, and all roles", flush=True)

    # A question holds nothing back: the Build is checked and its jobs wake it.
    direct = wait(launch("queue background\nCHECK_IN_QUESTION Keep the rounding?", kind="build"), "verified")
    assert direct["diff"] and len(direct["jobs"]) == 1 and direct["asked"] == {"count": 1, "open": 1}
    settle(1)
    assert api("state?conversation=" + direct["conversation_id"])["runs"][0]["kind"] == "build"

    def sprint(prompt, **extra):
        return launch(prompt, kind="sprint", selection=claude, reviewer=codex, planner=claude, **extra)

    sample = wait(sprint("PLN_ESTIMATE"), "verified")
    sql(f"""INSERT INTO runs (conversation_id,kind,prompt,dev,verify,machine_id,environment_revision,
            provider,model,effort,packs,workload,status,created_at,started_at,finished_at,milestones,delivery)
            SELECT conversation_id,kind,'Prior handoff',dev,verify,machine_id,environment_revision,
              provider,model,effort,packs,workload,status,now()-interval '2 hours',
              now()-interval '11 minutes',now()-interval '1 minute',
              jsonb_build_object('development1',run_ms(now()-interval '4 minutes')),delivery
            FROM runs CROSS JOIN generate_series(1,4) WHERE id='{sample["id"]}'""")
    # The plan is valid. Cancellation during DEV cannot start a review or
    # turn a signal in the request into a waiting question.
    cancelled = sprint("Long running\nPLN_ESTIMATE\nCHECK_IN_QUESTION")
    h.await_input(cancelled, lambda r: r["delivery"]["stage"] == "development" and r["input_open"])
    api("runs/" + cancelled["id"] + "/cancel", {})
    stopped = wait(cancelled, "cancelled")
    assert "question" not in stopped and usage(stopped) == "plan"

    post_plan = wait(sprint("TIMING_EXACT PLN_ESTIMATE\nCHECK_IN_QUESTION Include credits?", repairs=0),
                     "blocked")
    assert usage(post_plan) == "plan,lead"
    assert post_plan["delivery"]["stage"] == "blocked" and post_plan["question"] == "Include credits?"
    assert post_plan["timing"]["initial"]["samples"] == 5
    for comparison in ("initial", "planner"):
        assert post_plan["timing"][comparison]["result"] is None
        assert post_plan["timing"][comparison]["actual_seconds"] is None
    assert [s["state"] for s in post_plan["timing"]["steps"]] == [
        "done", "stopped", "pending", "pending", "pending"], post_plan["timing"]["steps"]
    partial, = post_plan["delivery"]["rounds"]
    assert partial["has_patch"] and not partial["reviewer"] and partial["check"] == "blocked"
    assert not post_plan["outputs"] and not post_plan["delivery"]["conclusion"]
    api(f"runs/{post_plan['id']}/report", status=404)
    assert not sql(f"SELECT run_id FROM delivery_documents WHERE run_id='{post_plan['id']}'")
    for _ in range(100):
        if api("jobs/" + str(direct["jobs"][0]["id"]))["state"] == "succeeded":
            break
        time.sleep(.05)
    assert counts(1)["questions"][0]["id"] == post_plan["id"]
    assert api("jobs/" + str(direct["jobs"][0]["id"]))["state"] == "succeeded"
    print("✓ No checks or publication after a sprint stops for a sign-in, five-sample forecast", flush=True)

    # Real handoffs with a local proof fixture. The repair reverts everything
    # and asks. The earlier evidence and patch must keep their original round.
    target = next(e for e in api(url + "/environments")["environments"] if e["id"] == project["machine_id"])
    scenario = ('echo "Live result: 5"\n'
                'echo iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII= '
                '| base64 -d > "$SF_PROOF_DIR/receipt.png"')
    api(url + "/environments", {"action": "configure", "id": target["id"],
        "revision": target["settings_revision"], "activate": True, "packs": [],
        "verify": h.CHECK, "live_drive": scenario})
    repair = wait(sprint("REV_REPAIR REV_REVERT CHECK_IN_REPAIR", live_drive=True), "blocked")
    assert usage(repair) == "plan,lead,review,repair"
    assert "### DEV repair" in repair["answer"] and repair["question"] == "Which calculation should be restored?"
    original, reverted = repair["delivery"]["rounds"]
    assert original["check"] == "passed" and original["verdict"] == "changes_requested"
    proof, = original["drive"]["proofs"]
    assert [r["id"] for r in repair["outputs"]] == [proof["id"]]
    assert reverted["check"] == "blocked" and not reverted["reviewer"] and not reverted["drive"]
    assert not reverted["has_patch"] and not repair["diff"]
    assert not sql(f"SELECT session_id FROM runs WHERE id='{repair['id']}'")
    path = "runs/" + repair["id"]
    api(path + "/patch?round=2", status=404)
    saved_patch = api(path + "/patch?round=1", raw=True)[1]
    assert b"+    return a + b" in saved_patch
    before = counts(2)
    calls = sql("SELECT count(*) FROM model_usage")
    h.stop()
    h.launch()
    assert counts(2) == before
    assert api(path + "/patch?round=1", raw=True)[1] == saved_patch
    api(path + "/patch?round=1", remote=h.USER, status=404)
    assert sql("SELECT count(*) FROM model_usage") == calls
    assert post_plan["id"] not in json.dumps(api(url + "/timing"))
    assert repair["id"] not in json.dumps(api(url + "/timing"))
    aside(repair)
    assert counts(1)["questions"][0]["id"] == post_plan["id"]
    assert api(path + "/patch?round=1", raw=True)[1] == saved_patch
    resumed = wait(launch("require resume", kind="sprint", selection=claude,
                          conversation_id=post_plan["conversation_id"]), "verified")
    assert resumed["context_stats"]["resumed"] and usage(resumed) == "lead"
    assert counts(0) == empty
    print("✓ Repair stops before recheck, prior patch and proof persist, restart and fresh direct work", flush=True)

    ordinary = [wait(sprint(flag), status) for flag, status in (
        ("PLN_IMPOSSIBLE", "blocked"), ("REV_STALL", "blocked"), ("REV_FAIL", "failed"))]
    api(url, {**team, "verify": "exit 5"})
    ordinary.append(wait(launch("Check failure", kind="build", selection=claude), "failed"))
    api(url, {**team, "dev": "Remote VM"})
    ordinary.append(wait(launch("Missing dev seat", kind="build", selection=claude), "blocked"))
    rows = counts(0, recent=len(ordinary))["recent"]
    assert {q["id"]: q["progress"] for q in rows} == {r["id"]: r["progress"] for r in ordinary}
    assert not any("question" in r for r in rows)

    # Dismissed: gone for its owner, who alone can do it. The run is as it was.
    gone = ordinary[-1]

    def turns():
        return [(r["status"], r["progress"], r["answer"])
                for r in api("state?conversation=" + gone["conversation_id"])["runs"]]

    def shown(count):
        return [r["id"] for r in counts(0, recent=count)["recent"]]

    kept = turns()
    aside(gone, remote=h.USER, status=404)
    assert gone["id"] in shown(len(ordinary))
    aside(gone)
    aside(gone)
    assert gone["id"] not in shown(len(ordinary) - 1) and turns() == kept
    h.stop()
    h.launch()
    assert gone["id"] not in shown(len(ordinary) - 1)
    # The same turn failing again, as a retried sprint does, is a new issue.
    sql(f"UPDATE runs SET finished_at=now() WHERE id='{gone['id']}'")
    assert gone["id"] in shown(len(ordinary))
    aside(gone)
    again = wait(launch("Still no dev seat", kind="build", selection=claude,
                        conversation_id=gone["conversation_id"]), "blocked")
    assert again["id"] in shown(len(ordinary))
    print("✓ A dismissed issue stays gone after a restart; only its owner can; a new failure shows", flush=True)
    sql("""UPDATE runs SET finished_at=now()-interval '25 hours'
           WHERE status IN ('failed','blocked') AND question IS NULL""")
    assert counts(0) == empty
    # Tied timestamps use the run ID as in conversation history. A newer
    # terminal turn takes precedence over an older question of the same age.
    sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
              VALUES ('{pid}','local','Same timestamp','DEV') RETURNING id)
            INSERT INTO runs(id,conversation_id,kind,prompt,answer,status,question,finished_at,dev,verify)
              SELECT r.id::uuid,c.id,'ask','Prior','Question for you: Old?',r.state,r.q,now(),'Local',''
              FROM c CROSS JOIN (VALUES
                ('00000000-0000-0000-0000-000000000001','blocked','Old?'),
                ('00000000-0000-0000-0000-000000000002','complete',NULL)) r(id,state,q)""")
    assert counts(0) == empty
    sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
              SELECT '{pid}','local','Question '||n,'DEV' FROM generate_series(1,102) n RETURNING id)
            INSERT INTO runs(conversation_id,kind,prompt,answer,status,question,finished_at,dev,verify)
              SELECT id,'ask','Long prompt',repeat('private answer',1000),'blocked','Rate?',now(),'Local',''
              FROM c""")
    capped = counts(102)
    assert len(capped["questions"]) == 100 and "private answer" not in json.dumps(capped)
    assert [r["id"] for r in capped["questions"]] == sql(
        "SELECT id FROM runs WHERE question='Rate?' ORDER BY id DESC LIMIT 100").splitlines()
    assert api("check-in", remote=h.USER)["asked"] == private
    print("✓ Separate current, stalled, failed and unavailable work, 24-hour expiry, tie-break and row caps", flush=True)
