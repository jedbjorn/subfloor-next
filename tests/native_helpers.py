"""Six host-admitted Codex assignments in one disposable Build.

Run via python3 -B tests/integration.py --native-steering.
Each actual CLI's requests go to a local deterministic loopback responder.
"""
import json
import os
from pathlib import Path
import re
import time

MARKER = "Delegation fixture 9173."
REQUEST = MARKER + " Fix the addition function. Use six subagents on the current model to check it."
CHILD = MARKER + " Check the candidate in slot "
TOOL = "delegate_subagent"
GUIDANCE = "Use subagents only at the person’s direction. Ask once, when agreeing the work, which models they prefer, unless they’ve already told you; work that runs by itself uses what was agreed."


def call(key, **params):
    return {"type":"function_call", "name":TOOL, "call_id":key,
            "id":"fc_"+key, "arguments":json.dumps(params)}


def respond(handler, body, command, reply):
    inputs = body["input"]
    outputs = {i["call_id"]:i["output"] for i in inputs if i.get("type") == "function_call_output"}
    if REQUEST not in str(inputs):
        # Each subagent has a real, separate CLI. The fixture holds the first
        # four at the provider boundary until it observes the waiting two.
        home = Path(os.environ["CODEX_HOME"])
        index = re.search(CHILD + r"(\d+)", str(inputs))[1]
        if not outputs:
            with (home / "worker-starts").open("a") as out:
                out.write(index + "\n")
        until = time.monotonic() + 25
        while not (home / "worker-release").exists():
            if time.monotonic() > until:
                return handler.send_error(504)
            time.sleep(.025)
        if index == "0" and not outputs:
            cmd = """pwd && cat calculator.py &&
printf 'from calculator import add\nassert add(-3,4) == 1\n' > test_add.py &&
python3 -B test_add.py && echo 'verified-negative-sum'"""
            return reply(handler, command(body, cmd))
        if index == "1" and not outputs:
            return reply(handler, call("nested", assignment="Nested request"))
        answer = "Verified the negative sum." if "verified-negative-sum" in str(outputs) else "Read the task."
    elif not outputs:
        return reply(handler, command(body, "sed -i 's/a - b/a + b/' calculator.py"))
    elif "slot_0" not in outputs:
        return reply(handler, *[call(f"slot_{i}", assignment=CHILD+str(i),
                                     access="edit" if i == 0 else "read") for i in range(6)])
    elif "wait_0" not in outputs:
        ids = [int(re.search(r"Subagent (\d+) queued", str(outputs[f"slot_{i}"]))[1]) for i in range(6)]
        return reply(handler, *[call(f"wait_{i}", id=n) for i, n in enumerate(ids)])
    else:
        answer = "Checked the negative sum." if "Verified the negative sum." in str(inputs) else "No result."
    reply(handler, {"type":"message","id":"msg_helpers","role":"assistant","status":"completed",
                    "phase":"final_answer","content":[{"type":"output_text","text":answer}]})


def exercise(root, project, request, wait_for):
    selection = {"provider":"codex","model":"local-test","workload":"quick"}
    url = "projects/"+project["id"]
    current = next(p for p in request("state")["projects"] if p["id"] == project["id"])
    request(url, {**current, "verify":"python3 -B test_add.py"})
    job = request(url+"/runs", {"kind":"build", "selection":selection, "prompt":REQUEST})
    home = root.parent/"codex"
    until = time.monotonic() + 25
    try:
        starts = home/"worker-starts"
        while not starts.exists() or len(starts.read_text().split()) < 4:
            assert time.monotonic() < until, request("state?conversation="+job["conversation_id"])["runs"][-1]
            time.sleep(.05)
        time.sleep(.35)
        active = request("state?conversation="+job["conversation_id"])["runs"][-1]["mixed_helpers"]["calls"]
        assert len(starts.read_text().split()) == 4, starts.read_text()
        assert sorted(c["status"] for c in active) == ["queued"]*2 + ["running"]*4, active
    finally:
        (home/"worker-release").touch()
    run = wait_for(job, "verified", timeout=50)
    assert sorted(starts.read_text().split()) == list("012345")
    calls = [json.loads(line) for line in (home/"calls").read_text().splitlines() if MARKER in line]
    assert all(c["model"] == selection["model"] for c in calls)
    lead = [c for c in calls if REQUEST in str(c["input"])]
    children = [c for c in calls if REQUEST not in str(c["input"])]
    assert str(lead[0]["input"]).count(GUIDANCE) == 1
    assert all("collaboration" not in str(c["tools"]) for c in calls)
    receipts = {i["call_id"]:i["output"] for i in lead[-1]["input"] if i.get("type") == "function_call_output"}
    for i in range(6):
        assert all(GUIDANCE not in str(receipts[f"{phase}_{i}"]) for phase in ("slot", "wait"))
    for child in children:
        tools = {t.get("name") or t["type"] for t in child["tools"]}
        assert {"exec_command","web_search","project_records"} <= tools
        assert not tools & {TOOL,"consult_helper","research","update_project_record","sf_question"}, tools
        assert run["worktree"] in str(child["input"])
    outputs = {i["call_id"]:i["output"] for c in children for i in c["input"] if i.get("type") == "function_call_output"}
    assert "unsupported call" in str(outputs.pop("nested")), outputs
    output, = outputs.values()
    assert run["worktree"] in output and "return a + b" in output and "verified-negative-sum" in output
    assert run["answer"] == "Checked the negative sum." and "test_add.py" in run["diff"]
    assert not (root/"test_add.py").exists() and "return a - b" in (root/"calculator.py").read_text()
    workers = run["mixed_helpers"]["calls"]
    assert len(workers) == 6 and all(c["status"] == "complete" for c in workers)
    usage = request("models")["recent"][0]["usage"]
    for field, amount in (("input_tokens",50), ("output_tokens",5)):
        assert usage[field] == amount*len(lead), (usage, len(lead))
        assert sum(c[field] for c in workers) == amount*len(children)
    print("✓ Six installed Codex subagents ran four at once. The host refused nesting, preserved the test edit and counted each token once.", flush=True)
