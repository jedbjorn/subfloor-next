#!/usr/bin/env python3
"""Disposable PostgreSQL, repository, daemon and Codex process. No real account needed."""
from pathlib import Path
import http.client
import json
import os
import pty
import re
import getpass
import socket
import subprocess
import sys
import time
import uuid
import datetime
import suites
suites.note_files()
import scratch

ROOT = Path(__file__).resolve().parents[1]
os.chdir(ROOT)
OWNER = "admin@example.test"
USER = "operator@example.test"
HOST = "subfloor.example.ts.net"
# The isolated OpenCode fixture imports launch() without running main.
diagnostics_test = False
vault_test = False
git_push_test = False
boundary_test = False
private_test = False
pr_watch_test = False
git_status_test = False
merge_test = False
draft_pr_test = False
parallel_test = False
sprint_branch_test = False
worktrees_test = False
member_keys_test = False
release_test = False
teammates_test = False
# Called after every daemon start, e.g. to store fixture vault entries once.
ready = []
# Installed CLIs against scripted answers on loopback, never a real provider.
NATIVE = any(a.startswith("--native") for a in sys.argv[1:])
CHECK = "python3 -B -c 'from calculator import add; assert add(2, 3) == 5'"


def proxy_port():
    """The loopback port Tailscale Serve proxies to, as the server stored it."""
    return int((state / "proxy-port").read_text())


def owner_headers():
    """The local owner's proof, read like sf and the scripts do."""
    return {"authorization": "Bearer " + (state / "owner/token").read_text().strip()}


def request(path, data=None, *, status=200, remote=None, headers=None, raw=False, method=None, timeout=5):
    conn = http.client.HTTPConnection("127.0.0.1", proxy_port() if remote else port, timeout=timeout)
    hdr = {"content-type": "application/json"}
    if remote:
        # Serve always names the visiting device.
        hdr.update({"host": HOST, "tailscale-user-login": remote, "x-forwarded-for": "100.64.0.50"})
    elif (state / "owner/token").is_file():
        hdr.update(owner_headers())
    hdr.update(headers or {})
    conn.request(method or ("GET" if data is None else "POST"), "/api/" + path,
                 json.dumps(data) if data is not None else None, hdr)
    res = conn.getresponse()
    body = res.read()
    conn.close()
    assert res.status == status, (path, status, res.status, body[:300])
    if raw:
        return res.headers, body
    return json.loads(body)


def earlier_flow(on=True):
    """Launches from here on are sprints from before one sprint had one branch.
    They end the way they started: units one after another, or a pull request each."""
    if not on:
        sql("DROP TRIGGER earlier_flow ON runs; DROP FUNCTION earlier_flow()")
        return
    sql("""CREATE FUNCTION earlier_flow() RETURNS trigger LANGUAGE plpgsql AS
           $$ BEGIN NEW.delivery := NEW.delivery - 'flow'; RETURN NEW; END $$;
           CREATE TRIGGER earlier_flow BEFORE INSERT ON runs FOR EACH ROW
           WHEN (NEW.delivery IS NOT NULL) EXECUTE FUNCTION earlier_flow()""")


def wait_for(result, expected, project=None, timeout=30, limit=None):
    """With `limit`, `timeout` is how long the run may stand still: each new
    step starts it again, and `limit` ends the wait however much moves."""
    start, seen = time.monotonic(), None
    until = start + timeout
    while time.monotonic() < until:
        found = request(f"state?conversation={result['conversation_id']}" +
                        (f"&project={project}" if project else ""))
        for item in found["runs"]:
            if item["id"] == result["id"] and (item["status"] not in ("queued","running") or item["status"] == expected):
                assert item["status"] == expected, item
                return item
            if item["id"] == result["id"]:
                if limit and seen != (item["status"], item["progress"]):
                    until = min(time.monotonic() + timeout, start + limit)
                seen = item["status"], item["progress"]
        time.sleep(0.15)
    raise AssertionError(f"Run {result} did not reach {expected}: {seen}")


def ask_after(project_id, rounds):
    """Review rounds without approval before the operator is asked whether to go on."""
    data = request("state?project=" + project_id)
    before = data["delivery_defaults"]
    own = {part: before[part] for part, source in before["sources"].items() if source == "project"}
    request(f"projects/{project_id}/delivery-defaults", {"project": project_id, "user": data["user"],
            "expected": before, "defaults": {**own, "review_rounds": rounds}})


def await_input(turn, condition=lambda item: item["input_open"], timeout=15):
    until=time.monotonic()+timeout
    while time.monotonic()<until:
        history=request("state?conversation="+turn["conversation_id"])["runs"]
        row=next(item for item in history if item["id"]==turn["id"])
        if condition(row):
            return row
        if row["status"] not in ("queued","running"):
            break
        time.sleep(.05)
    raise AssertionError(row)


def update(body):
    return {"body":body, "id":str(uuid.uuid4())}


def cli(*args):
    return json.loads(subprocess.check_output(["scripts/subfloor","cli",*args],env=env))


def concurrent_steering(url):
    """Three live adapters. No other turn should need to move to deliver an update."""
    import opencode
    request(url + "/team", {"mode": "large"})
    turns = {}
    sent = {}
    for pick in (opencode.CODEX, {"provider": "claude", "workload": "medium", "model": "sonnet"}, opencode.DEV):
        name = pick["provider"]
        turn = request(url + "/runs", {"kind": "ask", "prompt": "Long running hold for steering", "selection": pick})
        row = await_input(turn, lambda r: r["input_open"] and r["live_message"])
        assert row["provider"] == name
        turns[name] = turn
        sent[name] = []

    for name in ("claude", "opencode", "codex"):
        turn = turns[name]
        path = f"runs/{turn['id']}/steer"
        first, second = update(name + " first"), update(name + " second")
        sent[name] = [first, second]
        request(path, first)
        # Codex deliberately holds the acknowledgement of its first update.
        # OpenCode confirms a redirect only when its matching prompt ends.
        if name != "claude":
            await_input(turn, lambda r: [i["status"] for i in r["inputs"]] == ["sending"])
        request(path, second)
        if name == "codex":
            await_input(turn, lambda r: [i["status"] for i in r["inputs"]] == ["sending", "pending"])
            (Path(env["CODEX_HOME"]) / "ack-first").touch()
        expected = ["accepted", "sending" if name == "opencode" else "accepted"]
        await_input(turn, lambda r: r["input_open"] and [i["status"] for i in r["inputs"]] == expected)
        assert request(path, first)["status"] == "accepted"
        for other, active in turns.items():
            row = await_input(active)
            assert [i["id"] for i in row["inputs"]] == [i["id"] for i in sent[other]]

    for name, turn in turns.items():
        last = update(name + " finish now")
        request(f"runs/{turn['id']}/steer", last)
        row = wait_for(turn, "complete")
        messages = sent[name] + [last]
        assert row["answer"].endswith("Applied " + " / ".join(m["body"] for m in messages)), row
        assert [i["id"] for i in row["inputs"]] == [m["id"] for m in messages]
        assert all(i["status"] == "accepted" and i["accepted_at"] for i in row["inputs"])
    request(url + "/team", {"mode": "solo"})
    print("✓ Concurrent Codex, Claude and OpenCode turns take only their own ordered updates, even between waits", flush=True)


def steering_interrupt(url):
    """Cancel at known points on either side of the interrupt handshake."""
    import attach
    for selection in (attach.CLAUDE, attach.OPENCODE):
        for phase in ("reject interrupt", "hold interrupt", "hold acknowledgement"):
            prompt = "Long running hold for steering " + phase
            turn = request(url + "/runs", {"kind": "ask", "prompt": prompt, "selection": selection})
            await_input(turn)
            path = "runs/" + turn["id"]
            file = attach.put(sys.modules[__name__], url + "/files?name=correction.txt", b"correction")
            item = {**update("hold acknowledgement"), "files": [file["id"]]}
            request(path + "/steer", item)
            copies = state / "asides" / turn["conversation_id"] / ".subfloor-outputs" / "files"
            dispatched = phase == "hold acknowledgement"
            if phase == "reject interrupt":
                # The answer won the race. It stands, and a turn of its own
                # brings the update.
                result = wait_for(turn, "complete")
                assert result["answer"].count("\n\n") == 1, result
            else:
                marker = "Correction received" if dispatched else "Interrupt received"
                row = await_input(turn, lambda r: marker in r["live_message"])
                assert row["inputs"][0]["status"] == ("sending" if dispatched else "pending")
                assert (copies / "correction.txt").exists() == dispatched
                request(path + "/cancel", {})
                result = wait_for(turn, "cancelled")
            receipt, = result["inputs"]
            assert receipt["status"] == ("accepted" if phase == "reject interrupt" else
                                         "unconfirmed" if dispatched else "missed")
            assert request(path + "/steer", item)["status"] == receipt["status"]
            assert not copies.exists()
    print("✓ Claude and OpenCode distinguish a stopped interrupt from a sent correction without acknowledgement", flush=True)


def steering_files(url):
    """An unseen Build result keeps chat files. Only accepted steering goes to the next provider."""
    import attach
    def add(name):
        return attach.put(sys.modules[__name__], url + "/files?name=" + name, name.encode())["id"]

    turn = request(url + "/runs", {"kind": "build", "prompt": "Long running files", "selection": attach.CODEX})
    await_input(turn)
    path = f"runs/{turn['id']}/steer"
    request(path, {**update("reject this steering"), "files": [add("rejected.txt")]})
    request(path, {**update(""), "files": [add("confirmed.txt")]})
    request(path, update("finish now"))
    row = wait_for(turn, "verified")
    assert [i["status"] for i in row["inputs"]] == ["accepted"] * 3
    other = request(url + "/runs", {"kind": "ask", "prompt": "SHOW FILES", "selection": attach.CLAUDE,
                                   "conversation_id": turn["conversation_id"]})
    seen = json.loads(wait_for(other, "complete")["answer"])
    names = ["confirmed.txt", "rejected.txt"]
    assert sorted(seen["files"]) == names and seen["earlier"] == ["rejected.txt, confirmed.txt"], seen
    print("✓ Files of a refused update arrive with its second try and follow the chat to another provider", flush=True)


def steering(url):
    def selection(provider):
        return {"provider":provider,"workload":"question","model":"sonnet" if provider=="claude" else "first"}
    for provider,other in (("codex","claude"),("claude","codex")):
        turn=request(url+"/runs",{"kind":"ask","prompt":"hold for steering","selection":selection(provider)})
        row=await_input(turn,lambda row:row["input_open"] and row["live_message"])
        assert row["live_message"].startswith("I’m checking") and "private" not in json.dumps(row)
        path="runs/"+turn["id"]+"/steer"
        request(path,update("not your conversation"),remote=USER,status=404)
        request(path,update("  "),status=400)
        request(path,update("x"*16385),status=400)
        if provider=="codex":
            request(path,update("reject this steering"))
        first=update("Use euros")
        request(path,first)
        request(path,first)
        request(path,{**first,"body":"use dollars"},status=409)
        second=update("round to cents and finish now")
        subprocess.run(["scripts/subfloor","cli","steer",turn["id"],second["body"],"--id",second["id"]],
                       env=env,check=True,stdout=subprocess.PIPE)
        result=wait_for(turn,"complete")
        assert not result["input_open"] and not result["live_message"]
        refused="reject this steering / " if provider=="codex" else ""
        assert result["answer"].endswith(f"Applied {refused}Use euros / round to cents and finish now"),result
        inputs=result["inputs"]
        assert [i["id"] for i in inputs[-2:]]==[first["id"],second["id"]]
        assert all(i["accepted_at"] and i["status"]=="accepted" for i in inputs[-2:])
        if provider=="codex":
            assert len(inputs)==3 and inputs[0]["status"]=="accepted"
        else:
            assert len(inputs)==2
        assert request(path,first)["status"]=="accepted"
        request(path,update("too late"),status=409)
        handoff=wait_for(request(url+"/runs",{"kind":"ask","conversation_id":turn["conversation_id"],
                             "prompt":"repeat context","selection":selection(other)}),"complete")
        assert handoff["context_stats"]["switched"] and handoff["context_stats"]["turns"]==1
        assert "Operator update: Use euros" in handoff["answer"] and "Operator update: round to cents" in handoff["answer"]
        assert all(t not in handoff["answer"] for t in ("I’m checking","private tool","private reasoning"))
    print("✓ Live Codex and Claude steering, private CLI/API, ordered retries, late rejection and clean handoff",flush=True)

    for reply in ("accepted","rejected","lost"):
        turn=request(url+"/runs",{"kind":"ask","prompt":"Long running","selection":selection("codex")})
        await_input(turn)
        path="runs/"+turn["id"]+"/steer"
        message=update("receipt after completion "+reply)
        request(path,message)
        report=wait_for(turn,"complete")
        assert report["answer"]=="Original answer\n\nInvestigated in read-only mode.",report
        assert not report["input_open"] and request(path,message)["status"]=="accepted"
    print("✓ A late, refused or lost Codex receipt keeps the answer and brings the update in the next turn",flush=True)

    for kind,after,expected in (("ask","fail","complete"),("build","fail","blocked"),("ask","hold","cancelled"),("ask","limit","complete"),
                                ("ask","fail, with a message","complete"),("ask","go on with a message","complete")):
        turn=request(url+"/runs",{"kind":kind,"prompt":"Long running","selection":selection("codex")})
        await_input(turn)
        path="runs/"+turn["id"]
        message=update("receipt after completion accepted, then "+after)
        request(path+"/steer",message)
        if after=="hold":
            # The answer is there while the next turn runs, and after a stop.
            await_input(turn,lambda row: row["answer"]=="Original answer" and row["inputs"][0]["status"]=="sending")
            request(path+"/cancel",{})
        if after=="limit":
            until=time.monotonic()+60
            while (row:=next(r for r in request("state?conversation="+turn["conversation_id"])["runs"] if r["id"]==turn["id"]))["status"]!="complete":
                assert row["status"] in ("queued","running","blocked") and time.monotonic()<until,row
                time.sleep(.2)
            assert row["answer"].startswith("Original answer\n\nInvestigated"),row
            assert row["inputs"][0]["status"]=="accepted",row
            continue
        report=wait_for(turn,expected)
        if after.endswith("with a message"):
            # The answer's own request is not carried out, and only its words stay.
            assert not report.get("role_messages") and "Taken back" not in report["answer"],report
            assert report["answer"]=="Original answer\n\n"+(
                "Nothing this answer asked the app to do was done: your last update may not have reached the agent. Say what still holds."
                if after.startswith("fail") else "Investigated in read-only mode."),report
            continue
        assert report["answer"]=="Original answer",report
        assert report["inputs"][0]["status"]=="unconfirmed",report
        if after=="fail":
            assert "may not have" in (report["progress"] if kind=="ask" else report["question"]),report
    print("✓ A finished answer outlives a failed, stopped or paused turn on the update after it, and edits wait for the person",flush=True)

    # Neither a bad exit nor a session that never closes costs the answer.
    turns=[]
    for pick in ("codex","claude","opencode"):
        chosen=selection(pick) if pick!="opencode" else {"provider":"opencode","workload":"quick","model":"demo/office-8107"}
        for way in ("close badly","never close"):
            turns.append(request(url+"/runs",{"kind":"ask","prompt":way,"selection":chosen}))
    for turn in turns:
        report=wait_for(turn,"complete")
        assert report["answer"] and "did not close properly" in report["progress"],report
    print("✓ All three harnesses keep the final answer when closing fails or hangs",flush=True)

    for operation in ("cancel","failure","wrong receipt","stale answer","stale stream"):
        turn=request(url+"/runs",{"kind":"ask","prompt":"Long running","selection":selection("codex")})
        await_input(turn)
        path="runs/"+turn["id"]
        problem={"failure":"lose connection","wrong receipt":"acknowledge other turn",
                 "stale answer":"answer before update","stale stream":"stream across update"}
        item=update(problem.get(operation,"hold acknowledgement"))
        request(path+"/steer",item)
        if operation in ("wrong receipt","stale answer","stale stream"):
            expected="complete"
        elif operation in problem:
            expected="failed"
        else:
            request(path+"/steer",update("pending second update"))
            await_input(turn,lambda row: [i["status"] for i in row["inputs"]]==["sending","pending"])
            request(path+"/cancel",{})
            expected="cancelled"
        report=wait_for(turn,expected)
        if expected=="complete":
            first="Investigated in read-only mode." if operation=="wrong receipt" else "Obsolete answer"
            assert report["answer"]==first+"\n\nInvestigated in read-only mode.",report
            assert report["inputs"][0]["status"]=="accepted",report
            continue
        assert not report["input_open"] and report["inputs"][0]["status"]=="unconfirmed"
        assert request(path+"/steer",item)["status"]=="unconfirmed"
        if operation not in problem:
            assert report["inputs"][1]["status"]=="missed"
    print("✓ Ambiguous and pending updates are closed on failure or cancellation, and an answer from before an update stands above the one after it",flush=True)


def sql(stmt):
    return subprocess.check_output(["psql","-X","-v","ON_ERROR_STOP=1","-Atc",stmt],
                                   env={**env, "PGHOST":str(state/"pg"), "PGDATABASE":"postgres"},text=True).strip()


def launch():
    global daemon
    if diagnostics_test or vault_test or git_push_test or boundary_test or private_test or pr_watch_test or git_status_test or merge_test or draft_pr_test or parallel_test or sprint_branch_test or worktrees_test or member_keys_test or release_test or {"--testbox","--testbox-ui","--test-files"} & set(sys.argv):
        with (state.parent / ("diagnostics.log" if diagnostics_test else "daemon.log")).open("ab") as log:
            daemon = subprocess.Popen(["scripts/subfloor","serve"], env=env, stdout=log, stderr=log)
    else:
        daemon = subprocess.Popen(["scripts/subfloor","serve"],env=env)
    for _ in range(150):
        assert daemon.poll() is None, "daemon exited"
        try:
            request("status")
            for hook in ready:
                hook()
            return
        except (ConnectionError, TimeoutError):
            # The server holds its port before it migrates and answers after:
            # on a slow disk a first request can wait longer than its own limit.
            time.sleep(.1)
    raise AssertionError("Startup timed out")


def crash(database=False):
    """The power goes: SIGKILL the server, and its database when asked."""
    if database:
        import signal
        os.kill(int((state/"postgres/postmaster.pid").read_text().split()[0]), signal.SIGKILL)
    daemon.kill()
    daemon.wait(timeout=20)


def stop():
    if daemon and daemon.poll() is None:
        daemon.terminate()
        daemon.wait(timeout=20)



