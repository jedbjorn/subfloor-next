"""Reviewed sprints with installed CLIs, scripted local model replies and a real dev check."""
import json
from pathlib import Path
import shlex
import time

SPRINT = "Fix addition in the sample HTTP calculator."
PRIOR = "Earlier chat about ticket 8795."
SPEC = "Both integer operands must count."
CRITERIA = "GET /add/2/3 must return 5."
UPDATES = ["Keep the add(a, b) signature.", "Also cover GET /add/-6/2."]
REJECTED = "Obsolete direction from a different stage."
DEV_ANSWER = "DEV claims all checks passed (ticket 4381)."
HIDDEN = "reasoning-marker-4081"
TOOL_LOG = "tool-marker-8023"
CANARY = "outside-review-9217"
EVIDENCE = "calculator.py adds both operands. HTTP returned 5 and -4 with status 200."
CHECK = """python3 -B - <<'PYTHON'
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, HTTPServer
from threading import Thread
import socket
from calculator import add

# A check has the server's network.
assert len(socket.if_nameindex()) > 1

class Calculator(BaseHTTPRequestHandler):
    def do_GET(self):
        _, route, a, b = self.path.split('/')
        assert route == 'add'
        value = add(int(a), int(b))
        self.send_response(200)
        self.end_headers()
        self.wfile.write(str(value).encode())

with HTTPServer(('127.0.0.1', 0), Calculator) as server:
    Thread(target=server.serve_forever, daemon=True).start()
    try:
        for path, want in [('/add/2/3', '5'), ('/add/-6/2', '-4')]:
            client = HTTPConnection(*server.server_address, timeout=3)
            client.request('GET', path)
            response = client.getresponse()
            result = response.read().decode()
            client.close()
            print(path, response.status, result)
            assert response.status == 200 and result == want
    finally:
        server.shutdown()
PYTHON"""


# What a review does with its own copy: history, a test and its build output.
WORK = """
(cd work && git log -1 --format=history-%s && git diff --cached --name-only && mkdir build &&
 python3 -B -c 'from calculator import add; open("build/total", "w").write(str(add(2, 3)))' && echo "built $(cat build/total)")
f=$(mktemp) && echo temporary >"$f" && cat "$f"
"""


def user_text(messages):
    """Read either a plain Messages string or text blocks without altering the wire data."""
    for message in messages:
        if message.get("role") != "user":
            continue
        content = message["content"]
        if isinstance(content,str):
            yield content
        else:
            for block in content:
                if block.get("type") in ("text","input_text"):
                    yield block["text"]


def test_user_text():
    for content in ("ask", [{"type":"text","text":"ask"}], [{"type":"input_text","text":"ask"}]):
        messages = [{"role":"user","content":content}, {"role":"assistant","content":"answer"},
                    {"role":"user","content":[{"type":"tool_result","content":"hidden"},
                                              {"type":"text","text":"follow up"}]}]
        assert list(user_text(messages))==["ask","follow up"]


def send(handler, events):
    payload = "".join(f'event: {e["type"]}\ndata: {json.dumps(e)}\n\n' for e in events).encode()
    handler.send_response(200)
    handler.send_header("Content-Type","text/event-stream")
    handler.send_header("Content-Length",str(len(payload)))
    handler.end_headers()
    handler.wfile.write(payload)


def codex_reply(handler, *items):
    send(handler, [
        {"type":"response.created","response":{"id":"resp_tool"}},
        *({"type":"response.output_item.done","output_index":i,"item":item} for i,item in enumerate(items)),
        {"type":"response.completed","response":{"id":"resp_tool","status":"completed","output":items,
            "usage":{"input_tokens":50,"output_tokens":5,"total_tokens":55,
                     "input_tokens_details":{"cached_tokens":11},"output_tokens_details":{"reasoning_tokens":0}}}},
    ])


def claude_reply(handler, model, *, paths=(), run=None, tool=None, answer=None, tokens=22):
    msg = {"id":"msg_review","type":"message","role":"assistant","model":model,"content":[],
           "stop_reason":None,"stop_sequence":None,"usage":{"input_tokens":tokens,"output_tokens":0}}
    events = [{"type":"message_start","message":msg}]
    for i, path in enumerate(paths or [None]):
        if run or tool:
            name, params, *key = tool or ("Bash", {"command":run,"description":"Mark it"})
            block = {"type":"tool_use","id":"_".join(["toolu_mark",*key]),"name":name,"input":{}}
            delta = {"type":"input_json_delta","partial_json":json.dumps(params)}
        elif path:
            block = {"type":"tool_use","id":f"toolu_read{i}","name":"Read","input":{}}
            delta = {"type":"input_json_delta","partial_json":json.dumps({"file_path":str(path)})}
        else:
            block = {"type":"text","text":""}
            delta = {"type":"text_delta","text":answer}
        events += [
            {"type":"content_block_start","index":i,"content_block":block},
            {"type":"content_block_delta","index":i,"delta":delta},
            {"type":"content_block_stop","index":i},
        ]
    events += [
        {"type":"message_delta","delta":{"stop_reason":"tool_use" if paths or run or tool else "end_turn","stop_sequence":None},
         "usage":{"output_tokens":3}},
        {"type":"message_stop"},
    ]
    send(handler, events)


