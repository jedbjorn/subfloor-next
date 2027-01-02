"""Run via python3 -B tests/integration.py --native-steering.

The two installed CLI harnesses perform real inspection and editing. Model
replies, token counts, planning forecast and reserve headers are scripted.
"""
import json
from pathlib import Path
import runpy
import shlex
import time
import uuid

user_text = runpy.run_path(str(Path(__file__).with_name("native_delivery.py")))["user_text"]

REQUEST = "Restore invoice totals for batch 8177."
PRIOR = "The calculator is used for project Elm."
SPEC = "# Invoice totals\nAdd both inputs. Cover whole and fractional sums and publish a usage example."
UPDATE = "Also check a negative adjustment."
MISSED = "Use integer division instead."
REPORT = "calculator.py subtracts the second line. Correct add(a, b) before testing sums."
TOOL = "private-command-result-6014"
HIDDEN = "private-reasoning-5083"
CONTROL = "outside-unit-1406"
CHECK = "python3 -B test_integer.py\npython3 -B test_fraction.py\ngrep -F 'add(1.25, 0.75)' README.md"
WORK = [
    dict(title="Integer checks",task="Test integer sums.",requires=[4]),
    dict(title="Fractional checks",task="Test fractional fees.",requires=[4]),
    dict(title="Investigate totals",task="Explain the error in calculator.py.",kind="report"),
    dict(title="Fix addition",task="Correct the implementation in calculator.py.",requires=[3]),
    dict(title="Usage example",task="Document both cases in README.md.",requires=[1,2]),
]
RESULTS = {
    3: REPORT,
    4: "Corrected add in calculator.py.",
    1: "Created test_integer.py with a negative adjustment.",
    2: "Created test_fraction.py for fractional fees.",
    5: "Wrote usage examples in README.md.",
}


def meter(used):
    return {"x-codex-primary-used-percent":str(used),
            "x-codex-primary-window-minutes":"300",
            "x-codex-primary-reset-at":str(int(time.time())+600)}


def hold(home, name):
    (home/name).touch()
    until = time.monotonic()+10
    while not (home/(name+"-go")).exists() and time.monotonic()<until:
        time.sleep(.05)


def field(prompt, name):
    return json.loads(prompt.split("\n"+name+": ",1)[1].splitlines()[0])


def assignment(body):
    messages = body.get("input",body.get("messages"))
    current = next(text for text in user_text(reversed(messages)) if REQUEST in text or "\nAssigned unit: " in text)
    return field(current,"Assigned unit")["id"] if "\nAssigned unit: " in current else 0, current


def write_file(handler, model, number, send):
    """Ask the installed Claude CLI to use its actual Write tool."""
    if number==2:
        path = "test_fraction.py"
        text = "from calculator import add\nassert add(1.25, 0.75) == 2\nprint('Fraction check passed')\n"
    else:
        path = "README.md"
        text = "# Totals\nadd(2, 3) returns 5. add(1.25, 0.75) returns 2.\n"
    params = {"file_path":str(Path.cwd()/path),"content":text}
    msg = {"id":f"msg_write{number}","type":"message","role":"assistant","model":model,"content":[],
           "stop_reason":None,"stop_sequence":None,"usage":{"input_tokens":22,"output_tokens":0}}
    send(handler,[
        {"type":"message_start","message":msg},
        {"type":"content_block_start","index":0,
         "content_block":{"type":"tool_use","id":f"toolu_write{number}","name":"Write","input":{}}},
        {"type":"content_block_delta","index":0,
         "delta":{"type":"input_json_delta","partial_json":json.dumps(params)}},
        {"type":"content_block_stop","index":0},
        {"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":None},"usage":{"output_tokens":3}},
        {"type":"message_stop"},
    ])