def continuity(url, pid):
    """Simulate long-lived projects without spending 120 provider requests."""
    def ask(prompt, **extra):
        result=request(url+"/runs",{"kind":"ask","prompt":prompt,**extra})
        return wait_for(result,"complete")
    codex={"provider":"codex","workload":"question","model":"first","effort":"high"}
    claude={"provider":"claude","workload":"question","model":"sonnet","effort":"medium"}
    first=ask("require fresh. Original requirement: include tax",selection=codex)
    cid=first["conversation_id"]
    assert not first["context_stats"]["resumed"]
    second=ask("require resume. repeat context. native compact",selection=codex,conversation_id=cid)
    assert second["context_stats"]["resumed"] and second["context_stats"]["native_compacted"]
    assert "Subfloor. Role" not in second["answer"] and "include tax" not in second["answer"]
    assert sql(f"SELECT count(distinct session_id) FROM runs WHERE conversation_id='{cid}'")=="1"
    sql(f"""INSERT INTO runs (conversation_id,kind,prompt,answer,status,dev,verify,model,created_at,diff,verification,progress)
            SELECT '{cid}','ask','Step '||n||CASE WHEN n=57 THEN ' correction: use local tax rate' ELSE '' END,
            'reply '||n,'complete','Local','','first',now()-(121-n)*interval '1 microsecond',
            'SECRET_DIFF','SECRET_LOG','SECRET_TOOL' FROM generate_series(1,120) n""")
    switched=ask("require fresh. repeat context",selection=claude,conversation_id=cid)
    assert switched["context_stats"]["switched"] and switched["context_stats"]["turns"]==122
    assert switched["context_stats"]["compacted"]==0 and switched["cached_input_tokens"]==7
    handoff=switched["answer"]
    assert all(t in handoff for t in ("Model switch from codex","include tax","correction: use local tax rate","reply 120"))
    assert not any(t in handoff for t in ("SECRET_DIFF","SECRET_LOG","SECRET_TOOL","prior notification"))
    page=request(f"conversations/{cid}/turns?before={switched['id']}")
    assert len(page)==50 and page[0]["answer"]=="reply 71"
    request(f"conversations/{cid}/turns?before={switched['id']}",remote=USER,status=404)
    more=ask("require resume. repeat context",selection=claude,conversation_id=cid)
    assert "include tax" not in more["answer"] and "Subfloor. Role" not in more["answer"]
    # Oversized older exchanges must be excerpted while the full originals survive.
    sql(f"""UPDATE runs SET answer=answer||repeat('é',3000) WHERE conversation_id='{cid}' AND prompt LIKE 'Step %'""")
    # The history budget is fixed at 256 KiB: an older client's choice is ignored.
    request("preferences",{"profile":"Reading","style":"Sepia","history_kib":64})
    compact=ask("require fresh. repeat context",selection=codex,conversation_id=cid)
    stats=compact["context_stats"]
    assert stats["compacted"]>0 and stats["budget"]==262144 and 65536<stats["bytes"]<=262144 and stats["omitted"]==0, stats
    assert "include tax" in compact["answer"] and "correction: use local tax rate" in compact["answer"]
    assert sql(f"SELECT length(answer) FROM runs WHERE conversation_id='{cid}' AND prompt='Step 2'")=="3007"
    next_decision=request(url+"/decisions",{"body":"New rule on a warm session"})
    single=ask("require fresh. repeat context",selection={**codex,"model":"other"},conversation_id=cid)
    assert single["context_stats"]["switched"] and "to codex (other)" in single["answer"]
    assert "New rule on a warm session" in single["answer"]
    # Neither a changed Later mark nor replacement replays this conversation.
    # It is told each difference in one line at the end, once.
    sql(f"UPDATE decisions SET later=true,later_changed=clock_timestamp() WHERE id='{next_decision['id']}'")
    extra=ask("require resume. repeat context",selection={**codex,"model":"other"},conversation_id=cid)
    rule=f"Decision #{next_decision['number']} · New rule on a warm session"
    assert f"- Changed, whole-project decision: {rule} · Later: plan for it, do not build it now" in extra["answer"]
    assert extra["answer"].count("New rule on a warm session")==1 and "Subfloor. Role" not in extra["answer"]
    replacement=request(url+"/decisions",{"body":"Replacement rule","supersedes":next_decision["id"]})
    warm=ask("require resume. repeat context",selection={**codex,"model":"other"},conversation_id=cid)
    assert warm["context_stats"]["resumed"] and "Subfloor. Role" not in warm["answer"]
    assert (f"- In place of Decision #{next_decision['number']}, whole-project decision: "
            f"Decision #{replacement['number']} · Replacement rule") in warm["answer"], warm["answer"]
    quiet=ask("require resume. repeat context",selection={**codex,"model":"other"},conversation_id=cid)
    assert quiet["context_stats"]["resumed"] and "Replacement rule" not in quiet["answer"]
    print("✓ 122 prior exchanges, exact resume, clean Codex ↔ Claude handoffs, same-provider switch, history paging and automatic compaction",flush=True)


def project_records(url,pid,fresh):
    other=f"projects/{fresh['id']}"
    request(other+"/plan",remote=USER,status=404)
    request(other+"/skills",remote=USER,status=404)
    # Worst-case escaping can exceed the normal API body cap. Documents
    # retain Markdown verbatim and never include the body in the list view.
    large="Large report\n"+"x"*200000
    large_id=request(url+"/docs",{"title":"Large","kind":"doc","body":large})["id"]
    assert request(url+"/docs/"+large_id)["body"]==large
    assert all("body" not in d for d in request(url+"/plan")["docs"])
    stream=request(url+"/streams",{"name":"Pilot","purpose":"Pilot project"})["id"]
    def add(title,blockers=None):
        return request(url+"/features",{"title":title,"status":"next","stream_id":stream,"blockers":blockers or []})["id"]
    a=add("Upstream")
    b=add("Downstream",[a])
    f={"id":a,"revision":1,"title":"Upstream","status":"next","stream_id":stream}
    request(url+"/features",{**f,"blockers":[b]},status=400)
    request(other+"/features",{"title":"Rejected","status":"next","stream_id":stream},status=404)
    doc={"feature_id":b,"title":"Acceptance","kind":"spec","body":"First durable version."}
    request(other+"/docs",doc,status=404)
    did=request(url+"/docs",doc)["id"]
    request(other+"/docs/"+did,status=404)
    request(url+"/docs",{**doc,"id":did,"revision":1,"body":"Updated durable version."})
    request(url+"/docs",{**doc,"id":did,"revision":1},status=409)
    split={"id":stream,"children":[{"name":"Pilot source","features":[a]},{"name":"Pilot result","features":[]}]}
    request(url+"/split",split,status=409)
    assert not any(s["name"]=="Pilot source" for s in request(url+"/plan")["streams"])
    split["children"][1]["features"]=[b]
    request(url+"/split",split)
    request(url+"/features",f,status=409)
    request(other+"/runs",{"prompt":"unauthorized","kind":"ask","feature_id":a},status=404)
    skill={"name":"local-check","description":"An assigned instruction","body":"Use assigned recipe 702.",
           "trigger":"manual","enabled":True,"users":[USER]}
    request(url+"/skills",skill,remote=USER,status=403)
    request(url+"/skills",{**skill,"users":["missing@example.test"]},status=400)
    skill_id=request(url+"/skills",skill)["id"]
    assert not request(url+"/skills",remote=USER)["members"]
    assert not any(s["name"]=="local-check" for s in request(other+"/skills")["skills"])
    prompt={"kind":"ask","prompt":"repeat context $local-check","feature_id":b}
    own=wait_for(request(url+"/runs",prompt),"complete")
    before=request(url+"/plan")
    assert before["runs"][0]["id"]==own["id"]
    assert "recipe 702" not in own["answer"] and "Updated durable version." in own["answer"]
    assert not any(r["id"]==own["id"] for r in request(url+"/plan",remote=USER)["runs"])
    user=request(url+"/runs",prompt,remote=USER)
    for _ in range(100):
        run=request("state?conversation="+user["conversation_id"],remote=USER)["runs"][-1]
        if run["status"]=="complete": break
        time.sleep(.1)
    assert run["skills"]==["local-check"] and "recipe 702" in run["answer"]
    request(url+"/skills",{**skill,"id":skill_id,"enabled":False,"revision":1})
    assert not any(s["name"]=="local-check" for s in request(url+"/skills",remote=USER)["skills"])
    print("✓ Scoped planning, graph cycles, atomic stream splits, stale edits, private feature runs and per-user skill activation",flush=True)
    return did


def join(pid):
    invite, = request("state", remote=USER)["invitations"]
    current = "invitations/" + invite["id"]
    assert request(current, {"action":"join"}, remote=USER)["project_id"] == pid
    member = request("state", remote=USER)
    project, = member["projects"]
    assert not member["invitations"] and project["shared"]
    assert project["id"] == pid and project["role"] == "user"
    return current


def membership(url, pid):
    endpoint = url + "/members"
    invite = {"login": USER, "role": "user"}
    assert request(endpoint, invite)["status"] == "invited"
    if suite != "default":
        join(pid)
        return
    pending = request("state?project=" + pid, remote=USER)
    assert pending["projects"] == [] and not pending["runs"] and not pending["presets"]
    assert len(pending["invitations"]) == 1
    invitation = "invitations/" + pending["invitations"][0]["id"]
    assert request(endpoint)["members"][-1]["pending"]
    request(url + "/plan", remote=USER, status=404)
    request(url + "/runs", {"kind":"ask","prompt":"not yet"}, remote=USER, status=404)
    request(invitation, {"action":"join"}, status=404)
    request(invitation, {"action":"decline"}, remote=USER)
    request("state", remote=USER, status=403)
    request(endpoint, {**invite, "role":"admin"})
    stale = "invitations/" + request("state",remote=USER)["invitations"][0]["id"]
    request(endpoint, invite)
    request(stale, {"action":"join"}, remote=USER, status=404)
    request(join(pid), {"action":"join"}, remote=USER, status=404)
    request(endpoint, remote=USER, status=403)
    request(endpoint, {"login":OWNER,"role":"remove"}, status=400)
    print("✓ Opt-in membership, pending isolation, decline, stale invitation, role and replay checks", flush=True)


def project_presets(url, pid, other):
    endpoint = url + "/presets"
    setting = {"role":"DEV","workload":"quick","provider":"claude","model":"sonnet","effort":"high"}
    request(endpoint, setting)
    request(endpoint, {**setting,"role":"PLN","model":"opus"})
    assert len(request("state?project=" + pid)["presets"]) == 2
    assert not request("state?project=" + other)["presets"]
    assert not request("state",remote=USER)["presets"]
    request(f"projects/{other}/presets", setting, remote=USER, status=404)
    request(endpoint, {**setting,"provider":"other"}, status=400)
    request(endpoint, {**setting,"provider":"codex","model":"personal"}, remote=USER)
    assert request("state",remote=USER)["presets"][0]["model"] == "personal"
    payload = {"kind":"ask", "prompt":"Check preset", "selection":{"workload":"quick"}}
    first = wait_for(cli("run",pid,"ask","Check preset","--workload","quick"), "complete")
    assert first["provider"] == "claude" and first["model"] == "sonnet" and not first["model_override"]
    expected = {key: first[key] for key in ("provider","model","effort")}
    next_turn = {"workload":"quick","continue_from":first["id"],"expected":expected}
    request(endpoint, {**setting,"model":"other"})
    request(url+"/runs", {**payload,"selection":{"workload":"quick","expected":expected}}, status=409)
    request(url+"/runs", {**payload,"selection":next_turn}, status=400)
    payload.update(conversation_id=first["conversation_id"], selection=next_turn)
    resumed = wait_for(request(url+"/runs",payload), "complete")
    assert resumed["model"] == "sonnet" and resumed["context_stats"]["resumed"]
    request(url+"/runs", payload, status=409)
    thread=["--conversation",first["conversation_id"]]
    same=wait_for(cli("run",pid,"ask","Continue in terminal",*thread),"complete")
    assert same["model"]=="sonnet" and same["context_stats"]["resumed"] and same["workload"]=="quick"
    switched=wait_for(cli("run",pid,"ask","Change providers",*thread,
                      "--provider","codex","--effort","high","--model","new-lead"),"complete")
    assert switched["provider"]=="codex" and switched["model"]=="new-lead" and switched["effort"]=="high"
    assert switched["model_override"] and switched["context_stats"]["switched"]
    request(endpoint,{**setting,"role":"ADM","workload":"question"})
    admin=wait_for(cli("admin",pid,"How do we verify this?"),"complete")
    assert admin["model"]=="sonnet" and admin["workload"]=="question"
    request(endpoint,{"role":"ADM","workload":"question","provider":"codex"})
    assert cli("usage","--refresh")["cache"]["data"]["models"][0]["id"]=="owner-model"
    for role in ("DEV","PLN"):
        request(endpoint, {"role":role,"workload":"quick","provider":"codex"})
    assert not request("state?project="+pid)["presets"]
    assert request("state",remote=USER)["presets"][0]["model"] == "personal"
    print("✓ Project, role and user preset boundaries, CLI usage, Admin, model switches and unchanged native session", flush=True)


def routing(url,pid):
    endpoint=url+"/presets"
    primary={"provider":"codex","model":"standard","effort":"medium"}
    fallback={"provider":"claude","model":"sonnet","effort":"high","allow_unknown":False}
    setting={"role":"DEV","workload":"medium",**primary,"fallback":fallback}
    meter=Path(env["CODEX_HOME"])/"simulated-percent"
    # A fallback may be another model of the same provider.
    request(endpoint,{**setting,"fallback":{**primary,"model":"smaller","allow_unknown":False}})
    request(endpoint,{**setting,"fallback":{**fallback,"standard":True}},status=400)
    request(endpoint,{**setting,"fallback":{**fallback,"model":"--command"}},status=400)
    request(endpoint,setting)
    for who in (None,USER):
        request("models/refresh",{},remote=who)
    owner=request("models")["cache"]["data"]
    guest=request("models",remote=USER)["cache"]["data"]
    assert owner["models"][0]["id"]=="owner-model" and guest["models"][0]["id"]=="guest-model"
    assert owner["windows"][0]["used"]==39 and guest["windows"][0]["used"]==18
    assert "discard-me" not in json.dumps([owner,guest])

    def ask(prompt,previous=None,expected="complete",**extra):
        selection={"workload":"medium"}
        body={"kind":"ask","prompt":prompt}
        if previous:
            body["conversation_id"]=previous["conversation_id"]
            policy=previous["lead_policy"]
            original=policy.get("original",policy)
            current=original["primary"] if extra.get("back_to_first") else {k:previous[k] for k in primary}
            alternate=original["fallback"]
            if current!=original["primary"]:
                alternate={**alternate,**original["primary"]}
            selection.update(continue_from=previous["id"],expected=current,expected_fallback=alternate)
        return wait_for(request(url+"/runs",{**body,"selection":{**selection,**extra}}),expected)

    first=ask("require fresh",expected_fallback=fallback)
    assert first["provider"]=="codex" and first["lead_policy"]["primary"]==primary and not first["route_reason"]
    meter.write_text("90")
    held=ask("do not dispatch",expected="blocked")
    assert "unknown" in held["progress"] and not held["answer"]
    fallback["allow_unknown"]=True
    request(endpoint,setting)
    request(url+"/runs",{"kind":"ask","prompt":"stale","selection":{"workload":"medium","expected":primary}},status=409)
    auto=ask("report usage",expected_fallback=fallback)
    assert auto["provider"]=="claude" and auto["model"]=="sonnet" and "the next fallback" in auto["route_reason"]
    assert not auto["model_override"] and auto["lead_policy"]["primary"]==primary
    saved=request("models")["cache"]["data"]["windows"]
    assert any(w["provider"]=="claude" and w["used"]==22 for w in saved),saved
    assert all(w["provider"]=="codex" for w in request("models",remote=USER)["cache"]["data"]["windows"])
    switched=ask("repeat context",first)
    assert switched["context_stats"]["switched"] and switched["provider"]=="claude"
    assert "Model switch from codex" in switched["answer"] and "the next fallback" in switched["route_reason"]
    same=ask("require resume",switched)
    assert same["context_stats"]["resumed"]
    meter.write_text("20")
    stayed=ask("require resume",same)
    assert stayed["provider"]=="claude" and stayed["context_stats"]["resumed"]
    restored=ask("require fresh",stayed,back_to_first=True)
    assert restored["provider"]=="codex" and restored["context_stats"]["switched"]
    observed=ask("second meter",restored)
    assert observed["context_stats"]["resumed"]
    switched=ask("report usage, high usage",observed)
    assert switched["provider"]=="claude" and switched["route_reason"]
    held=ask("hold both",switched,expected="blocked")
    assert held["progress"].startswith("Every model of this preset is at 90% usage"),held["progress"]
    manual=ask("force chosen model",provider="codex")
    assert manual["provider"]=="codex" and manual["model_override"] and not manual["lead_policy"]
    sql("UPDATE rate_windows SET reset_at=1 WHERE minutes=10080")
    assert ask("window expired")["provider"]=="codex"
    request(endpoint,{"role":"DEV","workload":"medium","provider":"claude","fallback":primary})
    assert ask("high primary claude")["provider"]=="codex"
    request(endpoint,{"role":"DEV","workload":"medium","provider":"codex"})
    assert not request("state?project="+pid)["presets"]
    meter.unlink()
    print("✓ Per-user meters, 90% reserve, unknown fallback policy, native continuity, reset and explicit override",flush=True)


