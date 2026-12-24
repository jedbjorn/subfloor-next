"""Codex app-server questions over the network-isolated native steering harness."""
import json
import os
from pathlib import Path
import runpy
import time
import uuid

# Native fixtures also load through runpy under python -I.
docs_url = runpy.run_path(str(Path(__file__).with_name("doc_urls.py")))["docs_url"]

# Codex's own tool is off in every turn; the host's asks without holding the turn.
NATIVE, TOOL = "request_user_input", "sf_question"
LAYOUT = {"topic":"Layout", "question":"How should the report open?", "options":[
    {"label":"Summary first","description":"Lead with key findings."},
    {"label":"Full details","description":"Start with individual results."},
]}
PERIOD = {"topic":"Date range", "question":"Which period should it cover?", "options":[
    {"label":"Last week","description":"Use the previous calendar week."},
    {"label":"Last month","description":"Use the previous calendar month."},
]}


BEFORE = "Use the published figures."
CUSTOM = "Fiscal year through June"
FOLLOW = "Remind me of my selections."
ADVICE = "Keep the original function signature."
CHANGE = "Add both operands."
EXTRA = "Test a refund."
CHILD = "Assess whether refunds affect the total."


def outputs(body):
    """What tools answered in this step: DEV repairs in the conversation that built it."""
    items = body["input"]
    start = max([n for n, i in enumerate(items) if i.get("role") == "user" and "Subfloor. Role" in str(i)], default=0)
    return {i["call_id"]: i["output"] for i in items[start:] if i.get("type") == "function_call_output"}


def respond(handler, body, home, command, api):
    reply = api["codex_reply"]
    results = outputs(body)
    inputs = str(body["input"])
    model = body["model"]

    def tool(name, key, **params):
        item = {"type":"function_call", "name":name, "call_id":key,
                "id":"fc_"+key, "arguments":json.dumps(params)}
        if name == NATIVE:
            item["namespace"] = "message_user"
        elif name in ("spawn_agent","wait_agent"):
            item["namespace"] = "collaboration"
        return item

    def call(name, key, **params):
        return reply(handler, tool(name,key,**params))

    def finish(text):
        return reply(handler, {"type":"message","id":"msg_done","role":"assistant","status":"completed",
                               "phase":"final_answer","content":[{"type":"output_text","text":text}]})

    def wait(marker):
        # Hold the local HTTP stream until the runner has received the steering acknowledgement.
        (home/marker).touch()
        until = time.monotonic()+12
        while not (home/(marker+"-accepted")).exists() and time.monotonic()<until:
            time.sleep(.04)
        return finish("Waiting for the update.")

    if model == "local-ask":
        if FOLLOW in inputs:
            return finish("Full details for the fiscal year.")
        if BEFORE not in inputs:
            return wait("before")
        if "format" not in results:
            return call(TOOL, "format", questions=[LAYOUT, PERIOD])
        if "guide" not in results:
            return call("subfloor_docs", "guide", query="admin#live-drive")
        if "native" not in results:
            return call(NATIVE, "native", questions=[dict(LAYOUT, id="layout", header="Layout")])
        if CUSTOM not in inputs:
            return wait("after")
        return finish("The fiscal year is covered.")

    if model == "local-parent":
        if CHILD in inputs and "Subfloor. Role DEV." not in inputs:
            if not results:
                return call(NATIVE, "child", questions=[dict(LAYOUT, id="layout", header="Layout")])
            return finish("Refunds affect the total.")
        if not results:
            return call("spawn_agent","spawn",task_name="invoice",fork_turns="none",message=CHILD)
        if not any(i.get("type") == "agent_message" for i in body["input"]) and "wait" not in results:
            return call("wait_agent","wait",timeout_ms=10000)
        return finish("Consultation ended.")
    if model == "local-missed":
        if not results:
            return call(TOOL, "missed", questions=[LAYOUT])
        if "call_local" not in results:
            return reply(handler, command(body, "sed -i 's/a - b/a + b/' calculator.py"))
        return finish("Chose the summary myself.")
    if model == "local-cancel":
        if "The person went through your questions" in inputs:
            assert "which was stopped:" in inputs and "Prepare the report headings." in inputs, inputs[-3000:]
            return finish("The headings follow the answer.")
        if not results:
            return call(TOOL, "cancel", questions=[LAYOUT])
        return wait("cancel")
    if model in ("local-helper","local-review"):
        # An isolated helper or review must never open a form of its own.
        if "forbidden" not in results:
            return call(NATIVE, "forbidden", questions=[dict(LAYOUT, id="layout", header="Layout")])
        if model == "local-helper":
            return finish(ADVICE)
        if "call_local" not in results:
            return reply(handler, command(body, "cat changes.patch"))
        prompt = next(s for s in api["user_text"](body["input"]) if "Subfloor. Role REV." in s)
        tree = json.loads(prompt.splitlines()[-1])["tree"]
        if "assert add(-5, 2)" in str(results):
            return finish(json.dumps(dict(tree=tree,verdict="approved",evidence="The refund case passes.")))
        return finish(json.dumps(dict(tree=tree,verdict="changes_requested",evidence="Missing refund case.",
            findings=[dict(severity="medium",title="Test a refund",body="Cover a negative operand.")])))
    assert model == "local-build"
    repair = "One authorized repair." in inputs
    if "format" not in results:
        question = tool(TOOL, "format", questions=[LAYOUT])
        if repair:
            return reply(handler, question)
        # A consultation and a question in the same model response have
        # different recipients, result formats and request IDs.
        consult = tool("consult_helper", "consult", workload="quick", question="Which interface should I keep?")
        return reply(handler, consult, question)
    if "call_local" not in results:
        cmd = ("printf 'from calculator import add\\nassert add(-5, 2) == -3\\n' > test_add.py"
               if repair else "sed -i 's/a - b/a + b/' calculator.py")
        return reply(handler,command(body,cmd))
    return finish("Covered refunds." if repair else "Updated calculator.py.")