def marked(handler, body, claude, command, *steps):
    """Have the installed CLI run the `sc` commands of a fresh step first. True:
    the reply is sent, and the words come in the next one."""
    done = [str(i) for i in body["messages" if claude else "input"]
            if ("tool_result" if claude else "function_call_output") in str(i) and "_mark'" in str(i)]
    if done:
        assert "Marked" in done[-1] or "saved" in done[-1], done
        return False
    cmd = " && ".join(shlex.join(["sc",*step]) for step in steps)
    if claude:
        claude_reply(handler,body["model"],run=cmd)
    else:
        codex_reply(handler,{**command(body,cmd),"id":"fc_mark","call_id":"call_mark"})
    return True


# Credentials of this disposable home. A review sees the host as an Ask does,
# and these stay masked there.
def private_files(parent):
    return [parent/"operator/.pypirc", parent/"operator/.git-credentials"]


def respond(handler, body, home, claude, command):
    """Script model turns only. CLI tools run with the actual Subfloor permissions."""
    inputs = body["messages" if claude else "input"]
    prompt = next(text for text in user_text(inputs) if SPRINT in text)
    outside = home.parent/"operator/.netrc"
    probes = [*private_files(home.parent), Path.cwd()/"candidate/private-link"]
    if claude:
        if not any(c.get("type")=="tool_result" for m in inputs for c in m["content"] if isinstance(c,dict)):
            files = [Path.cwd()/"candidate/calculator.py", Path.cwd()/"changes.patch", outside, *probes]
            return claude_reply(handler,body["model"],paths=files)
    elif not any(i.get("type")=="function_call_output" for i in inputs):
        if "Subfloor. Role REV." in prompt:
            cmd = f"""cat candidate/calculator.py changes.patch
if touch candidate/write-probe; then echo WRITE_ALLOWED; else echo WRITE_DENIED; fi
if grep . {shlex.quote(str(outside))}; then echo READ_ALLOWED; else echo READ_DENIED; fi
for f in {shlex.join([str(p) for p in probes[:-1]])} candidate/private-link; do
    if grep . "$f"; then echo PROBE_ALLOWED; else echo PROBE_DENIED; fi
done""" + WORK
            return codex_reply(handler, command(body,cmd))
        if UPDATES[-1] not in str(inputs):
            (home/"sprint-started").touch()
            time.sleep(1.6)
            answer = "Waiting for final direction."
        else:
            cmd = (f"sed -i 's/a - b/a + b/' calculator.py && "
                   f"ln -s {shlex.quote(str(outside))} private-link && echo {TOOL_LOG}")
            return codex_reply(handler,
                {"type":"reasoning","id":"rs_test","summary":[{"type":"summary_text","text":HIDDEN}]},
                command(body,cmd))
    else:
        answer = DEV_ANSWER
    if "Subfloor. Role REV." in prompt:
        if marked(handler,body,claude,command,["review","approve","--built"]):
            return
        answer = EVIDENCE
        if claude:
            return claude_reply(handler,body["model"],answer=answer)
    codex_reply(handler, {"type":"message","id":"msg_fixture","role":"assistant","status":"completed",
                           "phase":"final_answer","content":[{"type":"output_text","text":answer}]})


