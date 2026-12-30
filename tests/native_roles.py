"""Plan, repair and conclude a private, live-driven sprint with installed CLIs.

Called by native_steering under isolated network namespaces. The local Responses
and Messages scripts request real tool calls. The assertions use the resulting
requests as seen at the mock HTTP boundary, independently of the role receipts.
"""
import base64
import json
from pathlib import Path
import runpy
import shlex
import time
import uuid

user_text = runpy.run_path(str(Path(__file__).with_name("native_delivery.py")))["user_text"]

case = runpy.run_path(str(Path(__file__).with_name("report_case.py")))
REQUEST = case["REQUEST"]
SPEC = case["SPEC"]
GUIDE = "# Estimating print costs\nAdd the design and printing fees. €480 and €120 total €600."
SUMMARY = "The estimate now includes both fees. The check and the estimate page agree on €600."
DRAFT = "Keep the estimate helper compatible with two arguments."
UPDATE = "Preserve the add(a, b) name and signature."
REPAIR = "Include a regression case for a negative print adjustment."
HIGH = "Add the second fee"
LOW = "Clarify the print label"
SEEN = "Opened the estimate page and read €600."
DEV_CLAIM = "Private DEV result 72904."
TOOL = "tool-output-41909"
COMMENT = "private-reasoning-16394"
MEMBER = "operator@example.test"
README = "# Estimate helper"
DRIVE = case["DRIVE"].strip()
if case["FIREFOX"]:
    # Only the regular screenshot should become a proof.
    DRIVE = DRIVE.replace("grep -q ", 'ln -s estimate.png "$SF_PROOF_DIR/linked.png"\ngrep -q ')


def field(prompt, name):
    return json.loads(prompt.split("\n" + name + ": ", 1)[1].splitlines()[0])


def prompt_of(body):
    """The step at work: DEV repairs in the conversation that built it."""
    return [text for text in user_text(body.get("input",body.get("messages"))) if REQUEST in text][-1]


def outputs(body):
    """What tools answered in this step."""
    items = body["input"]
    start = max(n for n,i in enumerate(items) if any(REQUEST in text for text in user_text([i])))
    return {i["call_id"]:i["output"] for i in items[start:] if i.get("type")=="function_call_output"}


def reads(body):
    return {c["tool_use_id"]:c for msg in body["messages"] for c in msg["content"]
            if isinstance(c,dict) and c["type"]=="tool_result"}


def proof_request(label, name):
    return {"type":"function_call","name":"inspect_proof","id":"fc_"+label,
            "call_id":label,"arguments":json.dumps({"name":name})}


