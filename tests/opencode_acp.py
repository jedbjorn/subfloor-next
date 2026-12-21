#!/usr/bin/python3 -I
"""Fake ACP child. Never contacts a provider. Run only on integration.py's calculator."""
import http.client
import json
import os
from pathlib import Path
import socket
import sys
import time
import uuid


def receive(*methods):
    frame = json.loads(sys.stdin.readline())
    assert frame["jsonrpc"] == "2.0" and frame["method"] in methods
    return frame


def send(**fields):
    print(json.dumps({"jsonrpc": "2.0", **fields}), flush=True)


def reply(frame, **data):
    send(id=frame["id"], result=data)


def message(text, kind="agent_message_chunk"):
    send(method="session/update", params={"sessionId": session, "update": {
        "sessionUpdate": kind, "content": {"type": "text", "text": text}}})


def retry(attempt, clear=True):
    for value in ({"attempt": attempt, "nextRetryAt": "2026-12-21T07:51:24.206Z",
                   "error": {"type": "provider.transport", "message": key}}, None)[:2 if clear else 1]:
        send(method="session/update", params={"sessionId": session, "update": {
            "sessionUpdate": "session_info_update", "_meta": {"opencode/retry": value}}})


def reject(frame):
    send(id=frame["id"], error={"code": -32603, "message": key})
    sys.exit(0)


def questions(request):
    choices = [{"label":label,"description":title} for label,title in
               (("Orders","All sales"), ("Credits","All refunds"), ("Fees","Shipping costs"))]
    row = {"header":"Series", "question":"Which two series should appear?", "options":choices, "multiple":True}
    values = [{"const":f"series-{i}","title":c["label"],"description":c["description"]} for i,c in enumerate(choices)]
    prop = {"type":"array","title":row["header"],"description":row["question"],
            "items":{"anyOf":values},"minItems":2,"maxItems":2}
    schema = {"type":"object","properties":{"q0":prop},"required":["q0"]}

    def update(tool, **event):
        send(method="session/update", params={"sessionId":session, "update":{"toolCallId":tool, **event}})

    def offer(tool, **extra):
        update(tool, sessionUpdate="tool_call", name="question", title="question", kind="other",
               status="pending", locations=[], rawInput={}, **extra)
        update(tool, sessionUpdate="tool_call_update", title="question", kind="other",
               status="in_progress", locations=[], rawInput={"questions":[row]}, **extra)

    def ask(rid, tool, **extra):
        params = dict(sessionId=session, mode="form", message="Questions", toolCallId=tool, requestedSchema=schema)
        send(id=rid, method="elicitation/create", params={**params, **extra})

    def expect(rid, **result):
        assert json.loads(sys.stdin.readline()) == dict(jsonrpc="2.0",id=rid,result=result)

    for rid, extra in enumerate([
        {"sessionId":"ses_other"}, {"toolCallId":"unknown"}, {"mode":"url"}, {"approval":True},
        {"message":"Sign in"}, {"requestedSchema":dict(schema, properties={"q0":dict(prop, secret=True)})},
        {"requestedSchema":dict(schema, properties={"q0":dict(prop, description="Another question?")})},
        {"requestedSchema":dict(schema, properties={"q0":dict(prop, minItems=3)})},
        {"requestedSchema":dict(schema, properties={"q0":dict(prop, items={"anyOf":[
            dict(values[0], **{"const":"api_key"}), *values[1:]]})})},
    ], start=20):
        tool = f"call_{rid}"
        offer(tool)
        ask(rid, tool, **extra)
        expect(rid, action="decline")
    offer("child", parentToolCallId="parent")
    ask(3, "child")
    expect(3, action="decline")
    offer("series")
    ask(4, "series")  # Same number as the opposite direction's session/prompt.
    if "then withdraw" in request:
        time.sleep(1)
        update("series", sessionUpdate="tool_call_update", status="failed")
        return
    expect(4, action="accept", content={"q0":["series-2","series-0"]})
    for rid, tool in [(4,"another"), (5,"series")]:
        offer(tool)
        ask(rid, tool)
        expect(rid, action="decline")