def exercise(h, root):
    (root.parent/"native-questions").touch()
    home = root.parent/"codex"
    api = h.request
    project = api("projects", {"name":"Calculator", "path":str(root),
                  "verify":h.CHECK+"\nif test -f test_add.py; then python3 -B test_add.py; fi"})
    url = "projects/"+project["id"]

    def calls(model):
        data = (home/"calls").read_text().splitlines()
        return [c for c in map(json.loads, data) if c["model"] == model]

    def lead(name):
        return {"provider":"codex","model":name,"effort":"medium"}

    def steer(turn, marker, update):
        h.await_input(turn, lambda r:r["input_open"] and (home/marker).exists(), 20)
        api("runs/"+turn["id"]+"/steer", h.update(update))
        h.await_input(turn, lambda r:any(i["status"]=="accepted" and i["body"]==update for i in r["inputs"]))
        (home/(marker+"-accepted")).touch()

    def waiting(turn):
        return [q for q in api("questions?project="+project["id"])["questions"]
                if q["status"] == "open" and q["run_id"] == turn["id"]]

    def answer(turn, *values, stage=None):
        """Settles what the turn asked: a choice or the person's own words."""
        if stage:
            row = h.await_input(turn, lambda r:r["progress"] == "DEV waits for your answer" and r["delivery"]["stage"] == stage, 40)
            assert row["delivery"]["stage"] == stage
            assert len(row["delivery"]["rounds"]) == (0 if stage=="development" else 1)
        rows = waiting(turn)
        assert len(rows) == len(values), rows
        api("questions/submit", {"id":str(uuid.uuid4()), "answers":[
            {"id":q["id"], "version":q["version"], **({"choice":v} if isinstance(v,int) else {"comment":v})} for q,v in zip(rows,values)]})

    def ask(prompt, **extra):
        return api(url+"/runs", {"kind":"ask", "prompt":prompt,
                   "selection":{"workload":"question",**lead("local-ask")},**extra})

    first = ask("Draft the annual report.")
    steer(first,"before",BEFORE)
    h.await_input(first, lambda r:r["input_open"] and (home/"after").exists(), 20)
    answer(first,1,CUSTOM)
    result = h.await_input(first, lambda r:r["answers"])
    (home/"after-accepted").touch()
    result = h.wait_for(first,"complete")
    assert result["answer"] == "The fiscal year is covered." and result["asked"] == {"count":2,"open":0}
    assert [i["body"] for i in result["inputs"]] == [BEFORE] and [a["place"] for a in result["answers"]] == ["live"]
    cid = first["conversation_id"]
    second = h.wait_for(ask(FOLLOW,conversation_id=cid),"complete")
    assert second["context_stats"]["resumed"]
    assert h.sql(f"SELECT count(distinct session_id) FROM runs WHERE conversation_id='{cid}'") == "1"
    start, steered, asked, docs, refused, again, resumed = calls("local-ask")
    assert BEFORE in str(steered["input"]) and BEFORE not in str(start["input"])
    assert "Asked Q" in str(outputs(asked)["format"]), outputs(asked)
    assert docs_url("help/admin.html#live-drive") in str(outputs(docs)["guide"])
    assert "unsupported call" in outputs(refused)["native"], outputs(refused)
    assert "Full details" in str(again["input"][-1]) and CUSTOM in str(again["input"][-1]), again["input"][-1]
    assert FOLLOW in str(resumed["input"][-1]) and str(resumed["input"]).count(CUSTOM) == 1
    for body in (steered,asked,docs,refused,again,resumed):
        assert body["tools"] == start["tools"] and NATIVE not in json.dumps(body["tools"])
        assert body["prompt_cache_key"] and body["prompt_cache_key"] == start["prompt_cache_key"]
        assert body["input"][:len(start["input"])] == start["input"]
    print("✓ Installed Codex asked two questions without waiting, went on and got the answers live. Session resumed with the same tools and cache key", flush=True)

    parent = api(url+"/runs", {"kind":"ask","prompt":"Check invoice handling with a helper.",
                              "selection":{"workload":"question",**lead("local-parent")}})
    h.wait_for(parent, "complete")
    children = [c for c in calls("local-parent") if "Subfloor. Role DEV." not in str(c["input"])]
    attempted, denied = children
    assert CHILD in str(attempted["input"]) and "unsupported call" in outputs(denied)["child"], outputs(denied)
    assert not waiting(parent)
    print("✓ Installed Codex refused a native child agent's question", flush=True)

    cancel = api(url+"/runs", {"kind":"ask","prompt":"Prepare the report headings.",
                              "selection":{"workload":"question",**lead("local-cancel")}})
    h.await_input(cancel, lambda r:(home/"cancel").exists() and r["asked"], 20)
    api("runs/"+cancel["id"]+"/cancel",{})
    stopped = h.wait_for(cancel,"cancelled")
    assert stopped["asked"] == {"count":1,"open":1}
    api("questions/submit", {"id":str(uuid.uuid4()), "answers":[{"id":waiting(cancel)[0]["id"], "version":1, "agent":True}]})
    print("✓ A stopped Codex turn keeps its question open", flush=True)

    helper, dev = lead("local-helper"), lead("local-build")
    api(url+"/presets", {"role":"DEV","workload":"quick",**helper})
    run = api(url+"/runs", {"kind":"build","prompt":"Fix addition and test refunds.",
              "selection":{"workload":"big",**dev,"expected":dev},"request_id":str(uuid.uuid4()),
              "mixed_helpers":[{"workload":"quick","expected":helper,"expected_fallback":None}],
              "reviewer":{"workload":"big",**lead("local-review")},"repairs":1})
    answer(run, CHANGE, stage="development")
    answer(run, EXTRA, stage="repair")
    done = h.wait_for(run,"verified",timeout=50)
    assert done["asked"] == {"count":2,"open":0}
    assert [r["verdict"] for r in done["delivery"]["rounds"]] == ["changes_requested","approved"]
    assert all(r["check"] == "passed" for r in done["delivery"]["rounds"])
    assert "+assert add(-5, 2) == -3" in done["diff"] and not (root/"test_add.py").exists()
    build, asked, edited, picked, repair, asked_again, tested, picked_again = calls("local-build")
    for call in (asked, asked_again):
        assert "the host waits for the answer for a while" in str(outputs(call)["format"]), outputs(call)
    for call, value in [(picked,CHANGE),(picked_again,EXTRA)]:
        assert value in str(call["input"][-1])
    assert ADVICE in str(outputs(asked)["consult"]), outputs(asked)
    helper, denied = calls("local-helper")
    assert CHANGE not in str(helper) and EXTRA not in str(helper)
    review, rejected, inspected, recheck, refused, verified = calls("local-review")
    assert CHANGE in str(review) and CHANGE in str(repair) and EXTRA in str(recheck)
    for call in (denied,rejected,refused):
        # Isolated runs are offered no question tool, and a forced call is refused.
        assert "unsupported call" in outputs(call)["forbidden"], outputs(call)["forbidden"]
        assert "request_user_input" not in json.dumps(call["tools"])
    print("✓ Installed Codex completed DEV and repair in one reviewed Build. The helper and isolated reviews could not ask", flush=True)

    h.stop()
    long = "SF_TEST_LONG_CALL" in os.environ
    h.env["SF_QUESTION_WAIT"] = "600" if long else "4"
    h.launch()
    dev = lead("local-missed")
    turn = api(url+"/runs", {"kind":"build","prompt":"Prepare the monthly report.",
              "selection":{"workload":"big",**dev,"expected":dev},"request_id":str(uuid.uuid4()),
              "reviewer":{"workload":"big",**lead("local-review")},"repairs":0})
    done = h.wait_for(turn, "blocked", timeout=700 if long else 45)
    assert done["asked"] == {"count":1,"open":1} and "question" not in done
    last = str(calls("local-missed")[-1]["input"][-1])
    assert "Host receipt" in last and "active decisions" in last, last
    print("✓ A missed question returned the host's receipt to the same session, which decided and finished. It stays open", flush=True)