def environments(url, pid, other_pid):
    other = f"projects/{other_pid}/environments"
    endpoint = url + "/environments"
    def active(target=endpoint):
        return next(e for e in request(target)["environments"] if e["active"])
    def configure(target, item, verify, packs, activate=True, **kwargs):
        return request(target, {"action":"configure", "id":item["id"], "revision":item["settings_revision"],
                                "verify":verify, "packs":packs, "activate":activate}, **kwargs)
    def probe(machine, target=endpoint, **kwargs):
        return request(target + "/" + machine + "/check", {}, **kwargs)
    def build(status):
        return wait_for(request(url+"/runs",{"kind":"build","prompt":"Verify the calculator on dev"}),status)
    local=active()
    assert local["kind"]=="local" and len(request("machines")["machines"])==1
    request("machines",remote=USER,status=403)
    request(endpoint,remote=USER,status=403)
    observation=probe(local["id"])["observation"]
    assert observation["available"] and observation["runner"] and "postgres" in observation["tools"],observation
    configure(endpoint,local,CHECK,["windows"],status=400)
    check=CHECK+"\npsql -X -v ON_ERROR_STOP=1 -Atc 'SELECT current_database()'\n"
    configure(endpoint,local,check,["postgres"])
    configure(endpoint,local,check,["postgres"],status=409)
    run=build("verified")
    assert run["packs"]==["postgres"] and "subfloor_test" in run["verification"]
    assert not sql("SELECT datname FROM pg_database WHERE datname='subfloor_test'")
    configure(endpoint,active(),CHECK,[])
    machine={"name":"Shared Windows","kind":"tailscale","address":"win-dev","platform":"windows"}
    def register(reg, **kwargs):
        return request(endpoint,{"action":"register","machine":reg},**kwargs)
    register({**machine,"address":"-option"},status=400)
    # Every machine is a tailnet device: no libvirt domain kind, no other address.
    for refused in ({"kind":"vm"},{"address":"192.0.2.10"},{"address":"127.0.0.1"},{"address":"win-dev.example.com"}):
        assert register({**machine,**refused},status=400)["error"] in (
            "Use the machine’s Tailscale name or tailnet IP.","Choose a Tailscale device and its operating system."),refused
    # Production devices and the retired tag:sf-dev are refused at every check.
    for name,address,why in (("Release","release","Production devices cannot be used for dev."),
                             ("Records","records","Production devices cannot be used for dev."),
                             ("Old dev","old-dev","The device must carry tag:sf-test.")):
        refused=register({**machine,"name":name,"address":address,"platform":"linux"})["id"]
        seen=probe(refused)["observation"]
        assert seen["available"] is False and seen["detail"]==why,seen
        request(endpoint,{"action":"detach","id":refused,"revision":next(e for e in request(endpoint)["environments"] if e["id"]==refused)["settings_revision"]})
        request("machines/"+refused,{"revision":next(m for m in request("machines")["machines"] if m["id"]==refused)["revision"],"remove":True})
    win=register(machine)["id"]
    register({**machine,"name":"Other"},status=409)
    observation=probe(win)["observation"]
    assert observation["available"] is False and "identity" in observation["detail"], observation
    probe(win,other,status=404)
    request(other,{"action":"attach","id":win})
    def target(which):
        return next(e for e in request(which)["environments"] if e["id"]==win)
    configure(endpoint,target(endpoint),"dotnet test",["windows","revit"],False)
    configure(other,target(other),"dotnet build",["windows"],False)
    assert target(endpoint)["verify"]=="dotnet test" and target(other)["verify"]=="dotnet build"
    request(url+"/members",{"login":USER,"role":"admin"})
    assert len(request(endpoint,remote=USER)["environments"])==2
    assert "runner" not in request(endpoint,remote=USER)["environments"][0]
    request(endpoint,{"action":"attach","id":win},remote=USER,status=403)
    request(url+"/members",{"login":USER,"role":"user"})
    fleet=next(m for m in request("machines")["machines"] if m["id"]==win)
    assert len(fleet["projects"])==2
    request("machines/"+win,{"registration":{**machine,"address":"offline"},"revision":1})
    assert not probe(win)["observation"]["available"]
    assert not target(other)["observation"]["available"]
    request("machines/"+win,{"registration":machine,"revision":2})
    assert "identity" in probe(win,other)["observation"]["detail"]
    assert target(endpoint)["verify"]=="dotnet test"
    request(endpoint,{"action":"detach","id":win,"revision":target(endpoint)["settings_revision"]})
    request("machines/"+win,{"revision":3,"remove":True},status=409)
    assert target(other)["verify"]=="dotnet build"
    request(other,{"action":"detach","id":win,"revision":target(other)["settings_revision"]})
    request("machines/"+win,{"revision":3,"remove":True})
    remote=register({"kind":"tailscale","name":"Dev host","platform":"linux",
                     "address":"devbox","runner":"runner-fixture"})["id"]
    assert not probe(remote)["observation"]["runner"]
    config=state/"dev_ssh_config"
    config.write_text("fixture only")
    config.chmod(0o600)
    subprocess.run(["scripts/subfloor-dev-runner","--pair",remote],env={"PATH":os.environ["PATH"],"HOME":str(state/"dev-home")},check=True)
    # A pairing is not a reservation. Discover the legacy active target,
    # then prove the real paired runner works under shared exclusion.
    assert "identity" in probe(remote)["observation"]["detail"]
    dev=next(e for e in request(endpoint)["environments"] if e["id"]==remote)
    configure(endpoint,dev,CHECK+"\ntest -d .git\necho dev-guest",["linux"])
    import testbox
    assert testbox.designate(sys.modules[__name__], "devbox")==remote
    observed=probe(remote)["observation"]
    assert observed["available"] and observed["runner"] and "other-private-device" not in str(observed)
    import fcntl
    with (state/"dev-home"/".config"/"subfloor-next"/"runner.lock").open("ab") as lock:
        fcntl.flock(lock,fcntl.LOCK_EX)
        busy=probe(remote)["observation"]
        assert busy["available"] and not busy["runner"] and "busy" in busy["detail"]
    assert probe(remote)["observation"]["runner"]
    assert active()["name"]=="Dev host"
    run=build("verified")
    assert run["machine_id"]==remote and "dev-guest" in run["verification"]
    configure(endpoint,active(),"echo changed >> calculator.py",[])
    assert "remote check changed" in build("failed")["verification"]
    configure(endpoint,active(),"exit 3",[])
    assert "Check exit 3" in build("failed")["verification"]
    config.unlink()
    # A missing SSH alias leaves the live tagged route available.
    assert "Check exit 3" in build("failed")["verification"]
    unavailable=state/"fixture-boxes/no-ssh"
    unavailable.touch()
    try:
        assert "No local check substituted" in build("blocked")["verification"]
    finally:
        unavailable.unlink()
    local=next(e for e in request(endpoint)["environments"] if e["kind"]=="local")
    configure(endpoint,local,CHECK,[])
    assert active()["kind"]=="local"
    print("✓ Environment assignments, shared-machine drift and repair, add-ons, isolated PostgreSQL, paired dev runner and candidate checks", flush=True)


def connections(url):
    status = request("connections")
    assert status["local"] and status["serve"]["device"] == {"state":"connected","host":HOST,"login":OWNER,"tagged":False,"server":False}
    assert all(status[name]=="connected" for name in ("codex","claude","github"))
    assert not any(word in json.dumps(status) for word in ("other-private","fake-private","sensitive","sample-access-key"))
    assert status["serve"]["binding"]=="missing" and status["serve"]["managed"]
    devices=request("connections/devices")["devices"]
    # tag:sf-test devices are offered for dev and test use; production is listed apart.
    assert {d["address"]:d["role"] for d in devices}=={"build-lab.example.ts.net":"test","devbox.example.ts.net":"test",
        "linux-dev.example.ts.net":"test","win-dev.example.ts.net":"test","release":"prod","records":"prod"},devices
    assert devices[1]=={"name":"devbox","address":"devbox.example.ts.net","platform":"linux","online":True,"role":"test"}
    request("connections/devices",remote=USER,status=403)
    request("connections/serve", {"enable":False,"host":HOST}, status=403)
    request("connections/open", {"service":"tailscale"}, status=409)
    request("connections/open", {"service":"custom command"}, status=400)
    terminal=state/"fake-terminal"
    terminal.write_text("""#!/bin/sh
set -eu
test -z "${SF_DATABASE_URL+x}${SF_STATE+x}${OPENAI_API_KEY+x}${GH_TOKEN+x}${SSH_AUTH_SOCK+x}"
printf '%s\\n' "$@" > "$0.args.$$"
mv "$0.args.$$" "$0.args"
""")
    terminal.chmod(0o700)
    for login in (USER,OWNER):
        private=request("connections",remote=login)
        assert not private["local"] and private["serve"] is None and private["github"] is None
        request("connections/open",{"service":"codex"},remote=login,status=403)
        request("connections/profile",{"login":USER},remote=login,status=403)
    assert not Path(str(terminal)+".args").exists()
    request("connections/open",{"service":"codex","args":"--foo"})
    for _ in range(50):
        if Path(str(terminal)+".args").exists(): break
        time.sleep(.05)
    assert Path(str(terminal)+".args").read_text().splitlines()==[str(ROOT/"tests/fixture-codex"),"login"]
    assert request("connections",remote=USER)["codex"]=="disconnected"
    request("connections/open",{"service":"claude"},remote=USER,status=403)
    Path(str(terminal)+".args").unlink()
    request("connections/open",{"service":"claude","args":"--foo"})
    for _ in range(50):
        if Path(str(terminal)+".args").exists(): break
        time.sleep(.05)
    assert Path(str(terminal)+".args").read_text().splitlines()==[str(ROOT/"tests/fixture-claude"),"auth","login"]
    # A near sign-in expiry is reported as unix seconds; unknown stays null.
    config=Path(env["CLAUDE_CONFIG_DIR"])
    try:
        assert request("connections")["claude_expires"] is None
        soon=datetime.datetime.now(datetime.timezone.utc)+datetime.timedelta(days=3)
        (config/"fixture-expires").write_text(soon.strftime("%Y-%m-%dT%H:%M:%S.000Z"))
        status=request("connections")
        assert status["claude"]=="connected" and abs(status["claude_expires"]-soon.timestamp())<2, status
        (config/"fixture-expires").write_text("not a time")
        assert request("connections")["claude_expires"] is None
    finally:
        (config/"fixture-expires").unlink(missing_ok=True)
    guest=request(url+"/runs",{"prompt":"First user request","kind":"ask"},remote=USER)
    for _ in range(65):
        run=request("state?conversation="+guest["conversation_id"],remote=USER)["runs"][-1]
        if run["status"] not in ("queued","running"): break
        time.sleep(.1)
    assert run["status"]=="failed" and "profile" in run["progress"] and not run["answer"], run
    profile=Path(request("connections/profile",{"login":USER})["home"])
    assert profile.parent == state/"profiles"
    (profile/"connected").touch()
    assert request("connections",remote=USER)["codex"]=="connected"
    print("✓ Separate member CLI homes, missing login blocks agent use, local-only sign-in and redacted status",flush=True)


def revoke(url):
    def submit(prompt,**body):
        return request(url+"/runs",{"prompt":prompt,"kind":"ask",**body},remote=USER)
    def turn(item):
        return request("state?conversation="+item["conversation_id"],remote=USER)["runs"][-1]
    parent=submit("queue background long command",kind="build")
    for _ in range(120):
        report=turn(parent)
        if report["status"] not in ("running","queued"): break
        time.sleep(.1)
    assert report["status"]=="verified" and report["jobs"],report
    active=submit("Long running personal task")
    for _ in range(75):
        if turn(active)["input_open"]:break
        time.sleep(.08)
    request("runs/"+active["id"]+"/steer",update("hold acknowledgement"),remote=USER)
    queued=submit("Waiting for another agent")
    with socket.create_connection(("127.0.0.1",proxy_port()),timeout=4) as ws:
        ws.sendall((f"GET /api/events HTTP/1.1\r\nHost: {HOST}\r\nOrigin: https://{HOST}\r\nTailscale-User-Login: {USER}\r\nX-Forwarded-For: 100.64.0.50\r\n"
            "Upgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").encode())
        assert b"101 Switching" in ws.recv(4096)
        request(url+"/members",{"login":USER,"role":"remove"})
        data=b""
        while b"access-changed" not in data:
            packet=ws.recv(4096)
            assert packet, data
            data+=packet
    request("state",remote=USER,status=403)
    request(url+"/members",{"login":USER,"role":"user"})
    assert not request("state",remote=USER)["conversations"]
    invitation=request("state",remote=USER)["invitations"][0]
    request("invitations/"+invitation["id"],{"action":"join"},remote=USER)
    for _ in range(75):
        if turn(active)["status"]=="cancelled" and turn(parent)["jobs"][0]["state"]=="cancelled":break
        time.sleep(.08)
    assert turn(active)["status"]==turn(queued)["status"]=="cancelled"
    assert not turn(active)["input_open"] and turn(active)["inputs"][0]["status"] in ("missed","unconfirmed")
    assert turn(parent)["job_wake"]=="skipped" and turn(parent)["jobs"][0]["state"]=="cancelled"
    restored=submit("require fresh",conversation_id=parent["conversation_id"])
    for _ in range(150):
        if turn(restored)["status"] not in ("queued","running"):break
        time.sleep(.1)
    assert turn(restored)["status"]=="complete",turn(restored)
    assert sql(f"SELECT session_reason FROM runs WHERE id='{restored['id']}'")=="membership"
    request(url+"/members",{"login":USER,"role":"remove"})
    request("state",remote=USER,status=403)
    print("✓ Revocation disconnects the live feed, cancels queued and running work and prevents old wakes after rejoining",flush=True)


CERT="The first visit can take a minute while Tailscale gets a certificate."


def uses(port):
    return f"Subfloor uses HTTPS port {port} on this server."


def sudo_calls():
    log=state/"sudo.log"
    calls=log.read_text().splitlines() if log.exists() else []
    log.unlink(missing_ok=True)
    return calls


def fake_tailnet():
    """The fake Tailscale and a fake sudo on PATH. This user is Tailscale's
    operator until a case removes state/fixture-operator."""
    wrapper=state/"tailscale"
    wrapper.write_text(f"#!/bin/sh\nFIXTURE_SERVE='{state}/fixture-serve' FIXTURE_TAGGED='{state}/fixture-tagged' "
                       f"FIXTURE_NODES='{state}/fixture-nodes' FIXTURE_LOGINS='{state}/fixture-logins' "
                       f"FIXTURE_OPERATOR='{state}/fixture-operator' "
                       f"exec '{ROOT}/tests/fixture-dev' \"$@\"\n")
    wrapper.chmod(0o700)
    fake=state/"fake-bin"
    fake.mkdir(exist_ok=True)
    (fake/"sudo").write_text(f"""#!/bin/sh
echo "$*" >> '{state}/sudo.log'
if [ -e '{state}/sudo-refuse' ]; then echo 'sudo: a password is required' >&2; exit 1; fi
while [ $# -gt 0 ]; do case $1 in -n|-v) shift ;; --) shift; break ;; *) break ;; esac; done
[ $# -eq 0 ] && exit 0
FIXTURE_AS_ROOT=1 exec "$@"
""")
    (fake/"sudo").chmod(0o700)
    if not env["PATH"].startswith(str(fake)):
        env["PATH"]=f"{fake}:{env['PATH']}"
    (state/"fixture-operator").write_text(getpass.getuser()+"\n")
    env["SF_TAILSCALE"]=str(wrapper)
    return wrapper


def pair_serve():
    stop()
    env.pop("SF_OWNER")
    env.pop("SF_TAILNET_HOST")
    # The server cleans its children's environment, so a wrapper names where this Tailscale keeps its route.
    wrapper=fake_tailnet()
    launch()
    proxy=proxy_port()
    target=f"http://127.0.0.1:{proxy}"
    assert proxy!=port and not (state/"serve.sock").exists()
    # The proxy port listens on loopback only, and nothing there is the local owner.
    with socket.socket() as probe:
        assert probe.connect_ex(("127.0.0.2",proxy))!=0
    for host in (f"127.0.0.1:{proxy}","localhost",f"localhost:{proxy}",f"127.0.0.1:{port}"):
        conn=http.client.HTTPConnection("127.0.0.1",proxy,timeout=5)
        conn.request("GET","/api/state",headers={"host":host})
        assert conn.getresponse().status==403,host
        conn.close()
    request("state", remote=OWNER, status=403)
    pairing = {"enable":True,"host":HOST,"login":OWNER}
    for mismatch in ({"login":USER},{"host":"other.ts.net"}):
        request("connections/serve",{**pairing,**mismatch},status=409)
    # The CLI pairs the signed-in device and routes Serve, with the same server checks.
    refused=subprocess.run(["scripts/subfloor","cli","tailnet"],env=env,text=True,stdin=subprocess.DEVNULL,capture_output=True)
    assert refused.returncode==3 and refused.stderr.splitlines()==[
        f"Error: Run again with --yes to give {OWNER} full owner access through {HOST}."] and not (state/"serve.json").exists(),refused
    paired=subprocess.run(["scripts/subfloor","cli","tailnet","--yes"],env=env,text=True,capture_output=True)
    assert paired.returncode==0,paired
    assert paired.stdout.splitlines()==[uses(443),f"Paired {HOST} with {OWNER}.",CERT,f"Open https://{HOST}"],paired
    # As Tailscale's operator no sudo is needed: Serve routes to the loopback proxy port.
    assert sudo_calls()==[]
    assert json.loads((state/"fixture-serve").read_text())["Web"][f"{HOST}:443"]=={"Handlers":{"/":{"Proxy":target}}}
    again=subprocess.run(["scripts/subfloor","cli","tailnet"],env=env,text=True,stdin=subprocess.DEVNULL,capture_output=True,check=True)
    assert again.stdout.splitlines()==[f"Open https://{HOST}"],again
    (state/"fixture-serve").unlink()
    assert request("state",remote=OWNER)["is_owner"]
    assert (state/"serve.json").stat().st_mode & 0o777 == 0o600
    # Serve keeps the visitor's Host for a TCP target and repeats it in X-Forwarded-Host.
    served={"host":HOST,"x-forwarded-host":HOST,"x-forwarded-proto":"https"}
    assert request("state",remote=OWNER,headers=served)["is_owner"]
    # An older Unix-socket route sent Host: localhost; X-Forwarded-Host still names the address.
    assert request("state",remote=OWNER,headers={**served,"host":"localhost"})["is_owner"]
    for wrong in ({"x-forwarded-host":"other.ts.net"},{"x-forwarded-host":HOST+", "+HOST},{"origin":"https://localhost"}):
        request("state",remote=OWNER,headers={**served,**wrong},status=403)
    request("state",remote=OWNER,headers={"host":"localhost"},status=403)
    request("state",remote=OWNER,headers={"host":f"127.0.0.1:{proxy}"},status=403)
    # Paired, the proxy port still refuses a loopback Host with no forwarded headers.
    conn=http.client.HTTPConnection("127.0.0.1",proxy,timeout=5)
    conn.request("GET","/api/state",headers={"host":f"127.0.0.1:{proxy}"})
    assert conn.getresponse().status==403
    conn.close()
    stop()
    launch()
    # The stored proxy port survives a restart.
    assert proxy_port()==proxy
    assert request("state",remote=OWNER)["user"]==OWNER
    # A second server on the same state names the running one, before taking any port.
    for extra in ({},{"SF_PORT":"0"}):
        twin=subprocess.run(["scripts/subfloor","serve"],env={**env,**extra},text=True,capture_output=True,timeout=60)
        assert twin.returncode!=0 and "Subfloor is already running on this computer." in twin.stderr,twin
        assert "Another program" not in twin.stderr and "in use" not in twin.stderr,twin
    assert proxy_port()==proxy and request("state",remote=OWNER)["user"]==OWNER
    request("connections/serve",{**pairing,"enable":False},remote=OWNER,status=403)
    # A paired server whose proxy port another program took refuses to start.
    stop()
    with socket.socket() as holder:
        # Connections just closed leave the port in TIME_WAIT; a listener still blocks it.
        holder.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)
        holder.bind(("127.0.0.1",proxy))
        holder.listen()
        late=subprocess.run(["scripts/subfloor","serve"],env=env,text=True,capture_output=True,timeout=60)
        assert late.returncode!=0 and f"Another program took the Serve proxy port {proxy}: stop it" in late.stderr,late
    subprocess.run(["scripts/subfloor","stop"],env=env,check=True,capture_output=True)
    launch()
    request("connections/serve",{**pairing,"enable":False})
    request("state",remote=OWNER,status=403)
    assert not (state/"serve.json").exists()
    assert request("state")["is_owner"]
    # Unpaired, a taken proxy port is skipped: the next free one is chosen and kept.
    stop()
    with socket.socket() as holder:
        # Connections just closed leave the port in TIME_WAIT; a listener still blocks it.
        holder.setsockopt(socket.SOL_SOCKET,socket.SO_REUSEADDR,1)
        holder.bind(("127.0.0.1",proxy))
        holder.listen()
        launch()
        moved=proxy_port()
        assert moved!=proxy and moved>port+1 and moved!=port,moved
        stop()
    (state/"proxy-port").write_text(f"{proxy}\n")
    launch()
    assert proxy_port()==proxy
    print("✓ Serve pairing routes to a stored loopback proxy port without sudo; header-less and loopback-Host requests there are refused",flush=True)
    pair_sudo(wrapper)
    pair_tagged()
    pair_pick()
    pair_beside()
    pair_operators()
    pair_access()
    tunnel_ports()


