"""One disposable local Build using the installed Codex collaboration tools.

Run via python3 -B tests/integration.py --native-steering --native-helpers.
All child requests stay in the CLI's loopback-only process tree. Each reply
below is deterministic. The child commands and collaboration calls are real.
"""
import json
import threading

MARKER = "Native delegation fixture 9173."
REQUEST = MARKER + " Fix the addition helper and check it with six native helpers."
CHILD = MARKER + " Check the candidate in slot "


def call(name, key, **params):
    return {"type":"function_call","namespace":"collaboration","name":name,
            "call_id":key,"id":"fc_"+key,"arguments":json.dumps(params)}


def respond(handler, body, command, reply):
    inputs = body["input"]
    outputs = {i["call_id"]:i["output"] for i in inputs if i.get("type")=="function_call_output"}
    if REQUEST not in str(inputs):
        # Keep every child active until the lead has asked for all six.
        if not handler.server.release.wait(8):
            return handler.send_error(504)
        if CHILD+"0" in str(inputs) and not outputs:
            cmd = """pwd && cat calculator.py &&
printf 'from calculator import add\nassert add(-3,4) == 1\n' > test_add.py &&
python3 -B test_add.py && echo 'verified-negative-sum'"""
            return reply(handler,command(body,cmd))
        answer = "Verified the negative sum." if "verified-negative-sum" in str(outputs) else "Read the task."
    elif not outputs:
        return reply(handler,command(body,"sed -i 's/a - b/a + b/' calculator.py"))
    elif "slot_0" not in outputs:
        handler.server.release = threading.Event()
        return reply(handler,*[call("spawn_agent",f"slot_{i}",task_name=f"check_{i}",fork_turns="none",
                                    message=CHILD+str(i)) for i in range(6)])
    elif len([i for i in inputs if i.get("type")=="agent_message"]) < 6 and "wait_6" not in outputs:
        handler.server.release.set()
        waits = sum(k.startswith("wait_") for k in outputs)
        return reply(handler,call("wait_agent",f"wait_{waits}",timeout_ms=10000))
    else:
        answer = "Helper checked the negative sum." if "Verified the negative sum." in str(inputs) else "No helper result."
    reply(handler,{"type":"message","id":"msg_helpers","role":"assistant","status":"completed",
                   "phase":"final_answer","content":[{"type":"output_text","text":answer}]})


def exercise(root, project, request, wait_for):
    selection = {"provider":"codex","model":"local-test","workload":"quick"}
    url = "projects/"+project["id"]
    current = next(p for p in request("state")["projects"] if p["id"]==project["id"])
    request(url,{**current,"verify":"python3 -B test_add.py"})
    job = request(url+"/runs",{"kind":"build","selection":selection,"prompt":REQUEST})
    run = wait_for(job,"verified")
    calls = [json.loads(line) for line in (root.parent/"codex/calls").read_text().splitlines() if MARKER in line]
    assert all(c["model"]==selection["model"] for c in calls)
    lead = [c for c in calls if REQUEST in str(c["input"])]
    children = [c for c in calls if REQUEST not in str(c["input"])]
    expected = {f"/root/check_{i}" for i in range(6)}
    final = lead[-1]["input"]
    receipts = {i["call_id"]:i["output"] for i in final if i.get("type")=="function_call_output"}
    assert {json.loads(receipts[f"slot_{i}"])["task_name"] for i in range(6)} == expected
    assert "wait_0" in receipts
    assert {i["author"] for i in final if i.get("type")=="agent_message" and i["recipient"]=="/root"} == expected
    assert {i["recipient"] for c in children for i in c["input"] if i.get("type")=="agent_message"} == expected
    for child in children:
        # Codex gives its sub-agents its own tools only: none of Subfloor's.
        tools = {t.get("name") or t["type"] for t in child["tools"]}
        assert {"exec_command","web_search"} <= tools and not tools & {"subfloor_docs","research"}, tools
        assert run["worktree"] in str(child["input"])
    output, = [i["output"] for c in children for i in c["input"] if i.get("type")=="function_call_output"]
    assert run["worktree"] in output and "return a + b" in output and "verified-negative-sum" in output
    assert run["answer"]=="Helper checked the negative sum." and "test_add.py" in run["diff"]
    assert not (root/"test_add.py").exists() and "return a - b" in (root/"calculator.py").read_text()
    usage = request("models")["recent"][0]["usage"]
    assert (usage["input_tokens"],usage["output_tokens"]) == (50*len(calls),5*len(calls)), (usage,len(calls))
    print("✓ Installed Codex ran six helpers side by side and counted their tokens. A helper tested the lead’s real edit in the same candidate.",flush=True)