def respond(handler, body, home, claude, command, api):
    number, prompt = assignment(body)
    if claude:
        results = claude_results(body)
        if number in (2,5):
            if number==2 and not results:
                hold(home,"fallback")
                return api["claude_reply"](handler,body["model"],paths=[Path.cwd()/"test_integer.py"])
            if f"toolu_write{number}" not in results:
                return write_file(handler,body["model"],number,api["send"])
            answer = RESULTS[number]
        else:
            planning = prompt.startswith("Subfloor. Role PLN. Planning.")
            if not results:
                paths = ["candidate/calculator.py"] if planning else ["changes.patch","candidate/README.md"]
                return api["claude_reply"](handler,body["model"],paths=[Path.cwd()/p for p in paths])
            if planning:
                answer = "The saved check can exercise both input types."
                steps = [["plan","spec",SPEC],["plan","estimate","2","5"]]
                for unit in WORK:
                    step = ["plan","unit",unit["title"],unit["task"]]
                    if "kind" in unit:
                        step.append("--report")
                    if "requires" in unit:
                        step += ["--after",",".join(map(str,unit["requires"]))]
                    steps.append(step)
                steps.append(["plan","ready",answer])
            elif prompt.startswith("Subfloor. Role REV."):
                answer = "Both regression checks and the example pass."
                steps = [["review","approve"]]
            else:
                answer = "The conclusion is marked."
                steps = [["conclude","guide","# Invoice sums\nUse add(a, b) to total two lines, including a negative adjustment."],
                         ["conclude","summary","Verified signed and fractional fees together."]]
            if api["marked"](handler,body,True,command,*steps):
                return
        return api["claude_reply"](handler,body["model"],answer=answer)

    inputs = body["input"]
    receipt = f"call_unit{number}"
    complete = any(i.get("type")=="function_call_output" and i["call_id"]==receipt for i in inputs)
    # This is an HTTP quota header consumed by the installed app-server.
    # No database injection, login probes against a provider or live quota.
    handler.unit_headers = meter(94 if number==1 and complete else 12)
    if number==1 and UPDATE not in str(inputs):
        hold(home,"editing")
        answer = "Waiting for the scope update."
    elif not complete:
        if number==3:
            hold(home,"investigating")
            cmd = f"""cat candidate/calculator.py
if touch candidate/write-probe; then echo WRITE_ALLOWED; else echo WRITE_DENIED; fi
if grep . {shlex.quote(str(home.parent/"operator/.pgpass"))}; then echo READ_ALLOWED; else echo READ_DENIED; fi"""
        elif number==4:
            cmd = f"sed -i 's/a - b/a + b/' calculator.py && echo {TOOL}"
        elif number==1:
            test = "from calculator import add\nassert add(2, 3) == 5\nassert add(25, -5) == 20\nprint('Integer check passed')\n"
            cmd = f"cat calculator.py && printf %s {shlex.quote(test)} >test_integer.py"
        else:
            return handler.send_error(400,"Unexpected DEV route")
        tool = {**command(body,cmd),"call_id":receipt,"id":f"fc_unit{number}"}
        if number==4:
            reasoning = {"type":"reasoning","id":"rs_unit","summary":[{"type":"summary_text","text":HIDDEN}]}
            return api["codex_reply"](handler,reasoning,tool)
        return api["codex_reply"](handler,tool)
    else:
        answer = RESULTS[number]
    api["codex_reply"](handler,{"type":"message","id":f"msg_unit{number}","role":"assistant","status":"completed",
                        "phase":"final_answer","content":[{"type":"output_text","text":answer}]})


def claude_results(body):
    return {c["tool_use_id"]:c for msg in body["messages"] for c in msg["content"]
            if isinstance(c,dict) and c["type"]=="tool_result"}