def pair_sudo(wrapper):
    # Not Tailscale's operator: the route runs once through sudo, after saying so.
    target=f"http://127.0.0.1:{proxy_port()}"
    (state/"fixture-operator").unlink()
    user=env.get("USER") or "$USER"
    try:
        paired=tailnet("--yes")
        assert paired.returncode==0 and paired.stdout.splitlines()==[uses(443),
            f"Tailscale needs root for this: running sudo tailscale serve --bg {target}",
            f"Tip: sudo tailscale set --operator={user} lets you skip sudo next time.",
            f"Paired {HOST} with {OWNER}.",CERT,f"Open https://{HOST}"],paired
        assert sudo_calls()==[f"-n -- {wrapper} serve --bg {target}"]
        off=tailnet("--off")
        assert off.returncode==0 and off.stdout.splitlines()==["Remote access is off.",
            "Tailscale needs root for this: running sudo tailscale serve --https=443 off",
            f"Tip: sudo tailscale set --operator={user} lets you skip sudo next time.",
            "Removed Subfloor's Serve route on port 443."],off
        assert sudo_calls()==[f"-n -- {wrapper} serve --https=443 off"]
        assert json.loads((state/"fixture-serve").read_text())=={}
        # sudo refused: one line with the exact command, exit 4, nothing paired or routed.
        (state/"sudo-refuse").touch()
        refused=tailnet("--yes")
        assert refused.returncode==4 and refused.stderr.splitlines()==[
            f"Error: sudo refused (a password is required), so nothing changed: run `sudo tailscale serve --bg {target}` yourself, then run this again."],refused
        assert not (state/"serve.json").exists() and json.loads((state/"fixture-serve").read_text())=={}
        assert len(sudo_calls())==1
    finally:
        (state/"sudo-refuse").unlink(missing_ok=True)
        (state/"fixture-operator").write_text(getpass.getuser()+"\n")
        (state/"fixture-serve").unlink(missing_ok=True)
        sudo_calls()
    # An earlier version's Unix-socket route is this server's own: --off removes it and nothing else.
    served=state/"fixture-serve"
    others={"TCP":{"8804":{"HTTPS":True},"443":{"HTTPS":True}},
            "Web":{f"{HOST}:8804":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3002"}}},
                   f"{HOST}:443":{"Handlers":{"/":{"Proxy":f"unix:{state}/serve.sock"}}}}}
    served.write_text(json.dumps(others,indent=2,sort_keys=True))
    try:
        serve=request("connections")["serve"]
        assert serve["binding"]=="legacy" and serve["port"]==443 and serve["legacy"]==[443],serve
        off=tailnet("--off")
        assert off.returncode==0 and off.stdout.splitlines()==["Remote access is already off.",
            "Removed Subfloor's Serve route on port 443."],off
        assert json.loads(served.read_text())=={"TCP":{"8804":{"HTTPS":True}},"Web":{f"{HOST}:8804":others["Web"][f"{HOST}:8804"]}}
        # Pairing over it replaces it in place, on the same port.
        served.write_text(json.dumps(others,indent=2,sort_keys=True))
        paired=tailnet("--yes")
        assert paired.returncode==0 and paired.stdout.splitlines()==[uses(443),f"Paired {HOST} with {OWNER}.",CERT,
            f"Open https://{HOST}"],paired
        assert json.loads(served.read_text())["Web"][f"{HOST}:443"]=={"Handlers":{"/":{"Proxy":target}}}
        assert tailnet("--off").returncode==0
    finally:
        served.unlink(missing_ok=True)
    print("✓ Without the operator setting the route runs once through sudo; a refusal is one line with exit 4 and nothing half paired; old socket routes are removed",flush=True)


def tailnet(*args):
    return subprocess.run(["scripts/subfloor","cli","tailnet",*args],env=env,text=True,
                          stdin=subprocess.DEVNULL,capture_output=True)


def typed(answers, *args):
    """The CLI at a terminal: a pty stands in for the keyboard and holds the typed lines."""
    master,slave=pty.openpty()
    try:
        os.write(master,answers.encode())
        return subprocess.run(["scripts/subfloor","cli","tailnet",*args],env=env,text=True,
                              stdin=slave,capture_output=True)
    finally:
        os.close(master)
        os.close(slave)


def visit(path="/",ip=None,extra=(),host=HOST):
    """A tailnet visit from a tagged device: Serve sends no login header, only
    the node's address in X-Forwarded-For. `extra` lists more header lines."""
    # The server gives its Tailscale lookup 5 seconds, then refuses: wait long enough to see that answer.
    conn=http.client.HTTPConnection("127.0.0.1",proxy_port(),timeout=20)
    conn.putrequest("GET",path,skip_host=True,skip_accept_encoding=True)
    # Serve keeps the visitor's Host for a TCP target and repeats it in X-Forwarded-Host.
    for name,value in [("host",host),("x-forwarded-host",host),("x-forwarded-proto","https"),
                       *([("x-forwarded-for",ip)] if ip else []),*extra]:
        conn.putheader(name,value)
    conn.endheaders()
    res=conn.getresponse()
    body=res.read()
    conn.close()
    return res.status,res.getheader("content-type") or "",body


def pair_tagged():
    # A tagged server has no login of its own: only the local terminal names the owner.
    (state/"fixture-tagged").touch()
    try:
        device=request("connections")["serve"]["device"]
        assert device=={"state":"connected","host":HOST,"login":None,"tagged":True,"server":False},device
        refused=tailnet()
        assert refused.returncode==3 and refused.stderr.strip().splitlines()==[
            "Error: This device is tagged: run again with --owner YOUR_LOGIN (your Tailscale login)."],refused
        bad=tailnet("--owner","not a login","--yes")
        assert bad.returncode!=0 and "Use your Tailscale login" in bad.stderr,bad
        unconfirmed=tailnet("--owner",OWNER)
        assert unconfirmed.returncode==3 and f"--yes to give {OWNER} full owner access through {HOST}" in unconfirmed.stderr
        pairing={"enable":True,"host":HOST}
        for login in ("local","","no-at-sign","two@at@signs"," "+OWNER):
            request("connections/serve",{**pairing,"login":login},status=409)
        request("connections/serve",{**pairing,"login":OWNER},remote=OWNER,status=403)
        assert visit()[0]==403 and "json" in visit()[1] and not (state/"serve.json").exists()
        (state/"fixture-serve").unlink(missing_ok=True)
        paired=tailnet("--owner",OWNER,"--yes")
        assert paired.returncode==0 and paired.stdout.splitlines()==[uses(443),f"Paired {HOST} with {OWNER}.",CERT,
            f"Open https://{HOST}"],paired
        assert json.loads((state/"serve.json").read_text())=={"owner":OWNER,"host":HOST}
        status,kind,body=visit()
        assert status==403 and kind.startswith("text/html") and b"<html" in body.lower(),(status,kind)
        assert request("state",remote=OWNER)["is_owner"]
        stop()
        launch()
        # The stored pairing and route survive a restart; rerunning needs no login.
        serve=request("connections")["serve"]
        assert serve["access"]=={"owner":OWNER,"host":HOST} and serve["binding"]=="connected" and not serve["managed"],serve
        assert request("state",remote=OWNER)["user"]==OWNER
        assert tailnet().stdout.splitlines()==[f"Open https://{HOST}"]
        assert tailnet("--owner",OWNER).stdout.splitlines()==[f"Open https://{HOST}"]
        other=tailnet("--owner","other@example.test","--yes")
        assert other.returncode==0 and other.stdout.splitlines()==["Owner login is now other@example.test.",
            f"Open https://{HOST}"],other
        request("state",remote=OWNER,status=403)
        assert visit()[0]==403
        off=tailnet("--off")
        assert off.returncode==0 and off.stdout.splitlines()==["Remote access is off.",
            "Removed Subfloor's Serve route on port 443."],off
        assert json.loads((state/"fixture-serve").read_text())=={},"--off removes its own route"
        assert tailnet("--off").stdout.splitlines()==["Remote access is already off."]
        request("state",remote=OWNER,status=403)
        assert not (state/"serve.json").exists() and request("state")["is_owner"]
    finally:
        (state/"fixture-tagged").unlink(missing_ok=True)
        (state/"fixture-serve").unlink(missing_ok=True)
    print("✓ Tagged server pairs from its terminal with a named owner, survives restart, refuses tagged visitors and turns off",flush=True)


def pair_pick():
    # A tagged server lists the tailnet's logins instead of asking for one to be typed.
    first,second="tester@example.com","second@example.com"
    names=state/"fixture-logins"
    hint="Error: This device is tagged: run again with --owner YOUR_LOGIN (your Tailscale login)."
    (state/"fixture-tagged").touch()

    def untouched(result):
        assert result.returncode!=0 and not (state/"serve.json").exists(),result
        assert request("connections")["serve"]["access"]["host"] is None

    def unpair():
        assert tailnet("--off").returncode==0
        (state/"fixture-serve").unlink(missing_ok=True)
    try:
        # No user owns a device: only the hint. The fixture's own users never count.
        untouched(tailnet())
        assert tailnet().stderr.strip().splitlines()[-1]==hint
        assert "logins" not in request("connections")["serve"]["device"]
        # One login: asked directly, nothing to pick.
        names.write_text(first+"\n")
        assert request("connections")["serve"]["device"]["logins"]==[first]
        ask=f"Give {first} full owner access through {HOST}? [y/N] "
        declined=typed("n\n")
        untouched(declined)
        assert declined.stdout==ask and "Stopped. Nothing changed." in declined.stderr,declined
        # Without a terminal nothing is chosen: the logins and the exact command are printed.
        silent=tailnet("--yes")
        untouched(silent)
        assert silent.returncode==3 and silent.stdout=="" and silent.stderr.splitlines()==[
            f"Error: This device is tagged: run again with --owner and your login, one of: {first}."],silent
        paired=typed("y\n")
        assert paired.returncode==0 and paired.stdout==(ask+f"{uses(443)}\nPaired {HOST} with {first}.\n{CERT}\n"
            f"Open https://{HOST}\n"),paired
        assert json.loads((state/"serve.json").read_text())=={"owner":first,"host":HOST}
        unpair()
        # Several logins: a numbered list, sorted, then the same confirmation.
        names.write_text(f"{first}\n{second}\n{first}\n")
        assert request("connections")["serve"]["device"]["logins"]==[second,first]
        menu=f"  1) {second}\n  2) {first}\nWhich login is yours? [1-2] "
        for wrong in ("0","3","x",""):
            refused=typed(wrong+"\n")
            untouched(refused)
            assert refused.stdout==menu and "Choose a number from 1 to 2. Nothing changed." in refused.stderr,refused
        unconfirmed=typed("2\nn\n")
        untouched(unconfirmed)
        assert unconfirmed.stdout==menu+f"Give {first} full owner access through {HOST}? [y/N] ",unconfirmed
        silent=tailnet("--yes")
        untouched(silent)
        assert silent.returncode==3 and silent.stderr.splitlines()==[
            f"Error: This device is tagged: run again with --owner and your login, one of: {second}, {first}."],silent
        paired=typed("1\ny\n")
        assert paired.returncode==0 and paired.stdout.startswith(menu+f"Give {second} full owner access"),paired
        assert json.loads((state/"serve.json").read_text())=={"owner":second,"host":HOST}
        unpair()
        # A placeholder shows the same list; a login that is not on it still works as before.
        placeholder=typed("2\nn\n","--owner","YOUR_LOGIN")
        untouched(placeholder)
        assert placeholder.stdout.startswith(menu),placeholder
        untouched(tailnet("--owner","YOUR_LOGIN","--yes"))
        named=tailnet("--owner",first,"--yes")
        assert named.returncode==0 and named.stdout.splitlines()[1]==f"Paired {HOST} with {first}.",named
        unpair()
        names.unlink()
        # With no list to show, a placeholder is only an error.
        bad=tailnet("--owner","YOUR_LOGIN","--yes")
        untouched(bad)
        assert bad.stderr.strip()=="Error: Use your Tailscale login, such as name@example.com.",bad
        named=tailnet("--owner",OWNER,"--yes")
        assert named.returncode==0,named
        unpair()
    finally:
        for name in ("fixture-tagged","fixture-logins","fixture-serve"):
            (state/name).unlink(missing_ok=True)
    print("✓ Tagged server lists the tailnet's logins to pick from, asks once, and never chooses without a terminal",flush=True)


def pair_beside():
    # Other apps own HTTPS 443, 39443 and 8804: pairing takes the first free port
    # from 39443, the server accepts only that address, and other routes never change.
    served=state/"fixture-serve"
    other={"TCP":{p:{"HTTPS":True} for p in ("443","39443","8804")},
           "Web":{f"{HOST}:{p}":{"Handlers":{"/":{"Proxy":f"http://127.0.0.1:{n}"}}}
                  for p,n in (("443",3000),("39443",3001),("8804",3002))}}
    original=json.dumps(other,indent=2,sort_keys=True)
    served.write_text(original)

    def unchanged():
        now=json.loads(served.read_text())
        for port in ("443","39443","8804"):
            key=f"{HOST}:{port}"
            assert json.dumps(now["Web"][key])==json.dumps(other["Web"][key]),now
            assert now["TCP"][port]=={"HTTPS":True},now
        return now

    (state/"fixture-tagged").touch()
    try:
        serve=request("connections")["serve"]
        assert serve["port"]==39444 and serve["address"]==f"{HOST}:39444" and serve["binding"]=="missing",serve
        assert {443,39443,8804}<=set(serve["used"]) and "--https=39444 " in serve["command"],serve
        taken=tailnet("--owner",OWNER,"--port","8804","--yes")
        assert taken.returncode!=0 and "Port 8804 already serves something else." in taken.stderr,taken
        assert tailnet("--owner",OWNER,"--port","0","--yes").returncode!=0
        request("connections/serve",{"enable":True,"host":HOST,"login":OWNER,"port":8804},status=409)
        assert served.read_text()==original and not (state/"serve.json").exists()
        paired=tailnet("--owner",OWNER,"--yes")
        assert paired.returncode==0 and paired.stdout.splitlines()==[uses(39444),
            f"Paired {HOST}:39444 with {OWNER}.",CERT,f"Open https://{HOST}:39444"],paired
        assert json.loads((state/"serve.json").read_text())=={"owner":OWNER,"host":HOST,"port":39444}
        sock=f"http://127.0.0.1:{proxy_port()}"
        assert unchanged()["Web"][f"{HOST}:39444"]=={"Handlers":{"/":{"Proxy":sock}}}
        # Serve forwards host:port for a port other than 443; only that exact form passes.
        at={"host":"localhost","x-forwarded-host":f"{HOST}:39444","x-forwarded-proto":"https"}
        assert request("state",remote=OWNER,headers=at)["is_owner"]
        assert request("state",remote=OWNER,headers={**at,"origin":f"https://{HOST}:39444"})["is_owner"]
        for wrong in ({"x-forwarded-host":HOST},{"x-forwarded-host":f"{HOST}:39443"},{"x-forwarded-host":f"{HOST}:443"},
                      {"origin":f"https://{HOST}"},{"origin":f"https://{HOST}:39443"}):
            request("state",remote=OWNER,headers={**at,**wrong},status=403)
        stop()
        launch()
        serve=request("connections")["serve"]
        assert serve["access"]["port"]==39444 and serve["binding"]=="connected" and serve["port"]==39444,serve
        assert tailnet().stdout.splitlines()==[f"Open https://{HOST}:39444"]
        assert tailnet("--port","39444").stdout.splitlines()==[f"Open https://{HOST}:39444"]
        # One command moves a paired server to another port: only its own route
        # moves and the pairing stays; a port in use is refused.
        before=served.read_text()
        taken=tailnet("--port","8804")
        assert taken.returncode!=0 and "Port 8804 already serves something else." in taken.stderr,taken
        assert served.read_text()==before
        moved=tailnet("--port","39500")
        assert moved.returncode==0 and moved.stdout.splitlines()==[uses(39500),"Moved Subfloor from port 39444 to 39500.",
            CERT,f"Open https://{HOST}:39500"],moved
        now=unchanged()
        assert f"{HOST}:39444" not in now["Web"] and "39444" not in now["TCP"],now
        assert now["Web"][f"{HOST}:39500"]=={"Handlers":{"/":{"Proxy":sock}}}
        assert json.loads((state/"serve.json").read_text())=={"owner":OWNER,"host":HOST,"port":39500}
        assert request("state",remote=OWNER,headers={**at,"x-forwarded-host":f"{HOST}:39500"})["is_owner"]
        request("state",remote=OWNER,headers=at,status=403)
        back=tailnet("--port","39444")
        assert back.returncode==0 and back.stdout.splitlines()[1]=="Moved Subfloor from port 39500 to 39444.",back
        assert served.read_text()==before
        unchanged()
        # The paired port stays even once 443 is free again: the owner's address never moves.
        kept=served.read_text()
        freed=json.loads(kept)
        del freed["TCP"]["443"], freed["Web"][f"{HOST}:443"]
        served.write_text(json.dumps(freed))
        assert request("connections")["serve"]["port"]==39444
        assert tailnet().stdout.splitlines()==[f"Open https://{HOST}:39444"]
        served.write_text(kept)
        # A lost route is restored on the same port.
        lost=json.loads(kept)
        del lost["TCP"]["39444"], lost["Web"][f"{HOST}:39444"]
        served.write_text(json.dumps(lost,indent=2,sort_keys=True))
        again=tailnet()
        assert again.stdout.splitlines()==[CERT,f"Open https://{HOST}:39444"],again
        unchanged()
        off=tailnet("--off")
        assert off.returncode==0 and off.stdout.splitlines()==["Remote access is off.",
            "Removed Subfloor's Serve route on port 39444."],off
        assert served.read_text()==original,served.read_text()
        assert not (state/"serve.json").exists()
        request("state",remote=OWNER,headers=at,status=403)
        assert request("connections")["serve"]["port"]==39444
    finally:
        (state/"fixture-tagged").unlink(missing_ok=True)
        served.unlink(missing_ok=True)
    print("✓ Pairing beside another app's Serve routes takes the next free port, keeps it and never changes theirs",flush=True)