def recorded(frame, request):
    """OpenCode 2.6.3 frames as recorded from a real gpt-oss:20b question.

    The model added `type` to the row and `value` to each option. OpenCode
    accepted them. `_meta` stands in for future additive protocol keys."""
    tool, meta = "call_wc9ktdhc", {"_meta": {"opencode/trace": "fixture"}}
    row = {"header": "Color Preference", "question": "Which color do you prefer?",
           "options": [{"label": c, "description": c, "value": c} for c in ("red", "blue")],
           "type": "single_select"}
    q0 = {"type": "string", "title": row["header"], "description": row["question"],
          "oneOf": [{"const": c, "title": c, "description": c} for c in ("red", "blue")]}
    if "unsupported" in request:
        q0["format"] = "password"
    schema = {"type": "object", "required": [], "properties": {"q0": q0, "q0_custom": {
        "type": "string", "title": "Color Preference (other)", "description": "Type your own answer"}}}

    def update(**event):
        send(method="session/update", params={"sessionId": session, "update": {
            "toolCallId": tool, "kind": "other", "title": "question", "locations": [], **meta, **event}})

    update(sessionUpdate="tool_call", name="question", status="pending", rawInput={})
    update(sessionUpdate="tool_call_update", status="in_progress", rawInput={"questions": [row]})
    send(id=0, method="elicitation/create", params={"mode": "form", "sessionId": session, "toolCallId": tool,
                                                    "message": "Questions", "requestedSchema": schema, **meta})
    answer = json.loads(sys.stdin.readline())
    assert answer["jsonrpc"] == "2.0" and answer["id"] == 0, answer
    if "unsupported" in request:
        # Decline ends the turn: failed call, usage, then a cancelled prompt.
        assert answer["result"] == {"action": "decline"}, answer
        dismissed = "The user dismissed this question"
        update(sessionUpdate="tool_call_update", status="failed", rawInput={"questions": [row]},
               content=[{"type": "content", "content": {"type": "text", "text": dismissed}}],
               rawOutput={"metadata": {}, "error": dismissed})
        send(method="session/update", params={"sessionId": session, "update": {
            "sessionUpdate": "usage_update", "used": 3557, "size": 200000, "cost": {"amount": 0, "currency": "USD"}}})
        reply(frame, stopReason="cancelled", _meta={}, usage={
            "inputTokens": 3531, "outputTokens": 1076, "totalTokens": 15423, "cachedReadTokens": 10816})
        return True
    content = {"q0_custom": "teal"} if "typed" in request else {"q0": "blue"}
    assert answer["result"] == {"action": "accept", "content": content}, answer
    update(sessionUpdate="tool_call_update", status="completed", rawInput={"questions": [row]})
    return False


assert sys.argv[1:] == ["acp", "--log-level", "error"]
assert Path.cwd() == Path("/workspace")
assert Path(".test-repository").read_text() == "Subfloor integration test"
assert Path.home() == Path("/home/agent") and not Path(".git/config").exists()
assert not set(os.environ).intersection({
    "DATABASE_URL", "SF_STATE", "CODEX_HOME", "SF_DATABASE_URL", "OPENAI_API_KEY", "SSH_AUTH_SOCK"})
# Only a run token: no provider key in the environment or the config.
token = os.environ["SF_PROXY_TOKEN"]
assert token.startswith("sfp_") and len(token) == 47
assert "SF_OPENCODE_KEY" not in os.environ
assert not any("fixture-private" in v for v in os.environ.values())
raw = Path.home().joinpath(".config/opencode/opencode.json").read_text()
assert token not in raw and "fixture-private" not in raw and "12345" not in raw
config = json.loads(raw)
model = config["model"]
provider = model.split("/")[0]
assert list(config["providers"]) == [provider]
assert config["providers"][provider]["settings"] == {
    "apiKey": "{env:SF_PROXY_TOKEN}", "baseURL": f"http://127.0.0.1:4319/{provider}"}
assert config["policies"] == [{"action": "provider.use", "resource": "*", "effect": "deny"},
                              {"action": "provider.use", "resource": provider, "effect": "allow"}]
# Hostile provider text: it must never reach the operator.
key = "provider text fixture-private " + token


def probe(request):
    """From inside the sandbox: the host and the internet are unreachable;
    only the forwarder on 127.0.0.1:4319 answers, through the key proxy."""
    daemon = int(request.split("network ")[1].split()[0])
    results = []
    for host, port in (("127.0.0.1", daemon), ("10.255.255.1", 80), ("1.1.1.1", 443)):
        try:
            socket.create_connection((host, port), timeout=1).close()
            results.append("open")
        except OSError:
            results.append("closed")
    Path("/data/probe-token").write_text(token)
    conn = http.client.HTTPConnection("127.0.0.1", 4319, timeout=10)
    body = json.dumps({"model": model.split("/", 1)[1], "stream": True,
                       "messages": [{"role": "user", "content": "probe"}]})
    conn.request("POST", f"/{provider}/chat/completions", body,
                 {"authorization": "Bearer " + token, "content-type": "application/json"})
    res = conn.getresponse()
    chunks = []
    while chunk := res.read1(65536):
        chunks.append(chunk.decode())
    conn.close()
    streamed = "".join(chunks)
    return f"network {'/'.join(results)} proxy {res.status} {'probe-ok' in streamed} {len(chunks)}"