def exercise(root, project, request, wait_for, await_input, update, sql):
    pid = project["id"]
    url = "projects/"+pid
    with (root.parent/"operator/.pgpass").open("x") as control:
        control.write(CONTROL)
    (root.parent/"operator/.pgpass").chmod(0o600)
    current = next(p for p in request("state")["projects"] if p["id"]==pid)
    request(url,{**current,"mode":"small","verify":CHECK})
    dev = {"provider":"codex","model":"local-dev","effort":"medium","workload":"big"}
    claude = {"provider":"claude","model":"sonnet","workload":"medium"}
    request(url+"/presets",{"role":"DEV",**dev,"fallback":{"provider":"claude","model":"sonnet","allow_unknown":True}})
    prior = request(url+"/runs",{"kind":"ask","prompt":PRIOR,"selection":dev})
    wait_for(prior,"complete")
    launch = dict(kind="sprint",prompt=REQUEST,selection={"workload":"big"},reviewer=claude,planner=claude,
                  max_units=5,repairs=0,request_id=str(uuid.uuid4()),conversation_id=prior["conversation_id"])
    turn = request(url+"/runs",launch)
    path = "runs/"+turn["id"]+"/steer"
    codex = root.parent/"codex"
    fallback = root.parent/"claude"

    def active(number, marker, ready=lambda _: True):
        return await_input(
            turn, lambda r: r["delivery"].get("active_unit") == number and marker.exists() and ready(r), 25)

    report = active(3,codex/"investigating")
    assert not report["input_open"]
    request(path,{**update(MISSED),"unit":3},status=409)
    (codex/"investigating-go").touch()
    # The HTTP fixture can mark a unit before the host publishes its input and diff.
    edit = active(1, codex/"editing", lambda r: r["input_open"] and "return a + b" in r["diff"])
    assert edit["input_open"] and "return a + b" in edit["diff"]
    meter_sql = "SELECT used FROM rate_windows WHERE login='local' AND provider='codex' AND bucket='codex' AND minutes=300"
    assert sql(meter_sql)=="12"
    request(path,{**update(MISSED),"unit":4},status=409)
    request(path,update(MISSED),status=409)
    correction = {**update(UPDATE),"unit":1,"stage":"development","round":1}
    request(path,correction)
    await_input(turn,lambda r:r["inputs"] and r["inputs"][-1]["status"]=="accepted")
    (codex/"editing-go").touch()
    switched = active(2, fallback/"fallback", lambda r: r["input_open"])
    assert switched["input_open"] and sql(meter_sql)=="94"
    assert request(path,correction)=={"id":correction["id"],"unit":1,"status":"accepted"}
    request(path,{**update(MISSED),"unit":1},status=409)
    (fallback/"fallback-go").touch()
    run = wait_for(turn,"verified",timeout=45)
    assert request(url+"/runs",launch)==turn
    delivery = run["delivery"]
    assert delivery["stage"]=="concluded" and not delivery.get("active_unit") and not run["jobs"]
    ordered = sorted(delivery["units"],key=lambda u:u["order"])
    assert [u["id"] for u in ordered]==[3,4,1,2,5]
    assert [u["requires"] for u in ordered]==[[],[3],[4],[4],[1,2]]
    assert [u["developer"]["provider"] for u in ordered]==["codex"]*3+["claude"]*2
    assert [u["resumed"] for u in ordered]==[False,True,True,False,True]
    assert all("90%" in u["route_reason"] for u in ordered[3:])
    assert all(u["state"]=="done" and u["summary"]==RESULTS[u["id"]] for u in ordered)
    assert ordered[0]["before"]==ordered[0]["after"]==delivery["plan"]["tree"]
    assert all(a["after"]==b["before"]!=b["after"] for a,b in zip(ordered,ordered[1:]))
    receipt, = delivery["rounds"]
    assert receipt["check"]=="passed" and receipt["verdict"]=="approved"
    assert receipt["tree"]==ordered[-1]["after"] and receipt["developer"]==ordered[-1]["developer"]
    assert all(s in receipt["verification"] for s in ("Integer check passed","Fraction check passed","add(1.25, 0.75)"))
    assert "return a - b" in (root/"calculator.py").read_text() and not (root/"README.md").exists()
    assert (root.parent/"operator/.pgpass").read_text()==CONTROL
    steering, = run["inputs"]
    assert (steering["body"],steering["unit"],steering["provider"],steering["status"])==(UPDATE,1,"codex","accepted")
    assert sql(f"SELECT session_id IS NULL FROM runs WHERE id='{turn['id']}'")=="t"
    frozen = request(url+"/docs/"+delivery["conclusion"]["spec_id"])
    assert frozen["frozen"] and frozen["body"]==SPEC
    _, page = request("runs/"+turn["id"]+"/report",raw=True)
    assert all(u["summary"].encode() in page for u in ordered)
    timing = run["timing"]
    estimate = timing["planner"]
    assert estimate["low_seconds"]==120 and estimate["high_seconds"]==300
    assert estimate["at_ms"]==timing["steps"][0]["ended_ms"]
    assert estimate["actual_seconds"]==(timing["ended_ms"]-estimate["at_ms"])/1000
    assert estimate==next(r["planner"] for r in request(url+"/timing")["runs"] if r["id"]==turn["id"])
    assert [s["stage"] for s in timing["steps"]]==["planning"]+["development"]*5+["checking","review","concluding"]
    for step, unit in zip(timing["steps"][1:6],ordered):
        assert step["unit"]==unit["id"] and step["kind"]==unit["kind"]
        assert step["started_ms"]==unit["started_ms"]<unit["ended_ms"]==step["ended_ms"]

    verify_calls(root,receipt)
    usage = request("models")["recent"][:8][::-1]
    assert [u["step"] for u in usage]==["plan","unit3","unit4","unit1","unit2","unit5","review","conclusion"]
    # The interrupted HTTP attempt before Codex accepted the update is not
    # a completed response. Resuming must not re-count the previous turn.
    for entry,unit,tokens in zip(usage[1:6],ordered,[(100,22,10)]*3+[(66,0,9),(44,0,6)]):
        assert entry["role"]=="DEV" and entry["provider"]==unit["developer"]["provider"]
        assert tuple(entry["usage"][k] for k in ("input_tokens","cached_input_tokens","output_tokens"))==tokens
    print("✓ Native units 3→4→1→2→5. Read-only report, steered Codex resume, 94% reserve handoff, "
          "Claude Write and resume, per-unit usage, combined verification and PLN timing.",flush=True)