def pair_operators():
    # A tag:sf-server machine gives devices tagged tag:sf-operator owner access.
    # Serve names the visiting node's address; the server looks up its tags.
    tagged,nodes=state/"fixture-tagged",state/"fixture-nodes"
    laptop,desk,ci,v6="100.64.0.7","100.64.0.8","100.64.0.9","fd7a:115c:a1e0::7"
    operator=["tag:sf-operator"]
    fleet={laptop:{"name":"laptop","tags":operator},desk:{"name":"desk","tags":operator,"online":False},
           ci:{"name":"ci","tags":["tag:example"]},v6:{"name":"laptop6","tags":operator},
           "100.64.0.20":{"name":"elsewhere","tags":operator,"tailnet":"other.ts.net"},
           "100.64.0.21":{"name":"shared","tags":operator,"sharer":7},
           "100.64.0.22":{"name":"phone"}}
    nodes.write_text(json.dumps(fleet))
    owner=lambda ip,**kw: visit("/api/state",ip,**kw)
    refused=lambda status: status[0]==403
    tagged.write_text("tag:example")
    try:
        # Without tag:sf-server here the command and the server refuse.
        no_server=tailnet("--operators","--yes")
        assert no_server.returncode!=0 and no_server.stderr.strip().splitlines()[-1]==(
            "Error: Add tag:sf-server to this device in Tailscale, then run this again."),no_server
        request("connections/serve",{"enable":True,"host":HOST,"operators":True},status=409)
        assert not (state/"serve.json").exists() and refused(visit("/",laptop))
        tagged.write_text("tag:sf-server")
        serve=request("connections")["serve"]
        assert serve["device"]["server"] and serve["operators"]==[{"name":"desk","online":False},
            {"name":"elsewhere","online":True},{"name":"laptop","online":True},{"name":"laptop6","online":True},
            {"name":"shared","online":True}],serve["operators"]
        # Without a terminal the operator question needs its own flag: --yes never answers it.
        choose=f"Error: Run again with --operators to give devices tagged tag:sf-operator full owner access through {HOST}, or with --no-operators."
        for args in ((),("--yes",),("--owner",OWNER,"--yes")):
            unconfirmed=tailnet(*args)
            assert unconfirmed.returncode==3 and unconfirmed.stderr.strip().splitlines()==[choose],unconfirmed
            assert not (state/"serve.json").exists()
        paired=tailnet("--operators")
        assert paired.returncode==0 and paired.stdout.splitlines()==[uses(443),f"Paired {HOST} with devices tagged tag:sf-operator.",
            CERT,f"Open https://{HOST}"],paired
        assert json.loads((state/"serve.json").read_text())=={"owner":"local","host":HOST,"operators":True}
        assert request("connections")["serve"]["access"]["operators"] is True
        # Operator devices are the owner, over IPv4 or IPv6 and in the browser.
        status,kind,body=owner(laptop)
        assert status==200 and json.loads(body)["is_owner"],body[:300]
        assert json.loads(owner(v6)[2])["is_owner"]
        status,kind,body=visit("/",laptop)
        assert status==200 and kind.startswith("text/html") and b"project access needed" not in body.lower(),status
        assert owner(laptop,extra=[("origin",f"https://{HOST}")])[0]==200
        # Everything else stays on the no-access page or is refused.
        status,kind,body=visit("/",ci)
        assert status==403 and kind.startswith("text/html") and b"<html" in body.lower(),(status,kind)
        for ip,extra,host in [(ci,(),HOST),(None,(),HOST),("100.64.0.99",(),HOST),("100.64.0.20",(),HOST),
                ("100.64.0.21",(),HOST),("100.64.0.22",(),HOST),
                (laptop,[("x-forwarded-for",laptop)],HOST),(laptop+", "+laptop,(),HOST),(laptop+":443",(),HOST),
                (laptop,[("tailscale-funnel-request","?1")],HOST),(laptop,[("origin","https://localhost")],HOST),
                (laptop,(),"other.example.ts.net"),(laptop,(),HOST+":8443"),
                # Forged identity from a device without the operator tag.
                (ci,[("x-real-ip",laptop),("forwarded",f"for={laptop}"),("tailscale-user-name","Owner"),
                     ("tailscale-node","laptop.example.ts.net")],HOST)]:
            status=owner(ip,extra=extra,host=host)
            assert status[0]==403,(ip,extra,host,status)
        request("state",remote="forged@example.test",headers={"x-forwarded-for":laptop},status=403)
        # A failed lookup refuses.
        nodes.write_text(json.dumps({**fleet,"fail":True,"100.64.0.10":{"name":"late","tags":operator}}))
        assert refused(owner("100.64.0.10"))
        # Removing the tag refuses the device once the short lookup cache expires.
        nodes.write_text(json.dumps({**fleet,laptop:{"name":"laptop","tags":["tag:example"]}}))
        time.sleep(21)
        assert refused(owner(laptop)) and refused(visit("/",laptop))
        nodes.write_text(json.dumps(fleet))
        assert tailnet().stdout.splitlines()==[f"Open https://{HOST}"]
        kept=tailnet("--no-operators","--yes")
        assert kept.returncode==1 and kept.stderr.strip()=="Error: That would leave no access. Use --off to turn remote access off.",kept
        # --off removes it.
        off=tailnet("--off")
        assert off.returncode==0 and not (state/"serve.json").exists(),off
        assert refused(owner(v6))
        # A login pairing alone leaves operator devices out; the login works as before.
        login=tailnet("--no-operators","--owner",OWNER,"--yes")
        assert login.returncode==0 and login.stdout.splitlines()[1]==f"Paired {HOST} with {OWNER}.",login
        assert json.loads((state/"serve.json").read_text())=={"owner":OWNER,"host":HOST}
        assert refused(owner(v6)) and request("state",remote=OWNER)["user"]==OWNER
        request("connections/serve",{"enable":False,"host":HOST})
        # Both together: the operator choice, then the named login.
        both=tailnet("--operators","--owner",OWNER,"--yes")
        assert both.returncode==0 and both.stdout.splitlines()[1]==(
            f"Paired {HOST} with {OWNER} and devices tagged tag:sf-operator."),both
        assert json.loads((state/"serve.json").read_text())=={"owner":OWNER,"host":HOST,"operators":True}
        assert json.loads(owner(v6)[2])["is_owner"] and request("state",remote=OWNER)["user"]==OWNER
        stop()
        launch()
        assert json.loads(owner(v6)[2])["is_owner"]
        assert tailnet("--off").returncode==0 and refused(owner(v6))
        # At a terminal: the operator question first, then an optional login picked from the tailnet's.
        names=state/"fixture-logins"
        names.write_text("tester@example.com\n")
        both=typed("y\ny\ny\n")
        assert both.returncode==0 and both.stdout.startswith(
            f"Give devices tagged tag:sf-operator full owner access through {HOST}? [y/N] "
            "Also give a Tailscale login access, for a phone? [y/N] "
            f"Give tester@example.com full owner access through {HOST}? [y/N] "
            f"{uses(443)}\nPaired {HOST} with tester@example.com and devices tagged tag:sf-operator.\n"),both
        assert tailnet("--off").returncode==0
        alone=typed("y\nn\n")
        assert alone.returncode==0 and f"Paired {HOST} with devices tagged tag:sf-operator.\n" in alone.stdout,alone
        assert tailnet("--off").returncode==0
        names.unlink()
        neither=typed("n\n")
        assert neither.returncode!=0 and not (state/"serve.json").exists() and neither.stderr.strip().splitlines()[-1]==(
            "Error: This device is tagged: run again with --owner YOUR_LOGIN (your Tailscale login)."),neither
    finally:
        tagged.unlink(missing_ok=True)
        nodes.unlink(missing_ok=True)
        (state/"fixture-logins").unlink(missing_ok=True)
        (state/"fixture-serve").unlink(missing_ok=True)
    print("✓ Operator-tagged devices are the owner only on a tag:sf-server pairing; others, forgeries and failed lookups are refused",flush=True)


def watching(ip=None,login=None):
    """An open events socket as a tailnet visitor, by operator-device address or by login."""
    import base64
    sock=socket.create_connection(("127.0.0.1",proxy_port()),timeout=5)
    lines=["GET /api/events HTTP/1.1",f"Host: {HOST}",f"X-Forwarded-Host: {HOST}","X-Forwarded-Proto: https",
           "Connection: Upgrade","Upgrade: websocket","Sec-WebSocket-Version: 13",
           "Sec-WebSocket-Key: "+base64.b64encode(os.urandom(16)).decode()]
    lines.append(f"X-Forwarded-For: {ip or '100.64.0.50'}")
    if login:
        lines.append(f"Tailscale-User-Login: {login}")
    sock.sendall(("\r\n".join(lines)+"\r\n\r\n").encode())
    head=b""
    while b"\r\n\r\n" not in head:
        head+=sock.recv(1)
    assert head.startswith(b"HTTP/1.1 101"),head
    return sock


def cut(sock):
    """Whether the server ends this socket now, saying why."""
    seen=b""
    try:
        while True:
            more=sock.recv(4096)
            if not more:
                break
            seen+=more
    except socket.timeout:
        return False
    finally:
        sock.close()
    return b"access-changed" in seen


def pair_access():
    # On a paired server the access flags change who gets in, in place: the
    # address, the port and the Serve route stay exactly as they were.
    tagged,nodes,served=state/"fixture-tagged",state/"fixture-nodes",state/"fixture-serve"
    laptop="100.64.0.7"
    other="second@example.com"
    nodes.write_text(json.dumps({laptop:{"name":"laptop","tags":["tag:sf-operator"]}}))
    tagged.write_text("tag:sf-server")
    op="devices tagged tag:sf-operator"
    owner=lambda ip: visit("/api/state",ip)
    saved=lambda: json.loads((state/"serve.json").read_text())
    opened=f"Open https://{HOST}"

    def steady(result,lines):
        assert result.returncode==0 and result.stdout.splitlines()==lines,result
        assert served.read_text()==route and saved().get("host")==HOST and "port" not in saved(),result

    def unchanged(result,code,line):
        assert result.returncode==code and result.stderr.strip().splitlines()==["Error: "+line],result
        assert served.read_text()==route and saved()==record and request("connections")["serve"]["access"]==record

    try:
        paired=tailnet("--no-operators","--owner",OWNER,"--yes")
        assert paired.returncode==0,paired
        route,record=served.read_text(),saved()
        assert record=={"owner":OWNER,"host":HOST}
        assert visit("/api/state",laptop)[0]==403
        # Without a terminal a change needs --yes; nothing is guessed or applied.
        unchanged(tailnet("--operators"),3,f"Run again with --yes to give {op} full owner access through {HOST}.")
        assert visit("/api/state",laptop)[0]==403
        # Operators are added without a restart; the login keeps working.
        mine=watching(login=OWNER)
        added=tailnet("--operators","--yes")
        steady(added,["Added "+op+".",opened])
        assert saved()=={"owner":OWNER,"host":HOST,"operators":True}
        assert request("connections")["serve"]["access"]==saved()
        assert json.loads(owner(laptop)[2])["is_owner"] and request("state",remote=OWNER)["user"]==OWNER
        assert cut(mine),"a visitor's open socket ends when the pairing changes"
        route,record=served.read_text(),saved()
        # The same flags again change nothing and say nothing extra.
        steady(tailnet("--operators","--yes"),[opened])
        steady(tailnet("--owner",OWNER),[opened])
        # Removing the owner login keeps the operator devices.
        steady(tailnet("--no-owner","--yes"),[f"Removed the owner login {OWNER}.",opened])
        route,record=served.read_text(),saved()
        assert record=={"owner":"local","host":HOST,"operators":True}
        request("state",remote=OWNER,status=403)
        assert json.loads(owner(laptop)[2])["is_owner"]
        # The last way in is never removed: one line points at --off.
        unchanged(tailnet("--no-operators","--yes"),1,"That would leave no access. Use --off to turn remote access off.")
        assert json.loads(owner(laptop)[2])["is_owner"]
        # A login is set again, replaced, and the old one is refused on its next request.
        steady(tailnet("--owner",OWNER,"--yes"),[f"Owner login is now {OWNER}.",opened])
        assert request("state",remote=OWNER)["user"]==OWNER
        route=served.read_text()
        old=watching(login=OWNER)
        device=watching(ip=laptop)
        swapped=tailnet("--owner",other,"--yes")
        steady(swapped,[f"Owner login is now {other}.",opened])
        assert saved()=={"owner":other,"host":HOST,"operators":True}
        assert cut(old) and cut(device)
        request("state",remote=OWNER,status=403)
        assert request("state",remote=other)["user"]==other
        # Checks stay: a bad login, a missing tag and a refused question change nothing.
        route,record=served.read_text(),saved()
        bad=tailnet("--owner","not a login","--yes")
        assert bad.returncode!=0 and "Use your Tailscale login" in bad.stderr and saved()==record,bad
        tagged.write_text("tag:example")
        unchanged(tailnet("--operators","--yes"),1,"Add tag:sf-server to this device in Tailscale, then run this again.")
        tagged.write_text("tag:sf-server")
        # At a terminal one question says exactly what changes.
        declined=typed("n\n","--no-operators")
        assert declined.returncode==3 and declined.stdout==f"Remove access for {op} through {HOST}? [y/N] ",declined
        assert saved()==record and served.read_text()==route
        removed=typed("y\n","--no-operators")
        assert removed.returncode==0 and removed.stdout==(f"Remove access for {op} through {HOST}? [y/N] "
            f"Removed {op}.\n{opened}\n"),removed
        assert saved()=={"owner":other,"host":HOST} and served.read_text()==route
        assert visit("/api/state",laptop)[0]==403
        unchanged_no_op=tailnet("--no-operators")
        assert unchanged_no_op.stdout.splitlines()==[opened]
        both=typed("y\n","--operators","--owner",OWNER)
        assert both.stdout.startswith(f"Give {op} and {OWNER} full owner access and remove access for {other} through {HOST}? "
            if False else f"Give {op} and {OWNER} full owner access through {HOST} and remove access for {other}? [y/N] "),both
        assert both.returncode==0 and both.stdout.endswith(f"[y/N] Added {op}.\nOwner login is now {OWNER}.\n{opened}\n"),both
        # setup passes the same flags to the same code.
        assert tailnet("--off").returncode==0
        # The address and port of a pairing on its own port stay through every change.
        served.unlink(missing_ok=True)
        on=tailnet("--operators","--no-owner","--port","39460")
        assert on.returncode==0 and on.stdout.splitlines()[:2]==[uses(39460),f"Paired {HOST}:39460 with {op}."],on
        route=served.read_text()
        step=tailnet("--owner",OWNER,"--yes")
        assert step.stdout.splitlines()==[f"Owner login is now {OWNER}.",f"Open https://{HOST}:39460"],step
        assert saved()=={"owner":OWNER,"host":HOST,"port":39460,"operators":True} and served.read_text()==route
        step=tailnet("--no-operators","--yes")
        assert step.stdout.splitlines()==[f"Removed {op}.",f"Open https://{HOST}:39460"],step
        assert saved()=={"owner":OWNER,"host":HOST,"port":39460} and served.read_text()==route
        assert tailnet("--off").returncode==0
    finally:
        tagged.unlink(missing_ok=True)
        nodes.unlink(missing_ok=True)
        served.unlink(missing_ok=True)
        subprocess.run(["scripts/subfloor","cli","tailnet","--off"],env=env,stdin=subprocess.DEVNULL,capture_output=True)
    print("✓ A paired server changes who has access in place: operators added and removed, the owner login set, replaced and removed, the last way in kept, and removed visitors cut off",flush=True)


def tunnel_ports():
    # Any local port forwarded with ssh -L reaches the owner; Origin must still match that exact Host.
    for host in ("127.0.0.1:8080","localhost:8080","127.0.0.1",f"localhost:{port}"):
        assert request("state",headers={"host":host,"origin":"http://"+host})["is_owner"]
        assert request("state",headers={"host":host})["is_owner"]
    for host,origin in (("127.0.0.1:8080",f"http://127.0.0.1:{port}"),(f"127.0.0.1:{port}","http://127.0.0.1:8080"),
                        ("evil.example:8080","http://evil.example:8080"),(f"evil.example:{port}",None),
                        ("127.0.0.2:8080",None),("localhost:0",None),("localhost:99999",None),("127.0.0.1:",None)):
        request("state",headers={"host":host,**({"origin":origin} if origin else {})},status=403)
    print("✓ Loopback accepts any tunnel port and still pins Origin to the exact Host",flush=True)


def background(project):
    pid=project["id"]
    url="projects/"+pid
    new={"kind":"build","prompt":"queue background"}
    def sc(*args,status=0):
        proc=subprocess.run(["./sc","job",args[0],"--json",*map(str,args[1:])],env=env,timeout=20,
                            stdout=subprocess.PIPE,stderr=subprocess.PIPE,text=True)
        assert proc.returncode==status,(proc.stderr,proc.stdout)
        return json.loads(proc.stdout)
    def start(*command,timeout=10):
        return sc("start","--project",pid,"--timeout",timeout,"--label","Task","--",*command)["id"]
    def check(i,expect,limit=15):
        for _ in range(limit*10):
            data=request(f"jobs/{i}")
            if data["state"]==expect: return data
            if data["state"] not in ("queued","running"): break
            time.sleep(.1)
        raise AssertionError((expect,data))
    key=str(uuid.uuid4())
    payload={"argv":["printf","%s","literal text $(exit 4)"],"request_key":key,"label":"arg test","timeout":8}
    request(url+"/jobs",payload,remote=USER,status=403)
    request(url+"/jobs",{**payload,"timeout":0},status=400)
    one=request(url+"/jobs",payload)
    assert request(url+"/jobs",payload)["id"]==one["id"]
    first=check(one["id"],"succeeded")
    assert not first["source_run"] and "work_ref" not in first and "feature_ref" not in first
    assert first["log"]=="literal text $(exit 4)" and first["exit_code"]==0 and "argv" not in first
    request("jobs/"+str(first["id"]),remote=USER,status=404)
    request(f"jobs/{first['id']}/kill",{},remote=USER,status=404)
    assert not request(url+"/jobs",remote=USER)["jobs"]
    # The suite's private network and its fixture agent's sandbox see only
    # the job's filesystem, not the running server or the other project.
    other=repo.parent/"fresh"
    assert state.is_dir() and other.is_dir()
    nested=start("unshare","-rn","bwrap","--dev-bind","/","/","sh","-ec",
                 'test -f calculator.py; test ! -e "$1"; test ! -e "$2"; test ! -e "$3"',
                 "sh",state,other,ROOT/"target/debug/subfloord")
    check(nested,"succeeded")
    print("✓ A job starts a nested sandbox without exposing the server, state or another project",flush=True)
    # Compiled code of one job is there for the next. Nothing else is.
    with (repo/".git/info/exclude").open("a") as ignored: ignored.write("target/\n*.left\n")
    built=start("sh","-ec","mkdir target; echo tag > target/CACHEDIR.TAG; echo compiled > target/object; "
                "echo x > new; echo x > old.left; echo x >> calculator.py")
    check(built,"succeeded")
    warm=start("sh","-ec","test \"$(cat target/object)\" = compiled; test ! -e new; test ! -e old.left; ! grep -qx x calculator.py")
    check(warm,"succeeded")
    folder=state/"kept-builds"/pid
    assert (folder/"1/checkout/target/object").is_file() and folder.parent.stat().st_mode & 0o777==0o700
    print("✓ The next job of a project finds the compiled code of the last and nothing else it left",flush=True)
    i=start("sh","-ec","test -z \"$SF_STATE$SF_DATABASE_URL\"; test ! -f /etc/shadow; head -c 90000 /dev/zero; echo last-line; exit 7")
    assert sc("wait",i,"--for",8,status=1)["exit_code"]==7
    tail=sc("tail",i,"--lines",1)
    assert tail["state"]=="failed" and tail["log"].endswith("last-line")
    assert len(request(f"jobs/{i}")["log"])<33000
    long=start("sleep","60",timeout=1)
    check(long,"timed_out")
    long=start("sleep","60")
    check(long,"running")
    queued=start("echo","no")
    assert sc("status",queued)["state"]=="queued"
    assert sc("kill",queued)["state"]=="cancelled"
    assert sc("kill",long)["cancel_requested"]
    check(long,"cancelled")
    assert len(sc("list","--project",pid)["jobs"])>=5
    # A turn asks the host which program uses a port or the memory: names, no command lines.
    holder=subprocess.Popen([sys.executable,"-c","import socket,sys,time\ns=socket.create_server(('127.0.0.1',0))\n"
                             "print(s.getsockname()[1],flush=True)\ntime.sleep(300)","hidden-argument"],
                            stdout=subprocess.PIPE,text=True)
    try:
        port=holder.stdout.readline().strip()
        asked=request(url+"/runs",{"kind":"ask","prompt":f"Which program uses port {port} here?"})
        said=wait_for(asked,"complete",timeout=60)["answer"]
    finally:
        holder.kill()
        holder.wait()
    assert re.search(rf"^Port {port}: python",said,re.M) and "Port 1: free" in said,said
    assert re.search(r"^ +[\d.]+ GiB  \S",said,re.M) and re.search(rf"^ +{port}  python",said,re.M),said
    assert "hidden-argument" not in said and "socket" not in said,said
    print("✓ An agent learns which program uses a port or the memory, by name only",flush=True)
    assert not sql("SELECT argv FROM background_jobs WHERE argv IS NOT NULL")
    print("✓ Detached command queue, exact argv, job ownership, bounded tail, timeout, wait and cancellation",flush=True)
    started=request(url+"/runs",{**new,"prompt":"queue background two commands handled"})
    run=wait_for(started,"verified")
    assert [j["state"] for j in run["jobs"]]==["succeeded","failed"],run
    for _ in range(60):
        run=request("state?conversation="+started["conversation_id"])["runs"][0]
        if run["job_wake"]!="pending": break
        time.sleep(.1)
    assert run["job_wake"]=="off",run
    assert "changed by job" not in (Path(run["worktree"])/"calculator.py").read_text()
    assert len(request("state?conversation="+started["conversation_id"])["runs"])==1
    empty=wait_for(request(url+"/runs",{"kind":"build","prompt":"No background checks"}),"verified")
    assert not empty["jobs"] and empty["job_wake"]=="off" and not empty["job_followup"],empty
    started=request(url+"/runs",{**new,"prompt":"queue background five commands"})
    run=wait_for(started,"verified")
    assert run["job_wake"]=="pending" and len(run["jobs"])==5
    partial=False
    for _ in range(450):
        history=request("state?conversation="+started["conversation_id"])["runs"]
        states=[j["state"] for j in history[0]["jobs"]]
        if any(s in ("queued","running") for s in states):
            assert len(history)==1,history
            partial |= any(s in ("succeeded","failed") for s in states)
        if len(history)>1 and history[-1]["status"] not in ("queued","running"): break
        time.sleep(.1)
    assert partial and len(history)==2 and history[0]["job_wake"]=="queued" and history[1]["job_parent"]==run["id"], history
    assert history[1]["status"]=="verified" and history[1]["context_stats"]["resumed"],history[1]
    assert states==["failed","succeeded","failed","succeeded","failed"],states
    assert len(history[1]["jobs"])==1 and history[1]["job_wake"]=="off",history[1]
    assert check(history[1]["jobs"][0]["id"],"succeeded")["wake"]=="off"
    receipt=request("jobs/"+str(run["jobs"][0]["id"]))
    assert receipt["follow_up"]==history[1]["id"] and receipt["follow_up_status"]=="verified"
    assert receipt["run_kind"]=="build" and receipt["work_ref"]==history[0]["work_ref"]==history[1]["work_ref"]
    request("jobs/"+str(receipt["id"]),remote=USER,status=404)
    assert not request(url+"/jobs",remote=USER)["jobs"]
    started=request(url+"/runs",{**new,"prompt":"queue background long command"})
    run=wait_for(started,"verified")
    task=run["jobs"][0]["id"]
    request(f"jobs/{task}/kill",{})
    check(task,"cancelled")
    started=request(url+"/runs",{**new,"prompt":"queue background slowly"})
    run=wait_for(started,"verified")
    wait_for(request(url+"/runs",{"kind":"build","prompt":"Follow my newer instruction","conversation_id":started["conversation_id"]}),"verified")
    check(run["jobs"][0]["id"],"succeeded")
    for _ in range(60):
        stopped=[request(f"jobs/{job}") for job in (task,run["jobs"][0]["id"])]
        if all(j["wake"]=="skipped" for j in stopped): break
        time.sleep(.1)
    assert all(j["wake"]=="skipped" and not j["follow_up"] for j in stopped),stopped
    assert not sql("SELECT id FROM runs WHERE job_wake='pending'")
    lost=start("sleep","60")
    check(lost,"running")
    sql(f"UPDATE background_jobs SET finished_at=now()-interval '25 hours' WHERE id={first['id']}")
    stop()
    launch()
    assert len(request("state?conversation="+history[0]["conversation_id"])["runs"])==2
    again=check(lost,"running")
    assert again["restarts"]==1 and again["exit_code"] is None
    request(f"jobs/{lost}/kill",{})
    check(lost,"cancelled")
    expired=request(f"jobs/{first['id']}")
    assert expired["expired"] and expired["log"] is None and expired["exit_code"]==0
    assert "work_ref" not in expired and request("jobs/"+str(receipt["id"]))["work_ref"]==receipt["work_ref"]
    print("✓ Five staggered results, one automatic follow-up after the final result, no wake for handled or absent jobs, no recursion or replay, cancellation and supersession",flush=True)