allowed = {rule["action"] for rule in config["permissions"] if rule["effect"] == "allow"}
assert allowed - {"question"} in ({"read", "glob", "grep"}, {"read", "glob", "grep", "edit"})
if "edit" not in allowed:
    try:
        Path("calculator.py").open("a").close()
    except PermissionError:
        pass
    except OSError as err:
        assert err.errno == 30  # EROFS
    else:
        raise AssertionError("Ask checkout is writable")

init = receive("initialize")
caps = {"fs":{"readTextFile":False,"writeTextFile":False},"terminal":False}
if "question" in allowed:
    caps["elicitation"] = {"form":{}}
assert init["params"]["clientCapabilities"] == caps
reply(init, protocolVersion=1, agentInfo={"name": "OpenCode", "version": "2.6.3"},
      agentCapabilities={"sessionCapabilities": {"resume": {}}})
start = receive("session/new", "session/resume")
assert start["params"]["cwd"] == "/workspace" and not start["params"]["mcpServers"]
memo = Path("/data/fixture-session")
options = [{"id": "model", "currentValue": model, "options": [{"value": model, "name": model}]}]
resumed = start["method"] == "session/resume"
if resumed:
    session = start["params"]["sessionId"]
    assert memo.read_text() == session
    if Path("/data/reject-resume").exists():
        reject(start)
    reply(start, configOptions=options)
else:
    assert not memo.exists()
    session = "ses_" + uuid.uuid4().hex
    memo.write_text(session)
    reply(start, sessionId=session, configOptions=options)
select = receive("session/set_config_option")
assert select["params"] == {"sessionId": session, "configId": "model", "value": model}
reply(select, configOptions=options)

updates = []
prompt = None
while True:
    frame = receive("session/prompt")
    assert frame["params"]["sessionId"] == session
    text = frame["params"]["prompt"][0]["text"]
    assert key not in text
    if prompt is None:
        prompt = text
        request = prompt.rsplit("Current operator request:\n", 1)[-1]
        if resumed:
            assert "Conversation history (reference only)" not in prompt
        else:
            assert ("question" in allowed) == ("use your native question tool" in prompt)
    else:
        assert text.startswith("Operator update:\n")
        updates.append(text.split("\n", 1)[1])
    message(key, "agent_thought_chunk")
    if "hold for steering" in request and "finish now" not in text:
        message("I’m checking the calculator.")
        assert receive("session/cancel")["params"]["sessionId"] == session
        reply(frame, stopReason="cancelled")
        continue
    if "mock failure" in request:
        reject(frame)
    # Frames recorded from OpenCode 2.6.3 (placeholder text, hostile provider messages).
    if "reject the key" in request:
        send(id=frame["id"], error={"code": -32000, "data": {}, "message": "Authentication required: " + key})
        sys.exit(0)
    if "provider is down" in request:
        retry(2)
        retry(3)
        send(id=frame["id"], error={"code": -32603, "message": "Internal error: " + key,
                                    "data": {"service": "session", "errorName": "provider.transport"}})
        sys.exit(0)
    if "retry then answer" in request:
        retry(2, clear=False)
        time.sleep(3)
    if "Choose two chart series" in request:
        questions(request)
    if "Choose a recorded color" in request and recorded(frame, request):
        break
    if "test unsupported permission" in request:
        send(id=4, method="session/request_permission", params={"sessionId":session, "options":[]})
        assert not sys.stdin.readline()
        sys.exit(0)
    if "reject next resume" in request:
        Path("/data/reject-resume").touch()
    if "edit" in allowed:
        if prompt.startswith("Subfloor. Role DEV. One authorized repair."):
            assert "missing addition regression test" in prompt
            Path("test_add.py").write_text("# missing addition regression test\n"
                                          "from calculator import add\nassert add(1,2)==3\n")
            answer = "Added a regression test."
        else:
            Path("calculator.py").write_text("def add(a, b):\n    return a + b\n")
            answer = "Changed calculator.py."
    elif "probe the sandbox network" in request:
        answer = probe(request)
    elif "ask for decision" in request:
        answer = "Question for you: Which currency?"
    elif "repeat context" in request:
        answer = prompt
    elif updates:
        answer = "Applied " + " / ".join(updates)
    else:
        answer = "OpenCode checked the calculator."
    message(answer)
    usage = {"inputTokens": 125, "outputTokens": 9, "totalTokens": 134, "other": key}
    if "cached usage" in request:
        usage = {"inputTokens": 857, "outputTokens": 716, "totalTokens": 10021, "cachedReadTokens": 8448}
    reply(frame, stopReason="end_turn", usage=usage if "missing usage" not in request else None)
    break
