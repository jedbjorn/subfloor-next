"""Codex app-server questions over the network-isolated native steering harness."""
import json
import os
from pathlib import Path
import runpy
import time
import uuid

# Native fixtures also load through runpy under python -I.
docs_url = runpy.run_path(str(Path(__file__).with_name("doc_urls.py")))["docs_url"]

TOOL = "request_user_input"
LAYOUT = {"id":"layout", "header":"Layout", "question":"How should the report open?", "options":[
    {"label":"Summary first","description":"Lead with key findings."},
    {"label":"Full details","description":"Start with individual results."},
]}
PERIOD = {"id":"period", "header":"Date range", "question":"Which period should it cover?", "options":[
    {"label":"Last week","description":"Use the previous calendar week."},
    {"label":"Last month","description":"Use the previous calendar month."},
]}


BEFORE = "Use the published figures."
AFTER = "Include an appendix."
CUSTOM = "Fiscal year through June"
FOLLOW = "Remind me of my selections."
ADVICE = "Keep the original function signature."
CHANGE = "Add both operands."
EXTRA = "Test a refund."
CHILD = "Assess whether refunds affect the total."


def outputs(body):
    return {i["call_id"]: i["output"] for i in body["input"] if i.get("type") == "function_call_output"}


def respond(handler, body, home, command, api):
    reply = api["codex_reply"]
    results = outputs(body)
    inputs = str(body["input"])
    model = body["model"]

    def tool(name, key, **params):
        item = {"type":"function_call", "name":name, "call_id":key,
                "id":"fc_"+key, "arguments":json.dumps(params)}
        if name == TOOL:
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
        if "optional" not in results:
            return call(TOOL, "optional", questions=[LAYOUT])
        if AFTER not in inputs:
            return wait("after")
        return finish("The appendix is included.")

    if model == "local-parent":
        if CHILD in inputs and "Subfloor. Role DEV." not in inputs:
            if not results:
                return call(TOOL, "child", questions=[LAYOUT])
            return finish("Refunds affect the total.")
        if not results:
            return call("spawn_agent","spawn",task_name="invoice",fork_turns="none",message=CHILD)
        if not any(i.get("type") == "agent_message" for i in body["input"]) and "wait" not in results:
            return call("wait_agent","wait",timeout_ms=10000)
        return finish("Consultation ended.")
    if model == "local-missed":
        return call(TOOL, "missed", questions=[LAYOUT]) if not results else finish("Chose the summary myself.")
    if model == "local-cancel":
        if not results:
            return call(TOOL, "cancel", questions=[LAYOUT])
        return finish("Unexpected continuation.")
    if model in ("local-helper","local-review"):
        # An isolated helper or review must never open a live form.
        if "forbidden" not in results:
            return call(TOOL, "forbidden", questions=[LAYOUT])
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
        consult = tool("consult_helper", "consult", workload="quick", brief="Which interface should I keep?",
                       snippet="def add(a, b): return a - b")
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

    def answer(turn, *values, stage=None):
        row = h.await_input(turn, lambda r:any(q["status"]=="pending" for q in r["questions"]), 25)
        q, = api("questions")
        assert q["run_id"] == turn["id"] and q["stage"] == stage and q["role"] == "DEV"
        assert all(f["custom"] and not f["multiple"] and f["min"] == f["max"] == 1 for f in q["fields"])
        if values:
            assert len(values) == len(q["fields"])
        if stage:
            assert len(row["delivery"]["rounds"]) == (0 if stage=="development" else 1)
        data = {"answers":[{"choices":[v],"text":""} if isinstance(v,int)
                           else {"choices":[],"text":v} for v in values]} if values else {"skip":True}
        api(f"runs/{turn['id']}/questions/{q['id']}", {"id":str(uuid.uuid4()),**data})

    def ask(prompt, **extra):
        return api(url+"/runs", {"kind":"ask", "prompt":prompt,
                   "selection":{"workload":"question",**lead("local-ask")},**extra})

    first = ask("Draft the annual report.")
    steer(first,"before",BEFORE)
    answer(first,1,CUSTOM)
    answer(first)
    steer(first,"after",AFTER)
    result = h.wait_for(first,"complete")
    assert result["answer"] == "The appendix is included."
    assert [i["body"] for i in result["inputs"]] == [BEFORE,AFTER]
    assert [q["status"] for q in result["questions"]] == ["sent","skipped"]
    cid = first["conversation_id"]
    second = h.wait_for(ask(FOLLOW,conversation_id=cid),"complete")
    assert second["context_stats"]["resumed"] and not second["questions"]
    assert h.sql(f"SELECT count(distinct session_id) FROM runs WHERE conversation_id='{cid}'") == "1"
    start, steered, picked, docs, skipped, again, resumed = calls("local-ask")
    assert BEFORE in str(steered["input"]) and BEFORE not in str(start["input"])
    assert json.loads(outputs(picked)["format"]) == {"answers":{
        "layout":{"answers":["Full details"]},"period":{"answers":[CUSTOM]}}}
    assert docs_url("help/admin.html#live-drive") in str(outputs(docs)["guide"])
    assert json.loads(outputs(skipped)["optional"]) == {"answers":{}}
    assert AFTER in str(again["input"]) and AFTER not in str(skipped["input"])
    assert FOLLOW in str(resumed["input"][-1]) and str(resumed["input"]).count(CUSTOM) == 1
    for body in (steered,picked,docs,skipped,again,resumed):
        assert body["tools"] == start["tools"]
        assert body["prompt_cache_key"] and body["prompt_cache_key"] == start["prompt_cache_key"]
        assert body["input"][:len(start["input"])] == start["input"]
    print("✓ Installed Codex used two question IDs, a typed answer, a guide, Skip and two corrections. Session resumed with the same tools and cache key", flush=True)

    parent = api(url+"/runs", {"kind":"ask","prompt":"Check invoice handling with a helper.",
                              "selection":{"workload":"question",**lead("local-parent")}})
    done = h.await_input(parent, lambda r:r["questions"] or r["status"]=="complete", 20)
    assert not done["questions"],done
    children = [c for c in calls("local-parent") if "Subfloor. Role DEV." not in str(c["input"])]
    attempted, denied = children
    assert CHILD in str(attempted["input"]) and "root thread" in outputs(denied)["child"]
    print("✓ Installed Codex refused a native child agent's question", flush=True)

    cancel = api(url+"/runs", {"kind":"ask","prompt":"Prepare the report headings.",
                              "selection":{"workload":"question",**lead("local-cancel")}})
    h.await_input(cancel,lambda r:r["questions"] and r["questions"][0]["status"]=="pending")
    api("runs/"+cancel["id"]+"/cancel",{})
    stopped = h.wait_for(cancel,"cancelled")
    assert stopped["questions"][0]["status"] == "interrupted" and not api("questions")
    assert len(calls("local-cancel")) == 1
    print("✓ Cancelling an installed Codex question stopped the turn before any continuation", flush=True)

    helper, dev = lead("local-helper"), lead("local-build")
    api(url+"/presets", {"role":"DEV","workload":"quick",**helper})
    run = api(url+"/runs", {"kind":"build","prompt":"Fix addition and test refunds.",
              "selection":{"workload":"big",**dev,"expected":dev},"request_id":str(uuid.uuid4()),
              "mixed_helpers":[{"workload":"quick","expected":helper,"expected_fallback":None}],
              "reviewer":{"workload":"big",**lead("local-review")},"repairs":1})
    answer(run, CHANGE, stage="development")
    answer(run, EXTRA, stage="repair")
    done = h.wait_for(run,"verified",timeout=50)
    assert [q["status"] for q in done["questions"]] == ["sent","sent"]
    assert [r["verdict"] for r in done["delivery"]["rounds"]] == ["changes_requested","approved"]
    assert all(r["check"] == "passed" for r in done["delivery"]["rounds"])
    assert "+assert add(-5, 2) == -3" in done["diff"] and not (root/"test_add.py").exists()
    build, picked, edited, repair, picked_again, tested = calls("local-build")
    for call, value in [(picked,CHANGE),(picked_again,EXTRA)]:
        assert json.loads(outputs(call)["format"]) == {"answers":{"layout":{"answers":[value]}}}
    assert ADVICE in str(outputs(picked)["consult"]) and CHANGE not in str(outputs(picked)["consult"])
    helper, denied = calls("local-helper")
    assert CHANGE not in str(helper) and EXTRA not in str(helper)
    review, rejected, inspected, recheck, refused, verified = calls("local-review")
    assert CHANGE in str(review) and CHANGE in str(repair) and EXTRA in str(recheck)
    for call in (denied,rejected,refused):
        # Isolated runs are offered no question tool, and a forced call is refused.
        assert "unsupported call" in outputs(call)["forbidden"], outputs(call)["forbidden"]
        assert "request_user_input" not in json.dumps(call["tools"])
    print("✓ Installed Codex completed DEV and repair in one reviewed Build. The text-only helper and isolated reviews could not ask", flush=True)

    h.stop()
    long = "SF_TEST_LONG_CALL" in os.environ
    h.env["SF_QUESTION_WAIT"] = "600" if long else "4"
    h.launch()
    turn = api(url+"/runs", {"kind":"ask","prompt":"Prepare the monthly report.",
                            "selection":{"workload":"question",**lead("local-missed")}})
    done = h.wait_for(turn, "complete", timeout=700 if long else 30)
    assert [q["status"] for q in done["questions"]] == ["expired"] and "question" not in done
    assert "active decisions" in outputs(calls("local-missed")[-1])["missed"], outputs(calls("local-missed")[-1])
    print("✓ A missed question returned the host's receipt to the same session, which decided and finished", flush=True)