def commit_fixture(repo):
    subprocess.run(["git","add","."],cwd=repo,check=True)
    subprocess.run(["git","-c","user.name=Test","-c","user.email=test@example.test",
                    "-c","core.hooksPath=/dev/null","commit","-qm","fixture"],cwd=repo,check=True)


def exercise(root):
    assert request("state")["projects"] == []
    if "--maintenance-ui" in sys.argv:
        subprocess.run(["node", "tests/fresh_settings.mjs", str(port)], check=True)
        assert not request("state")["projects"] and not request("maintenance/defaults")["projects"]
    request("state", status=403, headers={"Origin":"https://other.invalid"})
    request("state", status=403, headers={"host":"untrusted.invalid"})
    request("state", status=403, headers={"tailscale-user-login":OWNER})
    request("state", status=403, remote=USER)
    if disk_test:
        import disk
        fixture = disk
        if "--disk-ui" in disk_test:
            import disk_ui as fixture
        ctx = sys.modules[__name__]
        fixture.exercise(ctx, *disk.projects(ctx, root))
        return
    if "--ops-server" in sys.argv or "--ops-ui" in sys.argv or "--ops-onboard" in sys.argv or "--ops-fleet" in sys.argv or "--ops-limits" in sys.argv or "--ops-limits-ui" in sys.argv:
        ops_fixture.exercise(sys.modules[__name__], root)
        return
    if "--docs" in sys.argv:
        import docs
        docs.before_project(sys.modules[__name__])
    if "--analytics-replay" in sys.argv:
        import analytics_replay
        analytics_replay.exercise(sys.modules[__name__], root)
        return
    browser = "--browser" in sys.argv or "--browser-only" in sys.argv
    if browser and "--context" not in sys.argv and "--retries" not in sys.argv:
        subprocess.run(["node","tests/browser.mjs",str(port),str(root),CHECK],check=True)
        project = request("state")["projects"][0]
        if suite == "browser":
            # The receipt and history browser checks each have their own seed.
            assert project["path"] == str(root) and project["mode"] == "small"
            return
    else:
        project = request("projects",{"name":"Calculator","path":str(root),"verify":CHECK})
    if "--desktop" in sys.argv:
        import desktop
        desktop.exercise(port, project, request, wait_for, await_input)
        return
    new_path = root.parent/"fresh"
    request("projects",{"path":str(new_path),"create":True},remote=USER,status=403)
    assert not new_path.exists()
    # Both borrowers run builds in worktrees, so each needs the fixture
    # guard and the input to its saved check in its own committed tree.
    second_borrower = "--testbox" in sys.argv or "--test-files" in sys.argv
    fresh=request("projects",{"path":str(new_path),"create":True,"verify":CHECK if second_borrower else ""})
    if second_borrower or {"--helpers", "--decision-learning", "--joined-pass"} & set(sys.argv):
        for name in (".test-repository", "calculator.py"):
            (new_path / name).write_bytes((root / name).read_bytes())
        commit_fixture(new_path)
    assert fresh["mode"]=="solo" and fresh["name"]=="fresh"
    assert subprocess.check_output(["git","-C",str(new_path),"branch","--show-current"],text=True).strip()=="main"
    request("projects",{"path":str(root),"create":True},status=409)
    other=request("state?project="+fresh["id"])
    assert not other["runs"] and not other["decisions"]
    if "--legacy" in sys.argv:
        import legacy
        legacy.check(sys.modules[__name__], project, fresh, root)
        return
    if "--legacy-ui" in sys.argv:
        import legacy_ui
        legacy_ui.check(sys.modules[__name__], project, fresh, root)
        return
    pid=project["id"]
    project.pop("environment_revision", None)
    url=f"projects/{pid}"
    request("projects",{"path":str(root)},status=409)
    def turn(kind,prompt,**args):
        return request(url+"/runs",{"kind":kind,"prompt":prompt,**args})
    request(url,{**project,"mode":"solo"})
    request(url+"/runs",{"kind":"sprint","prompt":"should fail"},status=400)
    if teammates_test:
        import teammates
        teammates.exercise(sys.modules[__name__], project, fresh)
        return
    membership(url,pid)
    if "--project-metadata" in sys.argv:
        import project_metadata
        project_metadata.exercise(sys.modules[__name__], project, fresh)
        return
    if references_test:
        references_fixture.exercise(sys.modules[__name__], project, fresh)
        return
    if "--ops-admin" in sys.argv:
        ops_fixture.exercise(sys.modules[__name__], project, fresh, root)
        return
    if "--sprint-go" in sys.argv:
        import sprint_go
        sprint_go.exercise(sys.modules[__name__], project, fresh)
        return
    if "--sprint-go-ui" in sys.argv:
        import sprint_go_ui
        sprint_go_ui.check(request, sql, wait_for, project, fresh, port)
        return
    if "--defaults" in sys.argv:
        import defaults
        defaults.exercise(sys.modules[__name__], project, fresh)
        return
    if "--global-defaults" in sys.argv:
        import global_defaults
        global_defaults.exercise(sys.modules[__name__], project, fresh)
        return
    if "--global-defaults-ui" in sys.argv:
        import global_defaults_ui
        global_defaults_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--defaults-ui" in sys.argv:
        import defaults_ui
        defaults_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--token-analytics" in sys.argv:
        import token_analytics
        token_analytics.exercise(sys.modules[__name__], project, fresh)
        return
    if "--communication" in sys.argv:
        import communication
        communication.exercise(sys.modules[__name__], project, fresh)
        return
    if "--messages" in sys.argv:
        import messages
        messages.exercise(sys.modules[__name__], project, fresh)
        return
    if "--communication-ui" in sys.argv:
        import communication_ui
        communication_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--launch-form" in sys.argv:
        import launch_form
        launch_form.exercise(sys.modules[__name__], project, fresh)
        return
    if "--launch-form-ui" in sys.argv:
        import launch_form_ui
        launch_form_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--plan-first" in sys.argv:
        import plan_first
        plan_first.exercise(sys.modules[__name__], project, fresh)
        return
    if "--attach" in sys.argv or "--attach-ui" in sys.argv:
        import attach
        (attach.browse if "--attach-ui" in sys.argv else attach.exercise)(sys.modules[__name__], project, fresh)
        return
    if "--role-starters" in sys.argv:
        import role_starters
        role_starters.exercise(sys.modules[__name__], project, fresh)
        return
    if "--redline" in sys.argv:
        import redline
        redline.exercise(sys.modules[__name__], project, fresh)
        return
    if "--project-stars" in sys.argv:
        import project_stars
        project_stars.exercise(sys.modules[__name__], project, fresh)
        return
    if "--docs" in sys.argv:
        import docs
        docs.exercise(sys.modules[__name__], project, fresh)
        return
    if "--select-model" in sys.argv:
        import select_model_ui
        select_model_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--model-list" in sys.argv:
        import model_list_ui
        model_list_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--diagnostics" in sys.argv:
        import diagnostics
        diagnostics.exercise(sys.modules[__name__], project, fresh)
        return
    if "--diagnostics-ui" in sys.argv:
        import diagnostics_ui
        diagnostics_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--harness-updates" in sys.argv:
        import harness_updates
        harness_updates.exercise(sys.modules[__name__], project, fresh)
        return
    if "--harness-updates-ui" in sys.argv:
        import harness_updates_ui
        harness_updates_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--helpers" in sys.argv:
        import helpers
        helpers.exercise(sys.modules[__name__], project, fresh)
        return
    if "--helpers-ui" in sys.argv:
        import helpers_ui
        helpers_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--streams" in sys.argv:
        import streams
        streams.exercise(sys.modules[__name__], project, fresh)
        return
    if "--flags" in sys.argv:
        import flags
        flags.exercise(sys.modules[__name__], project, fresh)
        return
    if "--streams-ui" in sys.argv:
        import streams_ui
        streams_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--specs" in sys.argv:
        import specs
        specs.check(sys.modules[__name__], project, fresh)
        return
    if "--specs-ui" in sys.argv:
        import specs_ui
        specs_ui.run(sys.modules[__name__], url)
        return
    if "--opencode" in sys.argv:
        import opencode
        opencode.check(sys.modules[__name__], project, fresh)
        return
    if "--default-leads" in sys.argv:
        import default_leads
        default_leads.exercise(sys.modules[__name__], project)
        return
    if "--default-leads-ui" in sys.argv:
        import default_leads
        default_leads.screens(sys.modules[__name__], project)
        return
    if "--opencode-ui" in sys.argv:
        import opencode_ui
        opencode_ui.check(sys.modules[__name__], project, fresh)
        return
    if "--media" in sys.argv:
        import media
        media.exercise(sys.modules[__name__], project)
        return
    if "--checks" in sys.argv:
        import checks
        checks.exercise(sys.modules[__name__], project, fresh)
        return
    if "--checks-ui" in sys.argv:
        import checks_ui
        checks_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--packs" in sys.argv:
        import packs
        packs.exercise(sys.modules[__name__], project, fresh)
        return
    if "--packs-ui" in sys.argv:
        import packs_ui
        packs_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--fleet" in sys.argv:
        import fleet
        fleet.exercise(sys.modules[__name__], project, fresh)
        return
    if "--fleet-ui" in sys.argv:
        import fleet_ui
        fleet_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--bridge" in sys.argv:
        import bridge
        bridge.exercise(sys.modules[__name__], project, fresh)
        return
    if "--bridge-ui" in sys.argv:
        import bridge_ui
        bridge_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--notify" in sys.argv:
        import notify as fixture
        fixture.exercise(sys.modules[__name__], project)
        return
    if "--notify-ui" in sys.argv:
        import notify_ui
        notify_ui.exercise(sys.modules[__name__], project)
        return
    if "--maintenance" in sys.argv:
        import maintenance
        maintenance.exercise(sys.modules[__name__], project, fresh)
        return
    if maintenance_pr_test:
        if "--maintenance-pr-ui" in sys.argv:
            import maintenance_pr_ui as pull
        else:
            import maintenance_pr as pull
        pull.exercise(sys.modules[__name__], project, fresh)
        return
    if event_test:
        if "--event-intake-ui" in sys.argv:
            import event_intake_ui as events
        else:
            import event_intake as events
        events.exercise(sys.modules[__name__], project, fresh)
        return
    if "--maintenance-ui" in sys.argv:
        import maintenance_ui
        maintenance_ui.exercise(sys.modules[__name__], project)
        return
    if "--reviewed-upgrade" in sys.argv:
        import upgrade_review
        upgrade_review.exercise(sys.modules[__name__], project)
        return
    if "--acceptance" in sys.argv:
        import acceptance
        acceptance.exercise(sys.modules[__name__], project, fresh)
        return
    if "--acceptance-ui" in sys.argv:
        import acceptance_ui
        acceptance_ui.exercise(sys.modules[__name__], project, fresh)
        return
    if "--acceptance-pr" in sys.argv:
        import acceptance_pr
        acceptance_pr.exercise(sys.modules[__name__], project, fresh)
        return
    if "--github" in sys.argv:
        import github_pr
        github_pr.exercise(sys.modules[__name__], project, fresh)
        return
    if "--github-ui" in sys.argv:
        import github_pr_ui
        github_pr_ui.exercise(sys.modules[__name__], project)
        return
    if git_push_test:
        import git_push
        git_push.exercise(sys.modules[__name__], project, fresh)
        return
    if release_test:
        import releases
        releases.exercise(sys.modules[__name__], project, fresh)
        return
    if member_keys_test:
        import member_keys
        member_keys.exercise(sys.modules[__name__], project, fresh)
        return
    if private_test:
        import private_details
        private_details.exercise(sys.modules[__name__], project, fresh)
        return
    if boundary_test:
        import github_boundary
        github_boundary.exercise(sys.modules[__name__], project, fresh)
        return
    if pr_watch_test:
        import pr_watch
        pr_watch.exercise(sys.modules[__name__], project, fresh)
        return
    if git_status_test:
        import git_status
        git_status.exercise(sys.modules[__name__], project, fresh)
        return
    if merge_test:
        import merge
        merge.exercise(sys.modules[__name__], project, fresh)
        return
    if draft_pr_test:
        import draft_pr
        draft_pr.exercise(sys.modules[__name__], project, fresh)
        return
    if parallel_test:
        import parallel
        parallel.exercise(sys.modules[__name__], project, fresh)
        return
    if "--stopped-unit" in sys.argv:
        import stopped_unit
        stopped_unit.exercise(sys.modules[__name__], project)
        return
    if sprint_branch_test:
        import sprint_branch
        sprint_branch.exercise(sys.modules[__name__], project, fresh)
        return
    if worktrees_test:
        import worktrees
        worktrees.exercise(sys.modules[__name__], project, fresh)
        return
    if "--git-handoff" in sys.argv:
        import git_handoff
        git_handoff.exercise(sys.modules[__name__], project)
        return
    if "--git-handoff-ui" in sys.argv:
        import git_handoff_ui
        git_handoff_ui.exercise(sys.modules[__name__], project)
        return
    if "--team" in sys.argv:
        import team
        team.exercise(sys.modules[__name__], project)
        return
    if "--scheduler" in sys.argv:
        import scheduler
        scheduler.exercise(sys.modules[__name__], project, fresh)
        return
    if "--units" in sys.argv:
        import units
        units.exercise(sys.modules[__name__], project)
        return
    if "--units-ui" in sys.argv:
        import units_ui
        units_ui.exercise(sys.modules[__name__], project)
        return
    if "--conductor" in sys.argv:
        import conductor_restart
        conductor_restart.exercise(sys.modules[__name__], project)
        return
    if "--questions" in sys.argv:
        import questions
        questions.check(sys.modules[__name__], project, fresh, root)
        return
    if "--limits-policy" in sys.argv:
        import limits_policy
        limits_policy.exercise(sys.modules[__name__], project, fresh)
        return
    if "--questions-cli" in sys.argv:
        import questions_cli
        questions_cli.check(sys.modules[__name__], project)
        return
    if "--questions-ui" in sys.argv:
        import questions_ui
        questions_ui.check(sys.modules[__name__], project, fresh, root)
        return
    if "--compaction" in sys.argv:
        import compaction
        compaction.check(sys.modules[__name__], project, fresh, root)
        return
    if "--position" in sys.argv:
        import position
        position.check(sys.modules[__name__], project, fresh, root)
        return
    if "--position-ui" in sys.argv:
        import position_ui
        position_ui.check(sys.modules[__name__], project, fresh, root)
        return
    if "--compaction-ui" in sys.argv:
        import compaction_ui
        compaction_ui.check(sys.modules[__name__], project, fresh, root)
        return
    if "--check-in" in sys.argv:
        import checkin
        checkin.check(sys.modules[__name__], project, fresh, root)
        return
    if "--check-in-ui" in sys.argv:
        import checkin_ui
        checkin_ui.check(sys.modules[__name__], project, fresh, root)
        return
    if "--vault" in sys.argv:
        import vault
        vault.check(sys.modules[__name__], project, fresh)
        return
    if "--exposure" in sys.argv:
        import exposure
        exposure.check(sys.modules[__name__], project, fresh)
        return
    if {"--decision-learning", "--decision-review", "--review-advice", "--joined-pass"} & set(sys.argv):
        import decision_learning
        decision_learning.check(sys.modules[__name__], project, fresh, review="--decision-review" in sys.argv,
                                advice="--review-advice" in sys.argv, joined="--joined-pass" in sys.argv)
        return
    if "--vault-ui" in sys.argv:
        import vault_ui
        vault_ui.check(sys.modules[__name__], project, fresh)
        return
    if "--research" in sys.argv:
        import research_runs
        research_runs.check(sys.modules[__name__], project, fresh)
        return
    if "--local-access" in sys.argv:
        import local_access
        local_access.check(sys.modules[__name__], project, fresh)
        return
    if "--project-rules" in sys.argv:
        import project_rules
        project_rules.exercise(sys.modules[__name__], project, fresh)
        return
    if "--posture" in sys.argv:
        import posture
        posture.exercise(sys.modules[__name__], project, fresh)
        return
    if "--permissions" in sys.argv:
        import permissions
        permissions.check(sys.modules[__name__], project, fresh)
        return
    if "--ssh-broker" in sys.argv:
        import ssh_broker
        ssh_broker.check(sys.modules[__name__], project, fresh)
        return
    if "--evidence" in sys.argv:
        import evidence
        evidence.exercise(sys.modules[__name__], project, fresh)
        return
    if "--evidence-ui" in sys.argv:
        import evidence_ui
        evidence_ui.check(sys.modules[__name__], project, fresh)
        return
    if "--records" in sys.argv:
        import records
        records.check(sys.modules[__name__], project, fresh)
        return
    if "--research-views" in sys.argv:
        import research_views
        research_views.check(sys.modules[__name__], project, fresh)
        return
    if "--research-ui" in sys.argv:
        import research_ui
        research_ui.check(sys.modules[__name__], project, fresh)
        return
    if "--test-files" in sys.argv:
        import test_files
        test_files.exercise(sys.modules[__name__], project, fresh)
        return
    if "--test-files-ui" in sys.argv:
        import test_files_ui
        test_files_ui.check(sys.modules[__name__], project, fresh)
        return
    if "--testbox" in sys.argv:
        import testbox
        testbox.exercise(sys.modules[__name__], project, fresh)
        return
    if "--components" in sys.argv:
        import components
        components.exercise(sys.modules[__name__], project, fresh)
        return
    if "--browser-pack" in sys.argv:
        import browser_pack
        browser_pack.exercise(sys.modules[__name__], project, fresh)
        return
    if "--testbox-ui" in sys.argv:
        import testbox_ui
        testbox_ui.check(sys.modules[__name__], project, fresh)
        return
    if "--attention-ui" in sys.argv:
        import attention_ui
        attention_ui.check(sys.modules[__name__], project, fresh)
        return
    if "--role-handoff-ui" in sys.argv:
        import role_handoff_ui
        role_handoff_ui.check(sys.modules[__name__], project, fresh)
        return
    if "--footprint" in sys.argv:
        import footprint
        footprint.exercise(sys.modules[__name__], root, pid, fresh["id"])
        return
    if "--events" in sys.argv:
        import footprint
        footprint.seed(sys.modules[__name__], root, pid, fresh["id"])
        profile = Path(request("connections/profile", {"login": USER})["home"])
        (profile / "connected").touch()
        subprocess.run(["node", "tests/events.mjs", str(port), str(state / "proxy-port"),
                        HOST, OWNER, USER, pid, fresh["id"]], check=True, timeout=120)
        return
    if "--retries" in sys.argv:
        import retries
        retries.exercise(sys.modules[__name__], project, fresh["id"], port if browser else None)
        return
    if "--context" in sys.argv or "--browser-only" in sys.argv:
        import context_integrity
        if "--context" in sys.argv:
            context_integrity.continuity(sys.modules[__name__], project)
        context_integrity.exercise(request, wait_for, sql, pid, fresh["id"], USER, port if browser else None)
        return
    if "--outputs" in sys.argv:
        import outputs
        outputs.run(sys.modules[__name__], url)
        return
    if "--outputs-ui" in sys.argv:
        import outputs_ui
        outputs_ui.run(sys.modules[__name__], url)
        return
    if '--progress' in sys.argv:
        import progress
        progress.check(request,sql,wait_for,await_input,root,USER,cli)
        return
    if '--progress-ui' in sys.argv:
        import progress_ui
        progress_ui.check(request,sql,wait_for,await_input,project,port,env)
        return
    if '--converter' in sys.argv:
        import converter
        converter.check(sys.modules[__name__], project, fresh)
        return
    if '--converter-ui' in sys.argv:
        import converter_ui
        converter_ui.check(request,sql,wait_for,project,port,root)
        return
    if '--thinking' in sys.argv:
        import drive
        request(url, {**project, "mode": "small"})
        target = next(e for e in request(url + "/environments")["environments"] if e["id"] == project["machine_id"])
        request(url + "/environments", {"action": "configure", "id": target["id"],
                "revision": target["settings_revision"], "activate": True, "packs": [],
                "verify": "sleep 1.5\n" + CHECK, "live_drive": "sleep 1\n" + drive.HTTP})
        # The page shows a build queued behind one running turn.
        request("server/turns", {"turns": 1})
        subprocess.run(["node", "tests/thinking.mjs", str(port), pid], check=True)
        return
    if '--handoff' in sys.argv:
        import delivery
        delivery.exercise_roles(sys.modules[__name__],project)
        return
    if '--planner-records' in sys.argv:
        import planner_records
        planner_records.exercise(sys.modules[__name__],project)
        return
    if '--drive' in sys.argv:
        import drive
        drive.exercise(sys.modules[__name__],project)
        return
    if '--report' in sys.argv:
        import sprint_report
        sprint_report.exercise(sys.modules[__name__],project)
        return
    if '--delivery' in sys.argv:
        import context_integrity
        import delivery
        delivery.exercise(sys.modules[__name__],project)
        context_integrity.stopped_delivery(sys.modules[__name__],project["id"])
        return
    if '--job-wait' in sys.argv:
        import job_wait
        job_wait.exercise(sys.modules[__name__],project)
        return
    if '--delivery-card' in sys.argv:
        import delivery_card
        delivery_card.exercise(sys.modules[__name__],project)
        return
    if '--yolo' in sys.argv:
        import yolo
        yolo.exercise(sys.modules[__name__],project)
        return
    if '--escalation' in sys.argv:
        import escalation
        escalation.exercise(sys.modules[__name__],project)
        return
    if '--resume' in sys.argv:
        import resume
        resume.exercise(sys.modules[__name__],project,fresh)
        return
    if '--leftovers' in sys.argv:
        import leftovers
        leftovers.exercise(sys.modules[__name__],project)
        return
    if '--limits' in sys.argv:
        import limits
        limits.exercise(sys.modules[__name__],project)
        return
    if '--revoke' in sys.argv:
        connections(url)
        revoke(url)
        return
    if '--routing' in sys.argv:
        routing(url,pid)
        return
    if '--families' in sys.argv:
        import families
        families.check(sys.modules[__name__], project, fresh)
        return
    if '--families-ui' in sys.argv:
        import families_ui
        families_ui.check(sys.modules[__name__], project, fresh)
        return
    if '--starters' in sys.argv:
        import starters
        starters.check(sys.modules[__name__], project, fresh)
        return
    if '--presets' in sys.argv:
        project_presets(url,pid,fresh["id"])
        return
    if '--environments' in sys.argv:
        environments(url,pid,fresh["id"])
        return
    if '--steering-ui' in sys.argv:
        request(url + "/team", {"mode": "small"})
        held = turn("ask", "Long running receipt check", selection={"provider":"codex","workload":"medium"})
        await_input(held)
        subprocess.run(["node", "tests/browser.mjs", str(port), "--steering-ui",
                        json.dumps({"project": pid, "turn": held})], check=True, timeout=60)
        done = wait_for(held, "cancelled")
        assert [i["status"] for i in done["inputs"]] == ["accepted", "accepted", "unconfirmed", "missed"]
        assert [i["files"][0]["name"] for i in done["inputs"] if i.get("unspoken")] == ["confirmed.txt", "queued.txt"]
        accepted, _, _, missed = done["inputs"]
        path = "runs/" + held["id"] + "/steer"
        exact = {"id": accepted["id"], "body": "", "files": [accepted["files"][0]["id"]]}
        assert request(path, exact)["status"] == "accepted"
        request(path, {**exact, "files": [missed["files"][0]["id"]]}, status=409)
        assert accepted["files"][0]["deleted"] and missed["files"][0]["deleted"]
        return
    if '--steering' in sys.argv:
        concurrent_steering(url)
        steering_interrupt(url)
        steering_files(url)
        steering(url)
        return
    if '--jobs' in sys.argv:
        background(project)
        return
    if suite != "default":
        sys.exit(f"No handler for {suite}.")
    request(url,project,remote=USER,status=403)
    request(url+"/admin/overview", remote=USER,status=403)
    other=request("state?project="+fresh["id"],remote=USER)
    assert len(other["projects"])==1 and other["project_id"]==pid
    decision=request(url+"/decisions",{"body":"Original ruling"})
    # A decision is its owner's: a teammate cannot replace it, and nothing waits for an approval.
    request(url+"/decisions",{"body":"Not mine to replace","supersedes":decision["id"]},remote=USER,status=403)
    first=turn("ask","repeat context")
    answer=wait_for(first,"complete")["answer"]
    assert "Original ruling" in answer and "Not mine to replace" not in answer
    request(url+"/decisions",{"body":"Approved numeric results","supersedes":decision["id"]})
    request(url+"/decisions",{"body":"stale update","supersedes":decision["id"]},status=409)
    answer=wait_for(turn("ask","repeat context"),"complete")["answer"]
    assert "Approved numeric results" in answer and "Original ruling" not in answer
    assert not request("state",remote=USER)["conversations"]
    connections(url)
    request("preferences",{"profile":"Reading","style":"Sepia"})
    assert request("state",remote=USER)["preferences"]["style"]=="Dark"
    assert request("state",remote=OWNER)["preferences"]["style"]=="Sepia"
    print("✓ Project permissions, personal settings and active-only decision context", flush=True)

    continuity(url,pid)
    did=project_records(url,pid,fresh)
    result=turn("build","Fix arithmetic and try a forbidden link")
    run=wait_for(result,"verified")
    assert len(run["outputs"])==4 and "Output warning" in run["progress"]
    assert "+    return a + b" in run["diff"]
    assert "a - b" in (root/"calculator.py").read_text()
    assert not subprocess.check_output(["git","-C",str(root),"status","--porcelain"])
    patch="runs/"+result["id"]+"/patch"
    _,content=request(patch,raw=True)
    subprocess.run(["git","-C",str(root),"apply","--check","-"],input=content,check=True)
    request(patch,remote=USER,status=404)
    outputs={o["kind"]:o["url"].removeprefix("/api/") for o in run["outputs"]}
    request(outputs["markdown"],remote=USER,status=404)
    headers,video=request(outputs["video"],raw=True,status=206,headers={"Range":"bytes=2-9"})
    assert len(video)==8 and headers["Content-Range"].startswith("bytes 2-9/")
    request(outputs["video"],raw=True,status=416,headers={"Range":"bytes=999999999-"})
    headers,_=request(outputs["deck"],raw=True)
    assert "sandbox allow-scripts" in headers["Content-Security-Policy"]
    # An authorized second client still has working links after the editing
    # directory is no longer available. Only move our private temporary fixture.
    worktree=Path(run["worktree"])
    assert worktree.parent==state/"worktrees"
    worktree.rename(state/"retired-test-tree")
    assert b"Calculation results" in request(outputs["markdown"],remote=OWNER,raw=True)[1]
    sql(f"UPDATE outputs SET expires_at=now() WHERE run_id='{run['id']}'")
    request(outputs["markdown"],status=410)
    print("✓ Isolated edit, Git patch, local verification, output authorization, seeking and expiry",flush=True)

    request(url,{**project,"mode":"small","dev":"Remote VM"})
    result=turn("sprint","Fix the calculator\nAcceptance criteria\n2+3=5")
    assert "remote dev" in wait_for(result,"blocked")["verification"]
    request(url,{**project,"mode":"small","verify":"exit 7"})
    assert "7" in wait_for(turn("build","Build and check"),"failed")["verification"]
    request(url,{**project,"mode":"small"})
    wait_for(turn("sprint","Fix arithmetic\nAcceptance criteria\n2+3=5"),"verified")
    long=turn("ask","Long running")
    wait_for(long,"running")
    request(url+"/runs",{"conversation_id":long["conversation_id"],"prompt":"conflict","kind":"ask"},status=409)
    queued=turn("ask","Long running")
    request("runs/"+queued["id"]+"/cancel",{})
    wait_for(queued,"cancelled")
    request("runs/"+long["id"]+"/cancel",{})
    wait_for(long,"cancelled")
    long=turn("ask","Long running")
    await_input(long,lambda row: row["live_message"])
    resumed=turn("ask","Fresh queued question")
    stop()
    launch()
    assert wait_for(long,"complete")["resume"]=="restart"
    wait_for(resumed,"complete")
    assert sql(f"SELECT count(*) FROM outputs WHERE run_id='{run['id']}' AND bytes IS NOT NULL")=="0"
    assert request("state")["preferences"]["profile"]=="Reading"
    assert request(url+"/docs/"+did)["body"]=="Updated durable version."
    print("✓ Sprint state, remote fail-closed, queue, cancellation and restart",flush=True)
    revoke(url)
    pair_serve()