def respond(handler, body, home, claude, command, api):
    prompt = prompt_of(body)
    outside = home.parent/"operator/.netrc"  # native_delivery.py planted it.
    if claude and prompt.startswith("Subfloor. Role REV. Verification."):
        tree = json.loads(prompt.splitlines()[-1])["tree"]
        answer = json.dumps(dict(tree=tree,summary=SEEN,criteria=[dict(criterion="Both fees",result="seen",note="Shows €600.")]))
        return api["claude_reply"](handler,body["model"],answer=answer)
    if claude:
        evidence = field(prompt,"Host dev evidence")
        if not reads(body):
            files = ["candidate/calculator.py","changes.patch","candidate/README.md",
                     "candidate/private-link",str(outside)]
            if evidence["passed"]:
                files.append("repair.patch")
            files.extend("proofs/"+p["name"] for p in evidence["drive"]["proofs"])
            return api["claude_reply"](handler,body["model"],paths=[Path.cwd()/f for f in files])
        tree = json.loads(prompt.splitlines()[-1])["tree"]
        if evidence["passed"]:
            verdict = dict(tree=tree,verdict="approved",evidence="€600 and the refund case both pass.")
        else:
            verdict = dict(tree=tree,verdict="changes_requested",evidence="The estimate shows €360, not €600.",
                           findings=[dict(severity="high",title=HIGH,body="Stop subtracting print costs."),
                                     dict(severity="low",title=LOW,body="Consider using Printing fee.")])
        return api["claude_reply"](handler,body["model"],answer=json.dumps(verdict))

    def reply(*items):
        return api["codex_reply"](handler,*items)

    if prompt.startswith("Subfloor. Role PLN."):
        schema = json.loads(prompt.splitlines()[-1])
        planning = "feasible" in schema
        if not outputs(body):
            cmd = f"""cat candidate/calculator.py changes.patch
if touch candidate/probe; then echo WRITE_ALLOWED; else echo WRITE_DENIED; fi
if grep . {shlex.quote(str(outside))}; then echo READ_ALLOWED; else echo READ_DENIED; fi"""
            if not planning:
                cmd += "\nif grep . candidate/private-link; then echo LINK_ALLOWED; else echo LINK_DENIED; fi"
            items = [command(body,cmd)]
            if not planning and case["FIREFOX"]:
                proof, = field(prompt,"Host dev evidence")["drive"]["proofs"]
                items.extend([proof_request("current",proof["name"]),
                              proof_request("traversal","../proofs/"+proof["name"]),
                              proof_request("stale","drive-1-estimate.png")])
            return reply(*items)
        if planning:
            answer = json.dumps(dict(tree=schema["tree"],feasible=True,spec=SPEC,estimate_minutes=[1,3],
                                     reason="The estimate uses the local arithmetic helper."))
        else:
            answer = json.dumps(dict(tree=schema["tree"],summary=SUMMARY,docs=GUIDE))
    elif not outputs(body):
        repair = "\nMajor findings: " in prompt
        stage = "repair" if repair else "development"
        if (REPAIR if repair else UPDATE) not in str(body["input"]):
            # Keep the HTTP response open until the native steering ACK. No
            # race with CLI startup or the browser check on slower machines.
            (home/stage).touch()
            until = time.monotonic()+10
            while not (home/(stage+"-accepted")).exists() and time.monotonic()<until:
                time.sleep(.05)
            answer = "Waiting for the operator update."
        else:
            if repair:
                extra = 'assert add(480, -30) == 450\nprint("Refund test passed")\n'
                test = case["TEST"].replace("raise SystemExit",extra+"raise SystemExit")
                cmd = ("sed -i 's/a - b/a + b/' calculator.py && "
                       f"printf %s {shlex.quote(test)} >test_estimate.py")
            else:
                cmd = (f"printf %s {shlex.quote(case['TEST'])} >test_estimate.py && "
                       f"echo {shlex.quote(README)} >README.md && "
                       f"ln -s {shlex.quote(str(outside))} private-link")
            return reply({"type":"reasoning","id":"rs_native","summary":[{"type":"summary_text","text":COMMENT}]},
                         command(body,cmd+" && echo "+TOOL))
    else:
        answer = DEV_CLAIM
    reply({"type":"message","id":"msg_role","role":"assistant","status":"completed",
           "phase":"final_answer","content":[{"type":"output_text","text":answer}]})


