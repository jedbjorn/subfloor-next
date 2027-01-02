"""Reviewed delivery through integration.py's disposable database, providers and Git."""
from pathlib import Path
import json
import time
import subprocess
import os
import uuid

import context_integrity
from waiting import until


def retry_unavailable_check(h, turn):
    # Let the conductor write each retry before advancing its deadline.
    for tries in range(1, 4):
        until(lambda: h.sql(f"""WITH due AS (
            UPDATE runs SET retry_at=now() WHERE parent_run='{turn['id']}' AND step='check'
                AND status='queued' AND tries={tries} RETURNING id
            ) SELECT EXISTS(SELECT FROM due)""") == "t", f"unavailable check retry {tries}")
        # A settings event wakes the scheduler to read the new deadline.
        h.request("preferences", {})
    return h.wait_for(turn, "verified")


def exercise(h, project):
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs = url + "/runs"
    team = {**project, "mode":"small"}
    codex = {"provider":"codex","workload":"big","model":"standard"}
    claude = {"provider":"claude","workload":"medium","model":"sonnet","effort":"high"}
    body = {"kind":"sprint","prompt":"Fix arithmetic. Include negative numbers.",
            "selection":codex,"reviewer":claude}

    def launch(prompt, **extra):
        return request(runs,{**body,"prompt":prompt,**extra})

    def verify(prompt, status="verified", **extra):
        return wait(launch(prompt,**extra),status)

    def usage(row):
        return sql(f"""SELECT string_agg(step,',' ORDER BY recorded_at)
                      FROM model_usage WHERE run_id='{row['id']}'""")

    def stop(row, rounds):
        assert row["delivery"]["stage"]=="escalated" and f"Round {rounds} of review" in row["question"]
        request(f"runs/{row['id']}/escalation",{"choice":"stop","round":rounds})
        row = wait(row,"blocked")
        assert not row.get("question") and row["delivery"]["escalations"][-1]["choice"]=="stop"
        return row

    def during(turn, stage):
        return h.await_input(turn, lambda r:r["delivery"]["stage"] == stage)

    request(runs, body, status=400)
    quick=verify("Quick reviewed addition REV_SERVICE",kind="build")
    assert quick["delivery"]["stage"]=="approved" and usage(quick)=="lead,review"
    finding, = quick["delivery"]["rounds"][0]["findings"]
    flag, = quick["delivery_flags"]
    assert finding["severity"]=="low" and "calculator.add" in finding["body"] and flag["title"]==finding["title"]
    print("✓ REV flagged a service reuse opportunity without requiring a repair", flush=True)
    request(url, {**team, "verify":""})
    request(runs,body,status=400)
    request(url,team)
    for extra in ({"kind":"build","planner":codex,"reviewer":None},{"kind":"build","planner":codex,"max_units":2},{"kind":"ask"},
                  {"live_drive":True},{"repairs":3},{"planner":codex,"reviewer":None},
                  {"reviewer":None,"repairs":2},{"reviewer":None,"live_drive":True},
                  {"reviewer":{**codex,"continue_from":str(uuid.uuid4())}}):
        request(runs,{**body,**extra},status=400)
    for extra in ({"expected_plan_revision":-1},{"expected_environment_revision":-1}):
        request(runs,{**body,**extra},status=409)
    direct = wait(request(runs,{"kind":"build","prompt":"Direct edit","selection":claude}),"verified")
    assert not direct["delivery"] and usage(direct)=="lead"
    direct = wait(request(runs,{"kind":"sprint","prompt":"Legacy assignment","selection":claude}),"verified")
    assert not direct["delivery"] and usage(direct)=="lead"
    approved = verify("Add the two inputs")
    assert approved["delivery"]["stage"] == "approved" and usage(approved) == "lead,review"
    first, = approved["delivery"]["rounds"]
    assert first["check"] == "passed" and first["verdict"] == "approved"
    assert first["reviewer"]["provider"] == "claude" and first["reviewer"]["model"] == "sonnet"
    assert first["tree"] in first["verification"] and first["verification"] == approved["verification"]
    assert first["evidence"] and not first["gaps"] and approved["diff"]
    state = request("state?review="+approved["id"])
    summary = next(r for r in state["sprints"] if r["id"]==approved["id"])
    assert "verification" not in summary["delivery"]["rounds"][0]
    assert len(state["runs"])==1 and not state["runs"][0]["job_followup"]
    request("state?review="+approved["id"],remote=h.USER,status=404)
    request("runs/"+approved["id"]+"/patch",remote=h.USER,status=404)
    assert not request("state?project="+pid,remote=h.USER)["sprints"]
    resumed = verify("require resume",conversation_id=approved["conversation_id"],reviewer=None)
    assert resumed["context_stats"]["resumed"]
    assert sql(f"SELECT count(DISTINCT session_id) FROM runs WHERE conversation_id='{approved['conversation_id']}'")=="1"
    print("✓ Explicit reviewed sprint, scoped evidence, one lead turn for ordinary workflows",flush=True)

    def patch(run, number, **extra):
        return request(f"runs/{run['id']}/patch?round={number}", raw=True, **extra)[1]

    inline = verify("REV_INLINE",selection=claude,reviewer=codex)
    assert patch(inline,1).decode()==inline["diff"] and inline["delivery"]["rounds"][0]["has_patch"]
    patch(inline,0,status=404)
    patch(inline,2,status=404)
    patch(direct,1,status=404)
    for reviewer in (codex, claude):
        observed = verify("REV_LARGE_READ",selection=claude,reviewer=reviewer)
        assert len(patch(observed,1))>65536 and observed["delivery"]["rounds"][0]["verdict"]=="approved"
    binary = verify("REV_BINARY","blocked",selection=claude,reviewer=codex)
    receipt, = binary["delivery"]["rounds"]
    assert receipt["check"]=="passed" and receipt["verdict"]=="inconclusive"
    assert usage(binary)=="lead" and "GIT binary patch" in binary["diff"]
    for kind in ("ask","build"):
        wait(request(runs,{"kind":kind,"prompt":"REV_LATER","conversation_id":inline["conversation_id"],
                           "selection":claude}),"complete" if kind=="ask" else "verified")
        state = request("state?review="+inline["id"])
        for page in ("sprints","runs"):
            stored = next(r for r in state[page] if r["id"]==inline["id"])
            assert stored["worktree_may_be_newer"]==(kind=="build")
            assert stored["delivery"]["stage"]=="approved"
    assert b"later edit" not in patch(inline,1)
    print("✓ Complete inline changes, oversized and binary evidence limits, historical candidate advisory",flush=True)

    # A second rejection is a check-in after two rounds; stopping keeps the record.
    h.ask_after(pid,2)
    for marker, status in [("REV_REPAIR","verified"),("REV_REJECT","blocked")]:
        result = verify(marker,status,selection=claude,reviewer=codex)
        if status=="blocked":
            result = stop(result,2)
        assert usage(result)=="lead,review,repair,recheck"
        delivery = result["delivery"]
        first,second = delivery["rounds"]
        assert first["tree"]!=second["tree"] and first["base"]==second["base"]
        assert first["check"]==second["check"]=="passed" and first["verdict"]=="changes_requested"
        assert first["tree"] in first["verification"] and second["tree"] in second["verification"]
        assert second["verdict"]==delivery["stage"]==("approved" if status=="verified" else "changes_requested")
        assert "test_add.py" in result["diff"]
        assert b"test_add.py" not in patch(result,1) and patch(result,2).decode()==result["diff"]
    h.ask_after(pid,5)
    reverted = verify("REV_REPAIR REV_REVERT","failed",selection=claude,reviewer=codex)
    first, second = reverted["delivery"]["rounds"]
    assert first["has_patch"] and not second["has_patch"] and not reverted["diff"]
    assert first["check"]=="passed" and second["check"]=="failed"
    assert second["verdict"]=="failed" and usage(reverted)=="lead,review,repair,recheck"
    patch(reverted,2,status=404)
    request("runs/"+reverted["id"]+"/patch",status=404)
    original_patch = patch(reverted,1)
    assert b"+    return a + b" in original_patch
    h.stop()
    h.launch()
    assert patch(reverted,1)==original_patch
    patch(reverted,1,remote=h.USER,status=404)
    print("✓ Private first patch survives empty failed repair and host restart",flush=True)
    unchanged = verify("REV_REPAIR REV_NO_FIX REV_KEPT")
    assert usage(unchanged) == "lead,review,repair,recheck"
    first, second = unchanged["delivery"]["rounds"]
    assert first["tree"] == second["tree"] and second["verdict"] == "approved"
    # Words are no verdict. REV is asked once in its session, looks once more,
    # and then the person decides. No round is counted and DEV does nothing.
    for marker, choices in (("REV_INVALID",("accept",)), ("REV_EMPTY",("again","stop"))):
        result = verify(marker,"blocked",selection=claude,reviewer=codex)
        for n, choice in enumerate(choices, 1):
            assert result["diff"] and result["verification"] and "Looks good" not in result["question"]
            receipt, = result["delivery"]["rounds"]
            asked = result["delivery"]["escalations"][-1]
            assert "verdict" not in receipt and (asked["step"],asked["accept"],asked["round"])==("review",True,1)
            assert usage(result)=="lead"+",review,review"*n
            request("runs/"+result["id"]+"/escalation",{"choice":choice,"round":1})
            if choice!="stop":
                result = wait(result,"verified" if choice=="accept" else "blocked")
        result = next(r for r in request("state?conversation="+result["conversation_id"])["runs"] if r["id"]==result["id"])
        receipt, = result["delivery"]["rounds"]
        if choices==("accept",):
            assert receipt["verdict"]=="approved" and receipt["accepted"] and "you accepted" in result["progress"]
        else:
            assert result["delivery"]["stage"]=="blocked" and "verdict" not in receipt
    request(url,{**team,"verify":"exit 23"})
    failed = verify("Review an example failed check EXAMPLE_RED_CHECK","blocked",selection=claude)
    receipt, = failed["delivery"]["rounds"]
    assert usage(failed)=="lead,review" and receipt["check"]=="failed" and receipt["verdict"]=="stalled"
    request(url,{**team, "verify":"example-missing-verification-command"})
    unavailable = retry_unavailable_check(h, launch("Review an example unavailable check", selection=claude))
    receipt, = unavailable["delivery"]["rounds"]
    assert receipt["check"] == "unavailable" and receipt["verdict"] == "approved", receipt
    assert "Cannot" in receipt["verification"] and usage(unavailable) == "lead,review"
    assert sql(f"SELECT tries FROM runs WHERE parent_run='{unavailable['id']}' AND step='check'") == "3"
    request(url,team)
    print("✓ Repaired and rechecked or escalated after one fix, unmarked reviews left to the person and red checks blocked",flush=True)

    exercise_roles(h,project)
    # Keep a scope snapshot while the roadmap and live conversation both change.
    decision = request(url+"/decisions",{"body":"Use exact decimals"})["id"]
    feature = request(url+"/features",{"title":"Repair calculator","status":"next","criteria":"include decimals","decisions":[decision]})["id"]
    spec = {"feature_id":feature,"title":"Addition spec","kind":"spec","body":"original-spec-508"}
    doc = request(url+"/docs",spec)["id"]
    prior = wait(request(runs,{"kind":"ask","prompt":"do not leak prior chat","feature_id":feature}),"complete")
    scoped = launch("REV_SCOPE REV_DECISION hold for steering",conversation_id=prior["conversation_id"])
    h.await_input(scoped)
    path = "runs/"+scoped["id"]+"/steer"
    request(url+"/docs",{**spec,"id":doc,"revision":1,"body":"edited-spec-733"})
    for text in ("reject this steering","Use euros","round to cents and finish now"):
        request(path,{**h.update(text),"stage":"development"})
    report = wait(scoped,"verified")
    scope = report["delivery"]["scope"]
    assert "original-spec-508" in scope and "edited-spec-733" not in scope and "Use exact decimals" in scope
    assert [i["status"] for i in report["inputs"]]==["accepted"]*3
    request(url+"/docs",{**spec,"id":doc,"revision":2,"body":"x"*32769})
    # A spec too long for the prompts is named there and given to REV as a file.
    long = wait(request(runs,{**body,"feature_id":feature}),"verified")
    assert "Read it before relying on this scope: scope/spec-" in long["delivery"]["scope"] and "xxxx" not in long["delivery"]["scope"]
    request(url+"/docs",{**spec,"id":doc,"revision":3,"body":"edited-spec-733"})
    fresh = wait(h.cli("run",pid,"sprint","Check the calculator","--feature",feature,"--review",
                       "--provider","claude","--review-provider","codex"),"verified")
    assert "edited-spec-733" in fresh["delivery"]["scope"]
    assert "original-spec-508" in request("state?review="+scoped["id"])["runs"][-1]["delivery"]["scope"]

    repair = launch("REV_REPAIR_STEER REV_REPAIR_UPDATE REV_DECISION")
    h.await_input(repair)
    path = "runs/"+repair["id"]+"/steer"
    original = {**h.update("Keep the decimal behavior"),"stage":"development"}
    request(path,original)
    h.await_input(repair,lambda r:r["delivery"]["stage"]=="repair" and r["input_open"])
    assert request(path,original)["status"]=="accepted"
    request(path,{**h.update("reject old stage"),"stage":"development"},status=409)
    request(path,{**h.update("include fractions and finish now"),"stage":"repair"})
    result = wait(repair,"verified")
    assert [(i["stage"],i["provider"],i["status"]) for i in result["inputs"]]==[
        ("development","codex","accepted"),("repair","codex","accepted")]
    # DEV repaired in its own conversation, and the chat goes on there. Another model reads the history.
    goes_on = verify("require resume",conversation_id=repair["conversation_id"],reviewer=None)
    assert goes_on["context_stats"]["resumed"]
    continuation = wait(request(runs,{"kind":"ask","prompt":"require fresh. repeat context","selection":claude,
                                       "conversation_id":repair["conversation_id"]}),"complete")
    assert "include fractions" in continuation["answer"] and "addition regression test" in continuation["answer"]
    assert "calculator.py adds both inputs" not in continuation["answer"]
    print("✓ Frozen specs, scoped accepted input on both DEV turns, stale steering, CLI and clean history",flush=True)

    h.ask_after(pid,2)
    repair = launch("REV_REPAIR_STEER")
    h.await_input(repair,lambda r:r["delivery"]["stage"]=="repair" and r["input_open"])
    request("runs/"+repair["id"]+"/steer",{**h.update("Add a negative regression case and finish now"),"stage":"repair"})
    unresolved = stop(wait(repair,"blocked"),2)
    assert usage(unresolved)=="lead,review,repair,recheck"
    last = unresolved["delivery"]["rounds"][-1]
    assert last["verdict"]=="changes_requested" and "negative" in last["findings"][0]["body"]

    busy = [request(runs,{"kind":"ask","prompt":"Long running","selection":codex}) for _ in range(2)]
    for occupied in busy:
        h.await_input(occupied)
    queued = launch("Fix arithmetic",feature_id=feature)
    decision = request(url+"/decisions",{"body":"New rule while queued","supersedes":decision})["id"]
    for occupied in busy:
        request("runs/"+occupied["id"]+"/cancel",{})
        wait(occupied,"cancelled")
    done = wait(queued,"verified")
    assert usage(done)=="lead,review"
    assert sql(f"SELECT '{decision}'=ANY(session_decisions) FROM runs WHERE id='{done['id']}'")=="t"
    assert "Use exact decimals" in done["delivery"]["scope"] and "New rule while queued" not in done["delivery"]["scope"]
    h.ask_after(pid,5)
    print("✓ Material repair update stays blocking and queued DEV takes current decisions without rewriting the launch receipt",flush=True)

    def preset(role):
        return {"role":role,**codex,"fallback":{"provider":"claude","model":"sonnet","allow_unknown":True}}

    setting = {"workload":"big"}
    request(url+"/presets",preset("REV"))
    switched = verify("REV_RESERVE REV_REPAIR",selection=claude,reviewer=setting)
    rounds = switched["delivery"]["rounds"]
    assert [r["reviewer"]["provider"] for r in rounds]==["codex","claude"] and rounds[1]["route_reason"]
    assert [u["role"] for u in request("models")["recent"][:4]]==["REV","DEV","REV","DEV"]
    sql("UPDATE rate_windows SET reset_at=1 WHERE minutes=10080")
    request(url+"/presets",preset("DEV"))
    repair = verify("REV_REPAIR second meter",selection=setting)
    assert repair["provider"]=="codex" and repair["delivery"]["repairer"]["provider"]=="claude"
    assert repair["delivery"]["repair_route_reason"]
    blocked = verify("report usage, high usage","blocked",selection=claude,reviewer=setting)
    assert usage(blocked)=="lead" and blocked["delivery"]["rounds"][0]["check"]=="passed"
    sql("UPDATE rate_windows SET reset_at=1")
    for role in ("REV","DEV"):
        request(url+"/presets",{"role":role,"workload":"big","provider":"codex"})
    # Saturate progress, then report a high allowance in a different window
    # to the final event. A controlled REV dispatch must see the high reading.
    request(url+"/presets",{"role":"REV",**claude,"fallback":{"provider":"codex","model":"standard"}})
    pressured = verify("REV_BURST",selection=claude,reviewer={"workload":"medium"})
    assert pressured["delivery"]["rounds"][0]["reviewer"]["provider"]=="codex"
    assert sql("SELECT used FROM rate_windows WHERE login='local' AND provider='claude' AND minutes=300")=="94"
    sql("UPDATE rate_windows SET reset_at=1")
    sql("""CREATE FUNCTION reject_reading() RETURNS trigger LANGUAGE plpgsql AS $$
              BEGIN RAISE EXCEPTION 'fixture failure'; END $$;
           CREATE TRIGGER reject_reading BEFORE INSERT ON rate_windows
           FOR EACH ROW EXECUTE FUNCTION reject_reading();""")
    try:
        withheld = verify("report usage, high usage","blocked",selection=claude,reviewer={"workload":"medium"})
        assert usage(withheld)=="lead" and withheld["diff"] and withheld["verification"]
        assert "usage" in withheld["progress"].lower()
    finally:
        sql("DROP TRIGGER reject_reading ON rate_windows; DROP FUNCTION reject_reading()")
    request(url+"/presets",{"role":"REV","workload":"medium","provider":"codex"})
    print("✓ Reserve decisions re-evaluated for REV and DEV, including the final re-review",flush=True)

    script = h.CHECK+"\ntouch checking\nsleep 3\nrm checking"
    request(url,{**team,"verify":script})
    # A decision the person retires, replaces or adds while the check runs.
    sql(f"""INSERT INTO decisions(project_id,author,body,status,memory,impact)
            SELECT '{pid}','local','Receipt policy '||n||'.','active',true,n/25.0
            FROM generate_series(1,20) n""")
    active = launch("REV_CURRENT_DECISIONS",kind="build",selection=claude)
    kept = h.state / "kept-builds"
    h.await_input(active, lambda r:r["delivery"]["stage"]=="checking" and any(kept.glob("*/*/checkout/checking")))
    assert sql(f"SELECT '{decision}'=ANY(session_decisions) FROM runs WHERE id='{active['id']}'")=="t"
    request(url+"/decisions",{"body":"Updated decimal handling","supersedes":decision})
    request(url+"/decisions",{"body":"Use cents on receipts"})
    first = sql(f"SELECT id FROM decisions WHERE project_id='{pid}' AND body='Receipt policy 1.'")
    request(f"entries/{first}/retire",{"revision":1})
    assert sql(f"""SELECT d.status FROM decisions d JOIN runs r ON d.id=ANY(r.session_decisions)
                   WHERE r.id='{active['id']}' AND d.body='Receipt policy 1.'""")=="obsolete"
    env = next(e for e in request(url+"/environments")["environments"] if e["active"])
    request(url+"/environments",{"action":"configure","id":env["id"],"revision":env["settings_revision"],
                                "verify":script,"packs":env["packs"],"live_drive":"echo unused","activate":True})
    checked = wait(active,"verified")
    assert usage(checked)=="lead,review" and checked["delivery"]["rounds"][0]["check"]=="passed"
    request(url,team)
    print("✓ Replacing and adding decisions during the saved check passes current decisions on to REV",flush=True)

    for case in ("cancel", "restart", "target", "candidate"):
        delayed = launch("REV_DELAY" if case == "candidate" else "REV_WAIT",selection=claude)
        run = during(delayed,"review")
        assert run["diff"] and run["verification"] and not run["input_open"]
        closed = request("runs/"+delayed["id"]+"/steer",h.update("Too late"),status=409)
        assert "cannot take live updates" in closed["error"]
        if case == "cancel":
            request("runs/"+delayed["id"]+"/cancel",{},remote=h.USER,status=409)
            request("runs/"+delayed["id"]+"/cancel",{})
        if case == "restart":
            h.stop()
            h.launch()
            # The review is a step: it runs again as the same round.
            again = during(delayed,"review")
            assert again["status"]=="running" and len(again["delivery"]["rounds"])==1
            assert sql(f"SELECT restarts FROM runs WHERE parent_run='{delayed['id']}' AND step='review'")=="1"
            request("runs/"+delayed["id"]+"/cancel",{})
        if case == "target":
            request(url,{**team,"verify":"exit 13"})
            request(url,team)
        if case == "candidate":
            # Simulate an out-of-band edit after capture, within this fixture only.
            path = Path(run["worktree"])
            assert path.parent == h.state/"worktrees"
            (path/"calculator.py").write_text("changed after capture")
            done = wait(delayed,"verified")
            assert done["diff"] == run["diff"] and done["verification"] == run["verification"]
            assert done["delivery"]["stage"] == "approved"
            assert (path/"calculator.py").read_text() == "changed after capture"
            continue
        stale = wait(delayed,"cancelled" if case in ("cancel","restart") else "blocked")
        assert stale["diff"]==run["diff"] and stale["verification"]==run["verification"]
        assert stale["delivery"]["stage"]!="approved"
    print("✓ Review keeps its saved evidence after a restart or a checkout edit. Target changes still stop it",flush=True)

    # A paired dev runner, invoked by the local fixture only. Changing its
    # registration during REV must invalidate the result even under the same ID.
    registration = {"name":"Fixture dev","kind":"tailscale","platform":"linux",
                    "address":"devbox","runner":"runner-fixture"}
    endpoint = url+"/environments"
    remote = request(endpoint,{"action":"register","machine":registration})["id"]
    config = h.state/"dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)
    subprocess.run(["scripts/subfloor-dev-runner","--pair",remote],
                   env={"PATH":os.environ["PATH"],"HOME":str(h.state/"dev-home")},check=True)
    env = next(e for e in request(endpoint)["environments"] if e["id"]==remote)
    request(endpoint,{"action":"configure","id":remote,"revision":env["settings_revision"],
                      "verify":h.CHECK+"\ntest -d .git\necho fixture-remote","packs":["linux"],"activate":True})
    import testbox
    assert testbox.designate(h, "devbox") == remote
    reviewed = verify("REV_REPAIR",selection=claude,reviewer=codex)
    assert all("fixture-remote" in r["verification"] for r in reviewed["delivery"]["rounds"])
    active = launch("REV_DELAY",selection=claude)
    assert during(active,"review")["machine_id"]==remote
    request("machines/"+remote,{"revision":1,"registration":{**registration,"address":"offline"}},status=409)
    request("machines/"+remote,{"revision":1,"registration":{**registration,"name":"Renamed guest"}})
    assert "fixture-remote" in wait(active,"verified")["verification"]
    active = launch("REV_WAIT",selection=claude)
    during(active,"review")
    request("machines/"+remote,{"revision":1,"registration":{**registration,"runner":"another-runner"}})
    assert wait(active,"blocked")["delivery"]["stage"]!="approved"
    request(url,team)
    print("✓ A rename leaves the run alone; a changed runner still invalidates it",flush=True)

    # No clock ends a step. One that shows nothing for a while says so in its
    # chat and goes on; a person can stop it, keeping what came before.
    h.stop()
    h.env["SF_TIMEOUT"]="1"
    h.launch()
    request(url,{**team,"verify":h.CHECK+"\nsleep 5"})
    silent = launch("REV_WAIT",selection=claude)
    during(silent,"review")
    def read():
        return next(r for r in request("state?conversation="+silent["conversation_id"])["runs"] if r["id"]==silent["id"])
    row = until(lambda: "Nothing new for" in (row := read())["progress"] and row, read)
    assert row["status"]=="running" and row["progress"].endswith("Still running."), row
    first, = row["delivery"]["rounds"]
    assert first["check"]=="passed" and row["diff"] and first["tree"] in row["verification"]
    request("runs/"+silent["id"]+"/cancel",{})
    wait(silent,"cancelled")
    request(url,team)
    print("✓ A check and a silent REV turn outlast every former limit; the chat says how long it has been quiet",flush=True)
    h.stop()
    h.env["SF_TIMEOUT"]="40"
    h.launch()

    profile = Path(request("connections/profile",{"login":h.USER})["home"])
    assert profile.parent == h.state/"profiles"
    (profile/"connected").unlink(missing_ok=True)

    def guest_state(turn,stage):
        request("state?review="+turn["id"],status=404)
        def there():
            row = request("state?review="+turn["id"],remote=h.USER)["runs"][-1]
            return (row["status"]==stage or (row["delivery"]["stage"]==stage and row["delivery"]["rounds"][-1]["reviewer"])) and row
        return until(there, stage)

    def guest(prompt,stage,**extra):
        turn = request(runs,{**body,"selection":claude,"reviewer":codex,"prompt":prompt,**extra},remote=h.USER)
        return guest_state(turn,stage)

    missing = guest("REV_GUEST","blocked")
    assert missing["diff"] and "profile" in missing["progress"] and usage(missing)=="lead"
    (profile/"connected").touch()
    request(url,{**team,"verify":h.CHECK+"\nsleep 2"})
    checking=guest("REV_GUEST","checking",kind="build")
    (profile/"connected").unlink()
    disconnected=guest_state(checking,"blocked")
    first,=disconnected["delivery"]["rounds"]
    assert first["check"]=="passed" and not first["reviewer"] and not first.get("verdict")
    assert "profile" in disconnected["progress"] and usage(disconnected)=="lead"
    (profile/"connected").touch()
    request(url,team)
    # Readable, not told: a member's reviewed work is given that member's
    # decisions, at launch and at each fresh step, and none of the owner's.
    request(url+"/decisions",{"body":"Guest keeps its own counsel"},remote=h.USER)
    approved = guest("REV_GUEST","verified")
    assert approved["delivery"]["stage"]=="approved"
    assert "Guest keeps its own counsel" in approved["delivery"]["scope"]
    assert "New rule while queued" not in approved["delivery"]["scope"]
    guest_review = guest("REV_GUEST REV_REPAIR","verified")
    assert b"+    return a + b" in patch(guest_review,1,remote=h.USER)
    patch(guest_review,1,status=404)
    active = guest("REV_GUEST REV_WAIT","review")
    request(url+"/members",{"login":h.USER,"role":"remove"})
    until(lambda: sql(f"SELECT status FROM runs WHERE id='{active['id']}'")=="cancelled", lambda: active)
    request("state?review="+active["id"],remote=h.USER,status=403)
    patch(guest_review,1,remote=h.USER,status=403)
    print("✓ Absent REV login, operator profile, private evidence and revocation",flush=True)
    context_integrity.stopped_delivery(h, project)