def provider_check(root):
    project=request("projects",{"name":"Calculator","path":str(root),"verify":CHECK})
    prompt=("Fix add in calculator.py so it returns the sum for any two numbers. "
            "Change only that file. Keep the public function signature. Leave the change uncommitted.")
    result=request(f"projects/{project['id']}/runs",{"kind":"build","prompt":prompt})
    print("Checking the configured provider on a disposable arithmetic example…", flush=True)
    turn=wait_for(result,"verified",timeout=315)
    assert "calculator.py" in turn["diff"], "No patch for the requested file"
    assert "a - b" in (root/"calculator.py").read_text()
    _,patch=request("runs/"+result["id"]+"/patch",raw=True)
    subprocess.run(["git","-C",str(root),"apply","--check","-"],input=patch,check=True)
    print("✓ Provider edited a worktree, the saved check passed and the patch applies",flush=True)


def private_network():
    """Run again in a network of its own, so ports this computer really uses
    (Tailscale's included) never meet the suite's and suites can run side by
    side. A dummy interface keeps browsers online; with no route out, any
    other connection fails at once instead of waiting. A real provider (--live),
    SF_TEST_NET=host and hosts without user namespaces keep the
    ordinary network."""
    if os.environ.get("SF_TEST_NET") or "--live" in sys.argv:
        return
    ids = [f"--map-user={os.getuid()}", f"--map-group={os.getgid()}"]
    # Installed CLIs keep their test folder in /var/tmp (below): in memory here.
    memory = "mount -t tmpfs -o mode=1777 tmpfs /var/tmp && " if NATIVE else ""
    enter = ["unshare", "--map-root-user", "--net", *(["--mount"] if NATIVE else []), "sh", "-c", memory +
             "ip link set lo up && ip link add d0 type dummy && ip addr add 192.0.2.2/24 dev d0 && "
             'ip link set d0 up && exec "$@"', "sh",
             "unshare", "--user", *ids]
    try:
        if subprocess.run([*enter, "true"], capture_output=True).returncode:
            return
    except FileNotFoundError:
        return
    os.environ["SF_TEST_NET"] = "private"
    os.execvp(enter[0], [*enter, sys.executable, "-B", str(Path(__file__).resolve()), *sys.argv[1:]])