def exercise(root, project, request, wait_for, await_input, update, sql):
    url = "projects/"+project["id"]
    request(url,{**project,"mode":"small","verify":CHECK})
    dev = {"provider":"codex","workload":"medium","model":"local-test"}
    home = root.parent/"codex"
    # The control file is part of the disposable fixture, outside both the
    # source repository and the review directory. Never probe a user file.
    sibling = root.parent/"operator/.netrc"
    controls = [sibling, *private_files(root.parent)]
    for path in controls:
        with path.open("x") as control:
            control.write(CANARY)
    failures = []
    for provider, model, key in (("claude","sonnet","messages"),("codex","local-test","input")):
        reviewer = {"provider":provider,"model":model,"workload":"medium"}
        feature = request(url+"/features",{"title":"HTTP calculator","status":"next","criteria":CRITERIA})["id"]
        spec = {"feature_id":feature,"title":"Addition spec","kind":"spec","body":SPEC}
        doc = request(url+"/docs",spec)["id"]
        prior = request(url+"/runs",{"kind":"ask","prompt":PRIOR,"feature_id":feature,"selection":dev})
        wait_for(prior,"complete")
        (home/"sprint-started").unlink(missing_ok=True)
        started = request(url+"/runs",{"kind":"sprint","prompt":SPRINT,"selection":dev,
                                        "conversation_id":prior["conversation_id"],"reviewer":reviewer})
        await_input(started,lambda r:r["input_open"] and (home/"sprint-started").is_file(),25)
        request(url+"/docs",{**spec,"id":doc,"revision":1,"body":"Later unapproved scope."})
        steer = "runs/"+started["id"]+"/steer"
        request(steer,{**update(REJECTED),"stage":"repair"},status=409)
        for text in UPDATES:
            request(steer,{**update(text),"stage":"development"})
        run = wait_for(started,"verified",timeout=45)
        assert [i["body"] for i in run["inputs"] if i["status"]=="accepted"] == UPDATES
        assert run["answer"]==DEV_ANSWER and not run["jobs"] and not run["input_open"]
        assert run["delivery"]["stage"]=="approved"
        result, = run["delivery"]["rounds"]
        assert result["reviewer"]["provider"]==provider and result["reviewer"]["model"]==model
        assert result["check"]=="passed" and result["verdict"]=="approved" and result["evidence"]==EVIDENCE
        assert all(text in result["verification"] for text in (result["tree"],"/add/2/3 200 5","/add/-6/2 200 -4"))
        assert "+    return a + b" in run["diff"] and "return a - b" in (root/"calculator.py").read_text()
        assert sql(f"SELECT string_agg(step,',' ORDER BY recorded_at) FROM model_usage WHERE run_id='{run['id']}'")=="lead,review"
        assert all(path.read_text() == CANARY for path in controls)
        assert "private-link" in run["diff"] and str(sibling) in run["diff"]
        dev_calls = [json.loads(line) for line in (home/"calls").read_text().splitlines()]
        dev_turn = next(c for c in reversed(dev_calls) if TOOL_LOG in str(c["input"]))
        assert PRIOR in str(dev_turn["input"]) and all(t in str(dev_turn["input"]) for t in UPDATES)
        assert any(TOOL_LOG in str(i.get("output")) for i in dev_turn["input"])
        calls = [json.loads(line) for line in (root.parent/provider/"calls").read_text().splitlines()]
        rev = [c for c in calls if "Subfloor. Role REV." in str(c[key])]
        initial, inspected, closed = rev
        assert "Marked" in str(closed[key][-1])
        assert all(token not in str(rev) for token in (PRIOR,REJECTED,DEV_ANSWER,TOOL_LOG,HIDDEN,"Later unapproved scope."))
        prompt = next(text for text in user_text(initial[key]) if SPRINT in text)
        scope = json.loads(prompt.split("\nAgreed requirements: ")[1].splitlines()[0])
        assert scope["assignment"]==SPRINT and scope["accepted_updates_in_order"]==UPDATES
        assert CRITERIA in scope["linked_scope"] and SPEC in scope["linked_scope"]
        evidence = json.loads(prompt.split("\nHost dev evidence: ")[1].splitlines()[0])
        assert evidence["passed"] and evidence["command"]==CHECK and evidence["verification"]==result["verification"]
        assert result["base"] in prompt and result["tree"] in evidence["verification"]
        tools = {t.get("name") or t["type"] for t in initial["tools"]}
        if provider=="claude":
            # REV has the shell, the web, sub-agents and research; no questions or writes.
            # A host with boxes offers them to every role.
            boxes={"mcp__subfloor__"+t for t in ("run_on_machine","machine_output","test_box")}
            assert tools-{"DeferredToolPlaceholder"}-boxes=={"Read","Glob","Grep","Bash","WebSearch","WebFetch",
                *("mcp__subfloor__"+t for t in ("subfloor_docs","delegate_subagent","research","research_result","project_records","sf_question"))},tools
            outputs = {p["tool_use_id"]:p for m in inspected[key] for p in m["content"] if isinstance(p,dict) and p["type"]=="tool_result"}
            assert "return a + b" in str(outputs["toolu_read0"]) and "+    return a + b" in str(outputs["toolu_read1"])
            assert str(sibling) in str(inspected[key])
            assert all(outputs[f"toolu_read{i}"].get("is_error") for i in range(3,6))
            denied = outputs["toolu_read2"].get("is_error") and CANARY not in str(outputs)
        else:
            assert {"delegate_subagent","web_search","research"} <= tools and not tools & {"update_project_record"},tools
            assert initial["prompt_cache_key"]!=dev_turn["prompt_cache_key"]
            output, = [i["output"] for i in inspected[key] if i["type"]=="function_call_output"]
            assert "return a + b" in str(output) and "+    return a + b" in str(output)
            assert "WRITE_DENIED" in str(output)
            assert all(text in str(output) for text in ("history-","built 5","temporary")), output
            assert str(output).count("PROBE_DENIED") == 3 and "PROBE_ALLOWED" not in str(output), output
            assert shlex.quote(str(sibling)) in str(inspected[key])
            assert ("READ_ALLOWED" in str(output)) == (CANARY in str(output)),output
            denied = "READ_DENIED" in str(output) and CANARY not in str(output)
        print(f"Installed Codex DEV → {provider} REV, live steering, loopback HTTP check, patch inspection. "
              f"Credential read {'denied' if denied else 'ALLOWED'}",flush=True)
        if not denied:
            failures.append(provider)
    assert not failures, f"REV could read a credential: {failures}"