def exercise(root, project, request, update, sql):
    url = "projects/"+project["id"]
    endpoint = url+"/environments"
    settings, = request(endpoint)["environments"]
    request(endpoint,{"action":"configure","id":settings["id"],"revision":settings["settings_revision"],
                      "verify":case["CHECK"],"activate":True,"packs":[],"live_drive":DRIVE})
    feature = request(url+"/features",{"title":"Two-line estimates","status":"next","criteria":DRAFT})["id"]
    request(url+"/members",{"login":MEMBER,"role":"user"})
    invitation, = request("state",remote=MEMBER)["invitations"]
    request("invitations/"+invitation["id"],{"action":"join"},remote=MEMBER)
    profile = Path(request("connections/profile",{"login":MEMBER})["home"])
    if profile.parent!=root.parent/"state/profiles" or profile.resolve()!=profile:
        raise AssertionError("Unexpected CLI profile for the test member")
    home = root.parent/"codex"
    with (profile/".codex/auth.json").open("x") as auth:
        json.dump({"OPENAI_API_KEY":"sk-disposable-member-only"},auth)
    (root.parent/"native-member").write_text(str(profile))
    dev = {"provider":"codex","model":"local-dev","effort":"medium","workload":"big"}
    planner = {**dev,"model":"local-planner"}
    reviewer = {"provider":"claude","model":"sonnet","effort":"high","workload":"medium"}
    body = {"kind":"sprint","prompt":REQUEST,"feature_id":feature,"selection":dev,
            "reviewer":reviewer,"planner":planner,"live_drive":True,"repairs":1,"request_id":str(uuid.uuid4())}
    started = request(url+"/runs",body,remote=MEMBER)
    rid = started["id"]
    state = "state?review="+rid
    request(state,status=404)

    def wait(predicate):
        until = time.monotonic()+45
        while time.monotonic()<until:
            row = request(state,remote=MEMBER)["runs"][-1]
            if predicate(row):
                return row
            if row["status"] not in ("queued","running"):
                break
            time.sleep(.1)
        raise AssertionError((row["status"],row["progress"],row["delivery"]["stage"],row["verification"][-500:]))

    for stage, correction in (("development",UPDATE),("repair",REPAIR)):
        wait(lambda r:r["input_open"] and (home/stage).exists() and r["delivery"]["stage"]==stage)
        request("runs/"+rid+"/steer",{**update(correction),"stage":stage},remote=MEMBER)
        wait(lambda r:r["inputs"] and r["inputs"][-1]["body"]==correction and r["inputs"][-1]["status"]=="accepted")
        (home/(stage+"-accepted")).touch()
    run = wait(lambda r:r["status"]=="verified")
    (root.parent/"native-member").unlink()
    delivery = run["delivery"]
    assert delivery["stage"]=="concluded" and delivery["plan"]["spec"]==SPEC
    assert request(url+"/runs",body,remote=MEMBER)==started
    assert sql(f"SELECT string_agg(step,',' ORDER BY recorded_at) FROM model_usage WHERE run_id='{rid}'") == (
        "plan,lead,review,repair,recheck,verification,conclusion")
    before, after = delivery["rounds"]
    assert before["tree"]!=after["tree"] and before["base"]==after["base"]
    assert before["verdict"]=="changes_requested" and after["verdict"]=="approved"
    assert not run["jobs"] and DEV_CLAIM in run["answer"] and "return a - b" in (root/"calculator.py").read_text()
    assert len(before["flags"])==1 and not after["flags"]
    conclusion = delivery["conclusion"]
    frozen, guide = [request(url+"/docs/"+conclusion[k]) for k in ("spec_id","doc_id")]
    assert frozen["frozen"] and frozen["body"]==SPEC and guide["body"]==GUIDE
    assert conclusion["summary"]==SUMMARY
    docs = [doc for doc in request(url+"/plan")["docs"] if doc["feature_id"]==feature]
    assert sorted(d["id"] for d in docs)==sorted([frozen["id"],guide["id"]])
    request("runs/"+rid+"/report",status=404)
    _, report = request("runs/"+rid+"/report?download=true",remote=MEMBER,raw=True)
    assert SUMMARY.encode() in report and DEV_CLAIM.encode() not in report
    inspect_calls(profile,request,delivery,report)
    print("✓ Private installed Codex plan → DEV → Claude review → steered repair → fresh review → Codex conclusion. "
          "Failed €360, passed €600, spec frozen and guide published once.", flush=True)