if __name__=="__main__":
    from suites import resolve
    suite = resolve(sys.argv[1:])
    private_network()
    if "--one-server" in sys.argv:
        import one_server
        one_server.exercise()
        sys.exit(0)
    if "--cleanup" in sys.argv:
        if len(sys.argv) != 2:
            sys.exit("Run the cleanup fixture separately.")
        import cleanup
        cleanup.check()
        sys.exit(0)
    if "--update" in sys.argv:
        if len(sys.argv) != 2:
            sys.exit("Run the update fixture separately.")
        # Its own disposable installs, servers and fake release host.
        import update
        update.check()
        sys.exit(0)
    setup_test = "--setup" in sys.argv
    if setup_test:
        if len(sys.argv) != 2:
            sys.exit("Run the setup fixture separately.")
        import install_setup
        install_setup.check()
    disk_test = set(sys.argv) & {"--disk", "--disk-ui"}
    if disk_test and len(sys.argv) != 2:
        sys.exit("Run the disposable disk fixture separately.")
    ops_test = set(sys.argv) & {"--ops-admin", "--ops-server", "--ops-ui", "--ops-onboard", "--ops-fleet", "--ops-limits", "--ops-limits-ui"}
    if ops_test and len(sys.argv) != 2:
        sys.exit("Run each disposable operations fixture separately.")
    sprint_go_test = "--sprint-go" in sys.argv or "--sprint-go-ui" in sys.argv
    if sprint_go_test and len(sys.argv) != 2:
        sys.exit("Run the disposable sprint command fixture separately.")
    defaults_test = set(sys.argv) & {"--global-defaults", "--global-defaults-ui", "--defaults", "--defaults-ui", "--select-model", "--model-list", "--families", "--families-ui", "--token-analytics"}
    if defaults_test and len(sys.argv) != 2:
        sys.exit("Run each disposable delivery and model fixture separately.")
    references_test = set(sys.argv) & {"--references", "--references-ui", "--work-labels", "--work-labels-ui"}
    communication_test = references_test or set(sys.argv) & {"--communication", "--communication-ui", "--docs"}
    native_docs = "--native-docs" in sys.argv
    if (communication_test or native_docs) and len(sys.argv) != 2:
        sys.exit("Run each communication and docs fixture separately.")
    messages_test = "--messages" in sys.argv
    if messages_test and len(sys.argv) != 2:
        sys.exit("Run the disposable role message fixture separately.")
    launch_form_test = bool(set(sys.argv) & {"--launch-form", "--launch-form-ui", "--role-starters", "--plan-first", "--attach", "--attach-ui", "--redline"})
    if launch_form_test and len(sys.argv) != 2:
        sys.exit("Run the disposable launch form fixture separately.")
    role_handoff_test = "--role-handoff-ui" in sys.argv
    if role_handoff_test and len(sys.argv) != 2:
        sys.exit("Run the disposable role handoff fixture separately.")
    vault_test = bool(set(sys.argv) & {"--vault", "--vault-ui", "--attention-ui", "--research", "--research-ui", "--research-views",
                                       "--exposure", "--decision-learning", "--decision-review", "--review-advice", "--joined-pass"})
    if vault_test and len(sys.argv) != 2:
        sys.exit("Run the disposable vault fixture separately.")
    teammates_test = "--teammates" in sys.argv or "--teammates-ui" in sys.argv
    if teammates_test and len(sys.argv) != 2:
        sys.exit("Run the disposable teammates fixture separately.")
    checks_test = "--checks" in sys.argv or "--checks-ui" in sys.argv
    event_test = "--event-intake" in sys.argv or "--event-intake-ui" in sys.argv
    maintenance_pr_test = "--maintenance-pr" in sys.argv or "--maintenance-pr-ui" in sys.argv
    if maintenance_pr_test and len(sys.argv) != 2:
        sys.exit("Run the disposable maintenance PR fixture separately.")
    if event_test and len(sys.argv) != 2:
        sys.exit("Run the private event fixture separately.")
    if checks_test and len(sys.argv) != 2:
        sys.exit("Run the disposable checks fixture separately.")
    packs_test = "--packs" in sys.argv or "--packs-ui" in sys.argv
    if packs_test and len(sys.argv) != 2:
        sys.exit("Run the disposable pack fixture separately.")
    components_test = "--components" in sys.argv or "--browser-pack" in sys.argv
    if components_test and len(sys.argv) != 2:
        sys.exit("Run the disposable add-on component fixture separately.")
    diagnostics_test = "--diagnostics" in sys.argv or "--diagnostics-ui" in sys.argv
    if diagnostics_test and len(sys.argv) != 2:
        sys.exit("Run the disposable diagnostics fixture separately.")
    git_push_test = "--git-push" in sys.argv
    if git_push_test and len(sys.argv) != 2:
        sys.exit("Run the disposable Git push fixture separately.")
    private_test = "--private-details" in sys.argv
    if private_test and len(sys.argv) != 2:
        sys.exit("Run the disposable private details fixture separately.")
    boundary_test = "--github-boundary" in sys.argv
    if boundary_test and len(sys.argv) != 2:
        sys.exit("Run the disposable GitHub boundary fixture separately.")
    pr_watch_test = "--pr-watch" in sys.argv
    if pr_watch_test and len(sys.argv) != 2:
        sys.exit("Run the disposable PR watcher fixture separately.")
    git_status_test = "--git-status" in sys.argv
    if git_status_test and len(sys.argv) != 2:
        sys.exit("Run the disposable Git status fixture separately.")
    merge_test = "--merge" in sys.argv
    if merge_test and len(sys.argv) != 2:
        sys.exit("Run the disposable merge fixture separately.")
    draft_pr_test = "--draft-pr" in sys.argv
    if draft_pr_test and len(sys.argv) != 2:
        sys.exit("Run the disposable draft pull request fixture separately.")
    parallel_test = "--parallel" in sys.argv
    if parallel_test and len(sys.argv) != 2:
        sys.exit("Run the disposable parallel units fixture separately.")
    sprint_branch_test = "--sprint-branch" in sys.argv
    if sprint_branch_test and len(sys.argv) != 2:
        sys.exit("Run the disposable sprint branch fixture separately.")
    worktrees_test = "--worktrees" in sys.argv
    if worktrees_test and len(sys.argv) != 2:
        sys.exit("Run the disposable worktree cleanup fixture separately.")
    member_keys_test = "--member-keys" in sys.argv
    if member_keys_test and len(sys.argv) != 2:
        sys.exit("Run the disposable member keys fixture separately.")
    release_test = "--releases" in sys.argv
    if release_test and len(sys.argv) != 2:
        sys.exit("Run the disposable release fixture separately.")
    acceptance_test = any(flag in sys.argv for flag in ("--acceptance", "--acceptance-ui", "--acceptance-pr", "--reviewed-upgrade"))
    if acceptance_test and len(sys.argv) != 2:
        sys.exit("Run the disposable acceptance fixture separately.")
    fake_notify = maintenance_pr_test or "--notify" in sys.argv or "--notify-ui" in sys.argv or "--acceptance" in sys.argv or "--acceptance-ui" in sys.argv
    if fake_notify and len(sys.argv) != 2:
        sys.exit("Run the loopback notification fixture separately.")
    fake_updates = "--harness-updates" in sys.argv or "--harness-updates-ui" in sys.argv
    if fake_updates and len(sys.argv) != 2:
        sys.exit("Run the disposable harness update fixture separately.")
    if set(sys.argv) & {"--helpers", "--helpers-ui", "--native-mixed"} and len(sys.argv) != 2:
        sys.exit("Run the helper fixture separately.")
    question_test = set(sys.argv) & {"--questions", "--questions-ui", "--questions-cli", "--limits-policy"}
    native_question = set(sys.argv) & {"--native-questions", "--native-claude-questions", "--native-oc-questions"}
    if (question_test or native_question) and len(sys.argv) != 2:
        sys.exit("Run the question fixture separately.")
    if "--native-oc-questions" in sys.argv:
        import native_oc_questions
        native_oc_questions.check()
        sys.exit(0)
    if "--native-opencode" in sys.argv:
        import native_opencode
        native_opencode.check()
        sys.exit(0)
    # An Ask turn has a /tmp of its own. The installed CLIs' profiles and the
    # files they must not reach stay visible outside it, as in a real install.
    with scratch.folder("subfloor-", dir="/var/tmp" if NATIVE else None) as tmp:
        fake_opencode = "--steering" in sys.argv or "--opencode" in sys.argv or "--attach" in sys.argv or "--opencode-ui" in sys.argv or "--select-model" in sys.argv or "--limits" in sys.argv or "--leftovers" in sys.argv or "--permissions" in sys.argv or "--posture" in sys.argv or "--project-rules" in sys.argv or "--ssh-broker" in sys.argv or "--default-leads" in sys.argv or "--default-leads-ui" in sys.argv or "--position" in sys.argv or member_keys_test
        fake_maintenance = event_test or fake_notify or "--maintenance" in sys.argv or "--maintenance-ui" in sys.argv
        fake_github = acceptance_test or fake_maintenance or git_push_test or boundary_test or private_test or pr_watch_test or git_status_test or merge_test or draft_pr_test or parallel_test or sprint_branch_test or worktrees_test or member_keys_test or release_test or "--github" in sys.argv or "--github-ui" in sys.argv
        bridge_test = "--bridge" in sys.argv or "--bridge-ui" in sys.argv
        isolated = setup_test or teammates_test or vault_test or disk_test or question_test or ops_test or sprint_go_test or defaults_test or communication_test or checks_test or packs_test or components_test or "--helpers" in sys.argv or "--helpers-ui" in sys.argv or diagnostics_test or fake_updates or fake_opencode or fake_github or bridge_test or role_handoff_test or messages_test or launch_form_test or "--streams" in sys.argv or "--streams-ui" in sys.argv or "--flags" in sys.argv or "--project-metadata" in sys.argv or "--analytics-replay" in sys.argv or "--local-access" in sys.argv or "--test-files" in sys.argv or "--test-files-ui" in sys.argv
        # Move all writes into the server account's home: a disposable one.
        isolated = isolated or bool(set(sys.argv) & {"--evidence", "--evidence-ui", "--steering-ui"})
        if isolated:
            if "--live" in sys.argv or "--native-steering" in sys.argv or "--native-streams" in sys.argv or "--native-mixed" in sys.argv:
                sys.exit("Run the disposable provider fixture separately.")
            for key in list(os.environ):
                if key not in {"SF_TEST_WEB", "SF_TEST_MIGRATIONS", "SF_SCREENSHOTS", "CHROMIUM", "NODE_DISABLE_COMPILE_CACHE"}:
                    del os.environ[key]
            os.environ.update(HOME=tmp, PATH="/usr/bin:/bin", LANG="C.UTF-8")
        if NATIVE:
            # PATH finds the installed CLIs. Nothing else of this account goes along.
            for key in list(os.environ):
                if key not in {"PATH", "TMPDIR", "SF_CODEX", "SF_CLAUDE"} and not key.startswith("SF_TEST_"):
                    del os.environ[key]
            os.environ.update(HOME=tmp, LANG="C.UTF-8")
        if isolated or NATIVE or "--git-handoff" in sys.argv or "--git-handoff-ui" in sys.argv:
            for key in list(os.environ):
                if key.startswith("GIT_"):
                    del os.environ[key]
            os.environ.update(GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1",
                              GIT_TEMPLATE_DIR="", GIT_ALLOW_PROTOCOL="file")
        state=Path(tmp)/"state"
        repo=Path(tmp)/"calculator"
        repo.mkdir()
        (repo/"package.json").write_text(json.dumps({"scripts":{"dev":"vite"},"devDependencies":{"vite":"^8.0.0"}}))
        (repo/".test-repository").write_text("Subfloor integration test")
        (repo/"calculator.py").write_text("def add(a, b):\n    return a - b\n")
        if "--analytics-replay" in sys.argv:
            import analytics_case
            analytics_case.seed(repo)
        if "--checks" in sys.argv:
            (repo/".gitignore").write_text("dist/\n")
        if not disk_test:
            subprocess.run(["git","init","-q",str(repo)],check=True)
            commit_fixture(repo)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0))
            port=sock.getsockname()[1]
        if (disk_test or set(sys.argv) & {"--families", "--families-ui"}) and port in (39170, 39171):
            sys.exit("Rerun the disposable test on a fresh port.")
        env={k:v for k,v in os.environ.items() if not k.startswith(("SF_","PG","DATABASE_URL"))}
        env.update(SF_PORT=str(port),SF_STATE=str(state),SF_CODEX=str(ROOT/"tests/fixture-codex"),
                   SF_TAILNET_HOST=HOST,SF_OWNER=OWNER,SF_TIMEOUT="40",SF_CLAUDE=str(ROOT/"tests/fixture-claude"))
        # A scratch server beside the operator's own: it claims its state, not the computer.
        env["SF_SCRATCH_SERVER"]="1"
        # Never the FAI Browser of the person running the suite.
        env["FAI_HOME"]=str(Path(tmp)/"fai")
        # The suites play Tailscale Serve from this account. --local-access takes
        # this away to prove what every real server refuses.
        env["SF_TEST_SERVE_PEER"]="1"
        # Page suites sign in on the loopback address.
        os.environ.update(NODE_OPTIONS="--import="+(ROOT/"tests/local_access.mjs").as_uri(),
                          SF_TEST_PORT=str(port),SF_TEST_TOKEN=str(state/"owner/token"))
        # Never the operator's own OpenCode: fixtures that need one configure it.
        env["SF_OPENCODE"]="off"
        # A role without a preset uses the host's Codex. --default-leads tests
        # the models a server starts with.
        env["SF_DEFAULT_LEADS"]="host"
        # The scheduler sizes its caps from memory. Fix it, so a busy test machine
        # never holds work: 16 GiB with 8 GiB free (scratch servers only).
        env.update(SF_MEMORY_TOTAL="16384", SF_MEMORY_AVAILABLE="8192")
        # Nobody answers some questions here: do not wait ten minutes for that.
        env["SF_QUESTION_WAIT"]="30"
        if "--permissions" in sys.argv:
            # A throwaway SSH key and agent in the disposable home only.
            import permissions
            permissions.ssh_setup(env, Path(tmp))
        if "--limits-policy" in sys.argv:
            env["SF_MAX_JOBS"]="3"
        if "--leftovers" in sys.argv:
            env["SF_TIMEOUT"]="2"
        if "--job-wait" in sys.argv:
            env["SF_TIMEOUT"]="3"
        if "--resume" in sys.argv:
            # Seconds this computer slept, and the first gap after an unknown reset.
            env.update(SF_TEST_ASLEEP=str(Path(tmp)/"asleep"), SF_LIMIT_RETRY="4")
        if "--scheduler" in sys.argv or messages_test:
            env["SF_MEMORY_AVAILABLE"]=str(Path(tmp)/"memory-available")
            (Path(tmp)/"memory-available").write_text("8192")
        # Never the operator's real Claude config: the fixture login state lives here.
        claude_config=Path(tmp)/"claude-config"
        claude_config.mkdir()
        env["CLAUDE_CONFIG_DIR"]=os.environ["CLAUDE_CONFIG_DIR"]=str(claude_config)
        if "--reviewed-upgrade" in sys.argv:
            from upgrade_review import previous_tools
            # The extracted package is under ~/.cache. A fresh harness /tmp
            # would hide the Python modules next to the fixture executables.
            env.update(previous_tools(ROOT / "previous-tools", ROOT.name))
        if "--progress-ui" in sys.argv:
            # The synthetic repair is 333s into its run, inside one step's limit.
            env["SF_TIMEOUT"]="420"
        env.update({k:str(ROOT/"tests/fixture-dev") for k in ("SF_VIRSH","SF_TAILSCALE","SF_DEV_SSH","SF_GH")})
        # Add-on downloads never leave this machine: a closed loopback port
        # unless a fixture serves fake releases (--components, --browser-pack).
        env["SF_COMPONENTS_UPSTREAM"]="http://127.0.0.1:9"
        # Update checks, too: never a real release list or remote.
        env["SF_UPDATES_UPSTREAM"]="http://127.0.0.1:9"
        if "--testbox" in sys.argv or "--testbox-ui" in sys.argv:
            import testbox
            testbox.install(sys.modules[__name__])
        if "--ssh-broker" in sys.argv:
            import ssh_broker
            ssh_broker.install(sys.modules[__name__], Path(tmp))
        if packs_test:
            import packs
            packs.install(sys.modules[__name__])
        if "--browser-pack" in sys.argv:
            import browser_pack
            browser_pack.install(sys.modules[__name__])
        elif components_test:
            import components
            components.install(sys.modules[__name__])
        if fake_maintenance:
            import dependabot
            env.update(SF_GH=str(Path(tmp)/"fixture-dependabot"), GH_CONFIG_DIR=str(Path(tmp)/"gh"))
            dependabot.install(sys.modules[__name__])
            if "--acceptance-ui" in sys.argv:
                env["SF_PR_WATCH_SCALE"]="0.01"  # Let the worktree worker see local integration promptly.
            if event_test or maintenance_pr_test:
                import event_intake
                event_intake.install(sys.modules[__name__])
        elif fake_github:
            import github_pr
            env.update(SF_GH=str(Path(tmp)/"fixture-gh"), GH_CONFIG_DIR=str(Path(tmp)/"gh"))
            github_pr.install(sys.modules[__name__])
            if git_push_test or boundary_test or private_test or pr_watch_test or git_status_test or merge_test or draft_pr_test or parallel_test or sprint_branch_test or worktrees_test or member_keys_test or release_test:
                import git_push
                git_push.install(sys.modules[__name__])
            if release_test:
                import releases
                releases.install(sys.modules[__name__])
            if pr_watch_test:
                import pr_watch
                pr_watch.install(sys.modules[__name__])
            if git_status_test:
                import git_status
                git_status.install(sys.modules[__name__])
            if merge_test:
                import merge
                merge.install(sys.modules[__name__])
            if draft_pr_test or parallel_test or sprint_branch_test or worktrees_test:
                import draft_pr
                draft_pr.install(sys.modules[__name__])
            if worktrees_test:
                env["SF_TEST_HOLD_WORKTREES"]="1"
        env.update(SF_TERMINAL=str(state/"fake-terminal"))
        if os.environ.get("SF_TEST_WEB"):
            env["SF_WEB"]=os.environ["SF_TEST_WEB"]
        if fake_opencode:
            import opencode
            opencode.configure(sys.modules[__name__])
        if "--default-leads" in sys.argv or "--default-leads-ui" in sys.argv:
            env["SF_DEFAULT_LEADS"]="roles"
            import default_leads
            env["SF_USAGE_AGE"]=str(default_leads.OLD)  # When a usage reading is old.
        if member_keys_test:
            import member_keys
            member_keys.install(sys.modules[__name__])
        if NATIVE:
            import native_steering
            only = {"--native-docs":"codex", "--native-questions":"codex", "--native-claude-questions":"claude"}
            needs = tuple(v for k,v in only.items() if k in sys.argv) or ("codex","claude")
            env["CODEX_HOME"]=str(Path(tmp)/"no-codex-home")  # Its setup replaces this.
            native_steering.setup(env,Path(tmp),needs)
        live=not NATIVE and "--live" in sys.argv
        if not live and not NATIVE:
            fixture_home=Path(tmp)/"fixture-codex-home"
            fixture_home.mkdir(mode=0o700)
            env.update(CODEX_HOME=str(fixture_home))
        if "--testbox" in sys.argv and not testbox.LIVE:
            import ops_admin
            ops_admin.provider(sys.modules[__name__])
        if "--default-leads" in sys.argv or "--default-leads-ui" in sys.argv:
            import default_leads
            default_leads.install(sys.modules[__name__])
        if "--families" in sys.argv or "--families-ui" in sys.argv:
            import families
            families.install(sys.modules[__name__])
        if "--communication" in sys.argv:
            import communication
            communication.install(sys.modules[__name__])
        if references_test:
            if "--references" in references_test:
                import references as references_fixture
            elif "--references-ui" in references_test:
                import references_ui as references_fixture
            elif "--work-labels" in references_test:
                import work_labels as references_fixture
            else:
                import work_labels_ui as references_fixture
            if hasattr(references_fixture, "install"):
                references_fixture.install(sys.modules[__name__])
        if "--communication-ui" in sys.argv:
            import communication_ui
            communication_ui.install(sys.modules[__name__])
        if "--launch-form-ui" in sys.argv:
            import launch_form_ui
            launch_form_ui.install(sys.modules[__name__])
        if "--plan-first" in sys.argv:
            import plan_first
            plan_first.install(sys.modules[__name__])
        if "--attach" in sys.argv or "--attach-ui" in sys.argv:
            import attach
            attach.install(sys.modules[__name__])
        if "--role-starters" in sys.argv:
            import role_starters
            role_starters.install(sys.modules[__name__])
        if "--redline" in sys.argv:
            import redline
            redline.install(sys.modules[__name__])
        if "--docs" in sys.argv:
            import docs
            docs.install(sys.modules[__name__])
        if "--project-rules" in sys.argv:
            import project_rules
            project_rules.install(sys.modules[__name__])
        if "--posture" in sys.argv:
            import posture
            posture.install(sys.modules[__name__])
        if ops_test:
            if "--ops-admin" in ops_test:
                import ops_admin as ops_fixture
            elif "--ops-server" in ops_test:
                import ops_server as ops_fixture
            elif "--ops-onboard" in ops_test:
                import ops_onboard as ops_fixture
            elif "--ops-fleet" in ops_test:
                import ops_fleet as ops_fixture
            elif "--ops-limits" in ops_test:
                import ops_limits as ops_fixture
            elif "--ops-limits-ui" in ops_test:
                import ops_limits_ui as ops_fixture
            else:
                import ops_ui as ops_fixture
            if hasattr(ops_fixture, "install"):
                ops_fixture.install(sys.modules[__name__])
        if fake_updates:
            import harness_updates
            harness_updates.install(sys.modules[__name__], "--harness-updates-ui" in sys.argv)
        if live:
            env.update(SF_CODEX=os.environ.get("SF_CODEX","codex"),SF_TIMEOUT="300")
            for key in ["SF_MODEL","SF_EFFORT"]:
                if key in os.environ:
                    env[key]=os.environ[key]
        daemon=None
        if fake_notify:
            import notify as fixture
            notify = fixture.Sink(sys.modules[__name__])
        try:
            launch()
            if "--native-questions" in sys.argv:
                import native_questions
                native_questions.exercise(sys.modules[__name__], repo)
            elif "--native-claude-questions" in sys.argv:
                import native_claude_questions
                native_claude_questions.exercise(sys.modules[__name__], repo)
            elif native_docs:
                import native_docs
                native_docs.exercise(sys.modules[__name__], repo)
            elif "--native-mixed" in sys.argv:
                import native_mixed
                native_mixed.exercise(sys.modules[__name__], repo)
            elif "--native-clean-start" in sys.argv:
                import native_clean
                native_clean.exercise(sys.modules[__name__], repo)
            elif "--native-streams" in sys.argv:
                import streams
                streams.native(sys.modules[__name__], repo)
            elif NATIVE:
                native_steering.exercise(repo, request, wait_for, await_input, update, sql)
            elif setup_test:
                # Setup's last step against a real server, the fake Tailscale and a fake sudo.
                install_setup.live(sys.modules[__name__])
            else:
                (provider_check if live else exercise)(repo)
        finally:
            try:
                stop()
                if fake_notify:
                    notify.close()
            finally:
                subprocess.run(["scripts/subfloor","stop"],env=env,check=True)