def verify_calls(root, receipt):
    def calls(provider):
        return [json.loads(line) for line in (root.parent/provider/"calls").read_text().splitlines() if REQUEST in line]

    report, inspected, edit, edited, resume, steered, tested = calls("codex")
    names = {t.get("name") for t in report["tools"]}
    assert {"exec_command","delegate_subagent"} <= names and "collaboration" not in names, names
    assert report["prompt_cache_key"]!=edit["prompt_cache_key"]==resume["prompt_cache_key"]
    assert all(s in str(inspected["input"][-1]) for s in ("return a - b","WRITE_DENIED","READ_DENIED"))
    assert CONTROL not in str(inspected) and PRIOR not in str(report)
    assert REPORT in assignment(edit)[1] and PRIOR not in assignment(edit)[1]
    assert str(edit["input"]).count(PRIOR) == 1
    assert TOOL in str(edited["input"][-1]) and "return a + b" in str(tested["input"][-1])
    assert edit["tools"]==resume["tools"] and resume["input"][:len(edit["input"])]==edit["input"]
    assert RESULTS[4] in str(resume["input"]) and "PLN spec:" not in assignment(resume)[1]
    assert UPDATE not in str(resume["input"]) and UPDATE in str(steered["input"][-1])

    plan, _, planned, switch, read, wrote, continued, example, rev, seen, _, close, concluded, _ = calls("claude")
    groups = ((plan,planned),(switch,read,wrote,continued,example),(rev,seen),(close,concluded))
    def session(call):
        return json.loads(call["metadata"]["user_id"])["session_id"]
    assert all(len({session(call) for call in group})==1 for group in groups)
    assert len({session(group[0]) for group in groups})==4
    startup = assignment(switch)[1]
    assert PRIOR in startup and UPDATE in startup and field(startup,"PLN spec")==SPEC
    assert [u["summary"] for u in field(startup,"Prior unit results")]==[REPORT,RESULTS[4],RESULTS[1]]
    assert "add(25, -5)" in str(claude_results(read))
    assert RESULTS[2] in str(continued["messages"]) and "PLN spec:" not in assignment(continued)[1]
    assert all(not claude_results(call)[tool].get("is_error") for call,tool in
               ((wrote,"toolu_write2"),(example,"toolu_write5")))
    assert all(token not in str(groups) for token in (TOOL,HIDDEN,MISSED))
    for start, inspected in ((rev,seen),(close,concluded)):
        prompt = assignment(start)[1]
        scope = field(prompt,"Agreed requirements")
        assert scope["accepted_updates_in_order"]==[UPDATE] and scope["spec"]==SPEC
        assert scope["units"][2]["report"]==REPORT
        assert all(text not in prompt for text in (PRIOR,RESULTS[4],RESULTS[1],RESULTS[2],RESULTS[5]))
        assert field(prompt,"Host dev evidence")["verification"]==receipt["verification"]
        assert all(name in str(claude_results(inspected)) for name in
                   ("calculator.py","test_integer.py","test_fraction.py","README.md"))