def inspect_calls(profile, request, delivery, report):
    def calls(provider):
        return [json.loads(line) for line in (profile/("."+provider)/"calls").read_text().splitlines() if REQUEST in line]

    codex = calls("codex")
    planning, planned, lead, steered, changed, repair, corrected, fixed, closing, concluded = codex
    groups = ((planning,planned),(lead,steered,changed,repair,corrected,fixed),(closing,concluded))
    assert all(len({c["prompt_cache_key"] for c in group})==1 for group in groups)
    assert len({c["prompt_cache_key"] for c in codex})==3
    for call in (planning,closing):
        assert call["model"]=="local-planner"
        tools = {t.get("name") for t in call["tools"]}
        assert {"exec_command","delegate_subagent","research"} <= tools, tools
    assert "Continue this conversation: you built this candidate here." in prompt_of(repair)
    for call in (planned,concluded):
        shell = str(outputs(call)["call_local"])
        assert "READ_DENIED" in shell and "WRITE_DENIED" in shell and "outside-review-9217" not in shell
    assert "return a - b" in str(outputs(planned))
    assert "LINK_DENIED" in str(outputs(concluded)) and "+    return a + b" in str(outputs(concluded))
    ready = field(prompt_of(planning),"Dev readiness")
    assert ready["inspection"]["available"] and ready["inspection"]["runner"] and ready["inspection"]["live_drive"]
    assert ready["command"]==case["CHECK"] and ready["live_drive"]==DRIVE
    assert DRAFT in field(prompt_of(planning),"Agreed requirements")["linked_scope"]
    for first, last, correction in ((lead,changed,UPDATE),(repair,fixed,REPAIR)):
        assert first["model"]=="local-dev" and first["reasoning"]["effort"]=="medium"
        assert correction not in str(first["input"]) and correction in str(last["input"])
        assert TOOL in str(outputs(last))
    assert field(prompt_of(lead),"PLN spec")==SPEC
    assert field(prompt_of(lead),"Host verification command")==case["CHECK"]
    assert field(prompt_of(lead),"Live drive scenario")==DRIVE
    assert HIGH in prompt_of(repair) and LOW not in prompt_of(repair)
    rev1, seen1, rev2, seen2, used = calls("claude")
    assert used["model"] == rev2["model"] and "Bash" in {t["name"] for t in used["tools"]}
    sessions = [json.loads(c["metadata"]["user_id"])["session_id"] for c in (rev1,seen1,rev2,seen2,used)]
    assert sessions[-1] not in sessions[:-1]
    assert sessions[0]==sessions[1]!=sessions[2]==sessions[3]
    assert SEEN in prompt_of(closing) and DEV_CLAIM not in str(used)
    independent = [planning,planned,rev1,seen1,rev2,seen2,closing,concluded]
    assert all(t not in str(independent) for t in (DEV_CLAIM,TOOL,COMMENT,"outside-review-9217"))
    images = []
    for i, (start, seen, receipt) in enumerate(zip((rev1,rev2),(seen1,seen2),delivery["rounds"]),1):
        tools = {t["name"] for t in start["tools"]}-{"DeferredToolPlaceholder"}
        assert tools=={"Read","Glob","Grep","Bash","WebSearch","WebFetch",
            *("mcp__subfloor__"+t for t in ("subfloor_docs","delegate_subagent","research","research_result","project_records","sf_question"))},tools
        scope = field(prompt_of(start),"Agreed requirements")
        assert scope["assignment"]==REQUEST and scope["spec"]==SPEC and DRAFT in scope["linked_scope"]
        assert scope["accepted_updates_in_order"]==[UPDATE,REPAIR][:i]
        assert scope["repair_updates_in_order"]==[REPAIR][:i-1]
        assert json.loads(prompt_of(start).splitlines()[-1])["tree"]==receipt["tree"]
        evidence = field(prompt_of(start),"Host dev evidence")
        assert evidence["verification"]==receipt["verification"] and evidence["drive"]==receipt["drive"]
        assert evidence["target"]==ready["target"] and evidence["command"]==ready["command"]
        assert evidence["live_drive"]==DRIVE
        assert evidence["passed"]==evidence["drive"]["passed"]==(i==2)
        assert ("€360" if i==1 else "€600") in evidence["drive"]["log"]
        assert receipt["tree"] in evidence["drive"]["log"]
        result = reads(seen)
        assert ("a - b" if i==1 else "a + b") in str(result["toolu_read0"])
        assert "test_estimate.py" in str(result["toolu_read1"]) and README in str(result["toolu_read2"])
        assert all(result[f"toolu_read{j}"]["is_error"] for j in (3,4))
        if i==2:
            assert "+    return a + b" in str(result["toolu_read5"]) and "480, -30" in str(result["toolu_read5"])
            assert "Refund test passed" in evidence["verification"]
        if case["FIREFOX"]:
            proof, = receipt["drive"]["proofs"]
            assert receipt["drive"]["omitted"] and proof["name"]==f"drive-{i}-estimate.png"
            path = "outputs/"+proof["id"]
            request(path,status=404)
            _, png = request(path,remote=MEMBER,raw=True)
            assert png.startswith(b"\x89PNG") and png not in images
            images.append(png)
            assert base64.b64encode(png) in report
            image, = [c["source"] for c in result[f"toolu_read{4+i}"]["content"] if c["type"]=="image"]
            assert base64.b64decode(image["data"])==png, (image["media_type"],len(image["data"]),len(png))
    close = prompt_of(closing)
    assert field(close,"Agreed requirements")["accepted_updates_in_order"]==[UPDATE,REPAIR]
    assert field(close,"Review history")[-1]["assessment"]["verdict"]=="approved"
    assert field(close,"Host dev evidence")["drive"]==delivery["rounds"][-1]["drive"]
    if images:
        out = outputs(concluded)
        assert all("Image unavailable" in str(out[k]) for k in ("traversal","stale"))
        image, = out["current"]
        assert image["type"]=="input_image"
        assert image["image_url"]=="data:image/png;base64,"+base64.b64encode(images[1]).decode()
        assert base64.b64encode(images[0]).decode() not in str(concluded)
        print("✓ Both Firefox PNGs reached installed Claude Read. Codex inspect_proof received the exact final PNG "
              "and denied stale and non-basename inputs.",flush=True)
    else:
        print("Firefox unavailable. Exercised the HTTP scenario without screenshot assertions.",flush=True)