def exercise_roles(h, project):
    """Exact short, full and bounded delivery through both fixture providers."""
    request, wait, sql = h.request, h.wait_for, h.sql
    pid = project["id"]
    url = f"projects/{pid}"
    runs = url+"/runs"
    team = {**project, "mode":"small"}
    request(url,team)
    codex = {"provider":"codex","workload":"big","model":"standard"}
    claude = {"provider":"claude","workload":"medium","model":"sonnet","effort":"high"}
    body = {"kind":"sprint","selection":claude,"reviewer":codex,"planner":claude}
    quick = {"kind":"build","planner":None}

    def launch(prompt, **extra):
        return request(runs,{**body,"prompt":prompt,**extra})

    def verify(prompt, status="verified", **extra):
        return wait(launch(prompt,**extra),status)

    def usage(row):
        return sql(f"""SELECT string_agg(step,',' ORDER BY recorded_at)
                      FROM model_usage WHERE run_id='{row['id']}'""")

    def count(row,table):
        return int(sql(f"SELECT count(*) FROM {table} WHERE run_id='{row['id']}'"))

    full_prompt="REV_REPAIR REV_HIGH REV_LOW PLN_ESTIMATE"
    key=str(uuid.uuid4())
    full=verify(full_prompt,request_id=key,repairs=1)
    d=full["delivery"]
    assert d["stage"]=="concluded" and d["plan"]["estimate_minutes"]==[2,5]
    assert "timeout_seconds" not in d and "timeout_seconds" not in request("state")
    assert usage(full)=="plan,lead,review,repair,recheck,conclusion"
    assert sql(f"""SELECT bool_and(calls ?& array['read','search','edit','run','app'])
                   FROM model_usage WHERE run_id='{full['id']}'""")=="t"
    assert [r["role"] for r in request("models")["recent"][:6]]==["PLN","REV","DEV","REV","DEV","PLN"]
    first,last=d["rounds"]
    assert [x["severity"] for x in first["findings"]]==["low","medium","high"]
    assert first["flags"]==last["flags"] and len(last["flags"])==1
    assert first["tree"]!=last["tree"] and last["verdict"]=="approved"
    assert d["conclusion"]["spec_id"] and d["conclusion"]["doc_id"] and d["conclusion"]["summary"]
    assert count(full,"delivery_flags")==count(full,"delivery_documents")==1
    summary=next(r for r in request("state?project="+pid)["sprints"] if r["id"]==full["id"])["delivery"]
    assert "spec" not in summary["plan"] and "summary" not in summary["conclusion"]
    assert launch(full_prompt,request_id=key,repairs=1)["id"]==full["id"]
    for change in ({"repairs":0},{"planner":codex},{"live_drive":True}):
        request(runs,{**body,"prompt":full_prompt,"request_id":key,"repairs":1,**change},status=409)
    cli=wait(h.cli("run",pid,"sprint","PLN_BAD_ESTIMATE","--plan","--plan-provider","codex",
                   "--review-provider","claude","--provider","claude","--model","sonnet","--repairs","0"),"verified")
    assert cli["delivery"]["repairs"]==0 and "estimate_minutes" not in cli["delivery"]["plan"]
    assert usage(cli)=="plan,lead,review,conclusion"
    resumed=wait(request(runs,{"kind":"sprint","prompt":"require resume","conversation_id":cli["conversation_id"],
                               "selection":claude}),"verified")
    assert resumed["context_stats"]["resumed"]
    print("✓ PLN feasibility, grouped fixes, shared low flags, estimate, private conclusion and preset attribution",flush=True)

    for marker in ("PLN_IMPOSSIBLE","PLN_INVALID"):
        blocked=verify(marker,"blocked")
        assert usage(blocked)==("plan" if marker=="PLN_IMPOSSIBLE" else "plan,plan")
        assert not blocked["delivery"]["rounds"] and not count(blocked,"delivery_documents")
    # Without a spec there is nothing to accept.
    assert blocked["delivery"]["escalations"][-1]=={"round":0,"objections":"","rewrite":False,"step":"plan"}
    request("runs/"+blocked["id"]+"/escalation",{"choice":"accept","round":0},status=400)
    bad=verify("PLN_BAD_DOCS","blocked")
    assert usage(bad)=="plan,lead,review,conclusion,conclusion"
    assert not count(bad,"delivery_documents") and not bad["delivery"]["conclusion"]
    assert bad["delivery"]["rounds"][0]["verdict"]=="approved" and bad["diff"] and bad["verification"]
    # The summary was kept; the person takes it as it is.
    request("runs/"+bad["id"]+"/escalation",{"choice":"accept","round":1})
    bad=wait(bad,"verified")
    assert usage(bad)=="plan,lead,review,conclusion,conclusion"
    assert bad["delivery"]["conclusion"]["summary"]=="Partial" and count(bad,"delivery_documents")==1
    waiting=launch("PLN_WAIT_DOCS")
    in_close=h.await_input(waiting,lambda r:r["delivery"]["stage"]=="concluding")
    assert in_close["delivery"]["rounds"][0]["verdict"]=="approved"
    request(f"runs/{waiting['id']}/cancel",{})
    cancelled=wait(waiting,"cancelled")
    assert not count(cancelled,"delivery_documents") and cancelled["diff"]
    for marker,verdict,status in (("REV_STALL","stalled","blocked"),("REV_FAIL","failed","failed")):
        result=verify(marker,status,repairs=1)
        assert usage(result)=="plan,lead,review"
        assert result["delivery"]["stage"]==verdict and result["delivery"]["rounds"][0]["verdict"]==verdict
        assert not count(result,"delivery_documents")
    print("✓ No DEV after infeasible planning, no documents after cancellation or invalid close, explicit early REV stall and failure",flush=True)

    low=verify("REV_LOW",repairs=1,**quick)
    assert usage(low)=="lead,review" and count(low,"delivery_flags")==1 and not count(low,"delivery_documents")
    # sc review changes needs a finding that DEV can fix now, and says so.
    uncertain=verify("REV_LOW_ONLY_FIX","blocked",repairs=1,**quick)
    assert usage(uncertain)=="lead,review,review" and not count(uncertain,"delivery_flags")
    assert uncertain["delivery"]["escalations"][-1]["step"]=="review"
    zero=verify("REV_REPAIR","blocked",repairs=0,**quick)
    assert usage(zero)=="lead,review" and zero["delivery"]["stage"]=="changes_requested"
    stalled=verify("REV_REPAIR REV_NO_FIX","blocked",repairs=1,**quick)
    assert usage(stalled)=="lead,review,repair,recheck" and stalled["delivery"]["stage"]=="stalled"
    twice=verify("REV_TWO",repairs=1,**quick)
    assert usage(twice)=="lead,review,repair,recheck,repair2,recheck2"
    assert len({r["tree"] for r in twice["delivery"]["rounds"]})==3
    for i in [1,2,3]:
        patch=request("runs/"+twice["id"]+f"/patch?round={i}",raw=True)[1]
        assert (b"test_add.py" in patch)==(i>=2) and (b"test_second.py" in patch)==(i==3)
    print("✓ Low-only unlikely issue flagged without churn, zero, one and two authorized follow-up pairs bounded",flush=True)

    # Each DEV step also files a decision and opens a flag. The request that
    # launched the work is not the person's words, so a step before any live
    # update files nothing. Its other record writes are as they were.
    (Path(h.env["CODEX_HOME"])/"submit.json").write_text(json.dumps([
        {"body":"Round totals to cents in every step."},
        {"action":"open_flag","title":"Step flag","body":"Filed from a step of reviewed work."}]))
    filed=lambda: sql(f"""SELECT count(*)||' '||coalesce(string_agg(DISTINCT e.owner||' '||e.status||' '||(e.sources->0->>'message' LIKE 'input:%'),','),'')
                          FROM entries e WHERE e.project_id='{pid}' AND e.body='Round totals to cents in every step.'""")
    flagged=lambda: int(sql(f"SELECT count(*) FROM flags WHERE project_id='{pid}' AND title='Step flag'"))
    steered=launch("REV_REPAIR_STEER REV_TWO DECIDE_SUBMIT",selection=codex,reviewer=claude,repairs=1,**quick)
    path=f"runs/{steered['id']}/steer"
    pending=None
    for n in (2,3):
        h.await_input(steered,lambda r: r["input_open"] and r["delivery"]["stage"]=="repair" and len(r["delivery"]["rounds"])==n-1)
        if n==2:
            assert filed()=="0" and flagged()>=1, (filed(), flagged())
        if pending:
            assert request(path,pending)["status"]=="accepted"
        # Without a round an update means the first repair; later ones name theirs.
        for extra in ({"round":n-1},) if n==2 else ({},{"round":n-1}):
            request(path,{**h.update("stale repair"),"stage":"repair",**extra},status=409)
        pending={**h.update(f"Correction for round {n} and finish now"),"stage":"repair","round":n}
        request(path,pending)
    result=wait(steered,"verified")
    assert [(i["round"],i["provider"],i["status"]) for i in result["inputs"]]==[(2,"codex","accepted"),(3,"codex","accepted")]
    print("✓ Repair steering reaches only its intended DEV round and retains accepted retry receipts",flush=True)
    # After a live update the step's decision is the person's, in force, with that update as its evidence.
    filings,_,state=filed().partition(" ")
    assert int(filings)>=1 and state=="local active true" and flagged()>=1, (filed(), flagged())
    assert int(sql(f"SELECT count(*) FROM run_record_writes WHERE run_id='{steered['id']}' AND kind='flag'"))>=1
    assert sql(f"""SELECT count(*) FROM run_record_writes w JOIN decisions d ON d.id=w.item_id
                   WHERE w.run_id='{steered['id']}' AND w.kind='decision' AND w.action='noted' AND w.title='Decision recorded'""")==filings
    assert sql(f"""SELECT count(*) FROM entry_jobs j JOIN decisions d ON d.id=j.entry_id
                   WHERE j.run_id='{steered['id']}' AND j.why='filed' AND j.finished_at IS NULL""")==filings
    print("✓ A DEV step files a decision only after the person's live update, and opens flags as before",flush=True)

    request(url,{**team,"verify":"test -f test_add.py"})
    repaired=verify("REV_REPAIR")
    assert [r["check"] for r in repaired["delivery"]["rounds"]]==["failed","passed"]
    rejected=verify("REV_LOW","blocked",**quick)
    # sc review approve is refused on a red check it does not explain, and so is accepting it unread.
    assert usage(rejected)=="lead,review,review" and "verdict" not in rejected["delivery"]["rounds"][0]
    assert not rejected["delivery"]["escalations"][-1].get("accept") and not rejected["git_handoff"]
    request("runs/"+rejected["id"]+"/escalation",{"choice":"accept","round":1},status=400)
    for script in ("example-missing-command", "+", "echo changed > calculator.py"):
        request(url,{**team,"verify":script})
        unavailable=retry_unavailable_check(h, launch("Unusable command",**quick))
        assert usage(unavailable)=="lead,review"
        assert unavailable["delivery"]["rounds"][0]["check"]=="unavailable"
    print("✓ REV judges unavailable checks and still requires a reason to approve a red check",flush=True)

    request(url,{**team,"verify":"grep 'a - b' calculator.py"})
    for lead in (codex,claude):
        same=verify("Preserve subtraction REV_UNCHANGED",reviewer=lead,**quick)
        assert not same["diff"] and not same["delivery"]["rounds"][0]["has_patch"]
        assert usage(same)=="lead,review" and same["delivery"]["rounds"][0]["verdict"]=="approved"
    request(url,team)
    binary=verify("REV_BINARY",**quick)
    assert "GIT binary patch" in binary["diff"] and binary["delivery"]["rounds"][0]["binary_omitted"]
    print("✓ Both providers can approve no-op work, binary data excluded from prompt and retained in download",flush=True)

    # The planner's latest limit may change both the initial lead and the
    # conclusion, even when they share a provider preset.
    for role in ("DEV","PLN"):
        request(url+"/presets",{"role":role,**codex,"fallback":{"provider":"claude","model":"sonnet","allow_unknown":True}})
    routed=verify("REV_RESERVE",selection={"workload":"big"},planner={"workload":"big"},reviewer=claude)
    assert routed["delivery"]["plan"]["planner"]["provider"]=="codex"
    assert routed["provider"]=="claude" and routed["route_reason"]
    assert routed["delivery"]["conclusion"]["planner"]["provider"]=="claude"
    assert routed["delivery"]["conclusion"]["route_reason"]
    sql("UPDATE rate_windows SET reset_at=1")
    for role in ("DEV","PLN"):
        request(url+"/presets",{"role":role,"workload":"big","provider":"codex"})
    suspended=launch("PLN_WAIT_DOCS")
    h.await_input(suspended,lambda r:r["delivery"]["stage"]=="concluding")
    h.stop()
    h.launch()
    # The conclusion is a step of its own: a restart queues it again, and
    # nothing it did not finish is recorded.
    resumed=h.await_input(suspended,lambda r:r["delivery"]["stage"]=="concluding")
    assert resumed["status"]=="running"
    assert sql(f"SELECT restarts FROM runs WHERE parent_run='{suspended['id']}' AND step='conclude'")=="1"
    request(f"runs/{suspended['id']}/cancel",{})
    interrupted=wait(suspended,"cancelled")
    assert usage(interrupted)==usage(cancelled)=="plan,lead,review"
    assert count(interrupted,"delivery_documents")==0 and interrupted["diff"]
    print("✓ PLN reserve updates reroute DEV and conclusion, an interrupted close resumes, a cancelled one is never replayed",flush=True)

    # A test image is enough for the integrity check. tests/drive.py separately
    # captures a real browser screenshot and exercises the paired runner.
    import drive
    png="iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII="
    def configure(script, check=h.CHECK):
        target=next(e for e in request(url+"/environments")["environments"] if e["id"]==project["machine_id"])
        request(url+"/environments",{"action":"configure","id":target["id"],"revision":target["settings_revision"],
                                      "verify":check,"live_drive":script,"activate":True,"packs":[]})
    configure(drive.HTTP + f'echo {png} | base64 -d > "$SF_PROOF_DIR/answer.png"\n')
    turn=launch("REV_DRIVE REV_DELAY REV_REPAIR",live_drive=True,**quick)
    h.await_input(turn,lambda r:r["delivery"]["stage"]=="review")
    time.sleep(.35)
    sql(f"UPDATE outputs SET bytes=bytes || 'x'::bytea WHERE run_id='{turn['id']}' AND drive_round=1")
    stale=wait(turn,"blocked")
    assert "proof" in stale["progress"].lower() and usage(stale)=="lead,review"
    assert len(stale["delivery"]["rounds"])==1 and not count(stale,"delivery_flags")
    configure("")
    print("✓ A changed proof blocks the pending grouped repair even when no low flags were proposed",flush=True)

    # An operator can use another seat and refresh while host verification
    # runs. The early availability check must not commit the eventual route.
    meter=Path(h.env["CODEX_HOME"])/"simulated-percent"
    assert meter.parent==h.state.parent/"fixture-codex-home"
    primary={"workload":"big"}
    preset={"role":"REV",**codex,"fallback":{"provider":"claude","model":"sonnet","allow_unknown":True}}
    default={"role":"REV","workload":"big","provider":"codex"}

    def refresh(percent):
        meter.write_text(str(percent))
        request("models/refresh",{})
        windows=request("models")["cache"]["data"]["windows"]
        assert any(w["provider"]=="codex" and w["minutes"]==300 and w["used"]==percent for w in windows)

    request(url+"/presets",preset)
    configure("",h.CHECK+"\nsleep 2")
    refresh(39)
    turn=launch("Verify the calculator",reviewer=primary,**quick)
    h.await_input(turn,lambda r:r["delivery"]["stage"]=="checking" and r["delivery"]["rounds"][0]["reviewer"])
    refresh(96)
    request(url+"/presets",default)  # Only new launches pick up the replacement.
    switched=wait(turn,"verified")
    first,=switched["delivery"]["rounds"]
    assert first["reviewer"]["provider"]=="claude" and "90%" in first["route_reason"], first
    actual=request("models")["recent"][0]
    assert actual["role"]=="REV" and actual["provider"]=="claude" and actual["route_reason"]==first["route_reason"]

    # A second-round check must be able to return to the primary as well.
    request(url+"/presets",preset)
    configure("",h.CHECK+"\nif test -f test_add.py; then sleep 2; fi")
    turn=launch("REV_REPAIR",reviewer=primary,**quick)
    h.await_input(turn,lambda r:r["delivery"]["stage"]=="checking" and len(r["delivery"]["rounds"])==2 and r["delivery"]["rounds"][1]["reviewer"])
    refresh(39)
    restored=wait(turn,"verified")
    first,last=restored["delivery"]["rounds"]
    assert first["reviewer"]["provider"]=="claude" and last["reviewer"]["provider"]=="codex"
    assert not last["route_reason"] and usage(restored)=="lead,review,repair,recheck"

    # No eligible reviewer after a live interaction. Keep the actual evidence,
    # including proof media, without a stale reviewer attribution or paid turn.
    configure(drive.HTTP + f'echo {png} | base64 -d > "$SF_PROOF_DIR/answer.png"\nsleep 1\n')
    turn=launch("report usage, high usage",reviewer=primary,live_drive=True,**quick)
    h.await_input(turn,lambda r:r["delivery"]["stage"]=="driving")
    refresh(90)
    held=wait(turn,"blocked")
    first,=held["delivery"]["rounds"]
    assert held["progress"].startswith("Every model of this preset") and usage(held)=="lead",held["progress"]
    assert not first["reviewer"] and not first.get("verdict") and first["check"]=="passed"
    assert held["diff"] and first["verification"] and first["drive"]["passed"]
    image,=first["drive"]["proofs"]
    assert request("outputs/"+image["id"],raw=True)[1].startswith(b"\x89PNG")

    configure("")
    manual=verify("Explicit override",reviewer=codex,**quick)
    first,=manual["delivery"]["rounds"]
    assert first["reviewer"]["provider"]=="codex" and not first["route_reason"]
    assert not manual["delivery"]["fallback"] and usage(manual)=="lead,review"
    request(url+"/presets",default)
    meter.unlink()
    sql("UPDATE rate_windows SET reset_at=1 WHERE login='local'")
    print("✓ REV rechecks capacity after slow checks and Live drive, keeps launch policy, preserves evidence when blocked and respects manual overrides",flush=True)
