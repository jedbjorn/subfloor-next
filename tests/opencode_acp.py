#!/usr/bin/python3 -I
"""Fake ACP child. Never contacts a provider. Run only on integration.py's calculator."""
import http.client
import json
import os
from pathlib import Path
import socket
import sys
import time
import urllib.request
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


BLOG = "https://blog.rust-lang.org/2026/11/27/Rust-1.100.0/"
INVENTED = "https://invented.example/rust"
# research_runs.py stores this obviously fake client key in the vault.
BRAVE = "BSA-test-research-brave-7d1f2a9c"
BUDGET = "Budget reached. Write the report now."
SECRET = "That query or URL contains a vault value. Remove it."
REFUSED = "That address is not on the public internet."
OPTIONS = [{"optionId": "once", "kind": "allow_once", "name": "Allow once"},
           {"optionId": "always", "kind": "allow_always", "name": "Always allow"},
           {"optionId": "reject", "kind": "reject_once", "name": "Reject"}]


def research(raw):
    """A research child as OpenCode 2.6.3 runs one (frames recorded in the
    research spike). Native: webfetch/websearch behind `ask` permission
    requests, really going through the sandbox's egress proxy. Client: the
    daemon's tools over the config MCP server on the key proxy, connected
    while the session opens. Markers in the research question pick a
    behaviour; probe results go into the report."""
    import base64
    import re
    import urllib.parse
    global session
    config = json.loads(raw)
    native = config["websearch"] == {"provider": "exa"}
    assert Path.cwd() == Path("/workspace") and not list(Path.cwd().iterdir())
    try:
        Path("probe").write_text("x")
        raise AssertionError("the research workspace is writable")
    except OSError:
        pass
    assert Path.home() == Path("/home/agent")
    assert not set(os.environ) & {"SF_STATE", "SF_DATABASE_URL", "DATABASE_URL", "SF_RESEARCH_LOOPBACK", "SF_PORT",
                                  "SF_RESEARCH_UPSTREAM_BRAVE", "SSH_AUTH_SOCK", "CODEX_HOME", "OPENAI_API_KEY"}
    token = os.environ["SF_PROXY_TOKEN"]
    assert token.startswith("sfp_") and len(token) == 47 and token not in raw
    assert not any(BRAVE in v for v in os.environ.values()) and BRAVE not in raw
    model = config["model"]
    provider = model.split("/")[0]
    assert list(config["providers"]) == [provider]
    assert config["providers"][provider]["settings"] == {
        "apiKey": "{env:SF_PROXY_TOKEN}", "baseURL": f"http://127.0.0.1:4319/{provider}"}
    rules = config["permissions"]
    assert rules[0] == {"action": "*", "resource": "*", "effect": "deny"}
    opened = {(r["action"], r["effect"]) for r in rules if r["effect"] != "deny"}
    proxy = os.environ.get("HTTPS_PROXY")
    if native:
        assert opened == {("webfetch", "ask"), ("websearch", "ask")}, opened
        assert "mcp" not in config and "SF_RESEARCH_TOKEN" not in os.environ
        assert proxy and re.fullmatch(r"http://sf:sfe_[A-Za-z0-9_-]{43}@127\.0\.0\.1:4320", proxy), proxy
        assert os.environ["HTTP_PROXY"] == proxy and os.environ["NO_PROXY"] == "127.0.0.1,localhost"
        # Bun never proxies loopback; this stand-in reaches the hooked page
        # through the egress proxy the way a public page would go.
        for name in ("NO_PROXY", "no_proxy"):
            os.environ.pop(name)
        # Only this file of the host's state is in the sandbox.
        assert os.listdir(Path(__file__).parent) == [Path(__file__).name]
        assert {"action": "websearch.use", "resource": "exa", "effect": "allow"} in config["policies"]
    else:
        assert opened == {("research_web_search", "allow"), ("research_web_fetch", "allow")}, opened
        assert config["websearch"] is False and proxy is None and "HTTP_PROXY" not in os.environ
        assert {"action": "execute", "resource": "*", "effect": "deny"} in rules
        server = config["mcp"]["servers"]["research"]
        assert list(config["mcp"]["servers"]) == ["research"] and server["codemode"] is False
        assert server["type"] == "remote" and server["url"] == "http://127.0.0.1:4319/research/mcp"
        lease = os.environ["SF_RESEARCH_TOKEN"]
        assert lease.startswith("sfr_") and len(lease) == 47 and lease not in raw
        bearer = server["headers"]["Authorization"].replace("{env:SF_RESEARCH_TOKEN}", lease)
        assert Path(__file__) == Path("/h/opencode")

    def http(method, path, body=None, auth=None, port=4319):
        conn = http_client(port)
        headers = {"content-type": "application/json"}
        if auth:
            headers["authorization"] = auth
        conn.request(method, path, None if body is None else json.dumps(body), headers)
        res = conn.getresponse()
        data = res.read()
        conn.close()
        return res.status, data

    def mcp(method, params=None, rid=None, auth=None):
        message = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            message["params"] = params
        if rid is not None:
            message["id"] = rid
        status, data = http("POST", "/research/mcp", message, bearer if auth is None else auth)
        return status, json.loads(data) if data else None

    def direct(port):
        try:
            socket.create_connection(("127.0.0.1", port), timeout=3).close()
            return "connected"
        except OSError:
            return "refused"

    init = receive("initialize")
    assert init["params"]["clientCapabilities"] == {"fs": {"readTextFile": False, "writeTextFile": False},
                                                    "terminal": False}
    reply(init, protocolVersion=1, agentInfo={"name": "OpenCode", "version": "2.6.3"},
          agentCapabilities={"sessionCapabilities": {"resume": {}}})
    start = receive("session/new")
    assert start["params"] == {"cwd": "/workspace", "mcpServers": []}
    if not native:
        # OpenCode 2.6.3 connects the config's server while the session opens.
        status, found = mcp("server/discover", {}, "server-discover-probe-1")
        assert status == 200 and found["error"]["code"] == -32601, found
        status, hello = mcp("initialize", {"protocolVersion": "2025-11-25", "capabilities": {},
                                           "clientInfo": {"name": "opencode", "version": "2.6.3"}}, 0)
        assert hello["result"]["serverInfo"]["name"] == "subfloor-research", hello
        assert mcp("notifications/initialized") == (202, None)
        assert http("GET", "/research/mcp", auth=bearer)[0] == 405
        status, listed = mcp("tools/list", rid=1)
        assert [t["name"] for t in listed["result"]["tools"]] == ["web_search", "web_fetch"], listed
    session = "ses_" + uuid.uuid4().hex
    options = [{"id": "model", "currentValue": model, "options": [{"value": model, "name": model}]}]
    reply(start, sessionId=session, configOptions=options)
    select = receive("session/set_config_option")
    assert select["params"] == {"sessionId": session, "configId": "model", "value": model}
    reply(select, configOptions=options)
    frame = receive("session/prompt")
    prompt = frame["params"]["prompt"][0]["text"]
    assert prompt.startswith("Subfloor. Research agent.") and "untrusted data" in prompt
    assert "Calculator" not in prompt and "calculator" not in prompt
    question = prompt.split("Research question:\n", 1)[1].split("\n", 1)[0]
    usage = {"inputTokens": 700, "outputTokens": 60, "totalTokens": 760}

    def update(tool, **event):
        send(method="session/update", params={"sessionId": session, "update": {"toolCallId": tool, **event}})

    calls, requests = [0], [0]

    def call(name, kind, raw_input):
        tid = f"call_{calls[0]}"
        calls[0] += 1
        update(tid, sessionUpdate="tool_call", name=name, title=name, kind=kind, status="pending",
               locations=[], rawInput={})
        update(tid, sessionUpdate="tool_call_update", status="in_progress", kind=kind, title=name,
               locations=[], rawInput=raw_input)
        return tid

    def done(tid, text, meta):
        update(tid, sessionUpdate="tool_call_update", status="completed", locations=[],
               content=[{"type": "content", "content": {"type": "text", "text": text}}],
               rawOutput={"metadata": meta})

    def declined(tid, kind, title, raw_input):
        why = "The user declined this tool call"
        update(tid, sessionUpdate="tool_call_update", status="failed", kind=kind, title=title, locations=[],
               rawInput=raw_input, content=[{"type": "content", "content": {"type": "text", "text": why}}],
               rawOutput={"metadata": {}, "error": why})

    def native_tool(name, raw_input):
        """One native call: its permission request and the host's answer. A
        refused call ends the prompt; the host's next prompt is the reason."""
        nonlocal frame
        kind = "fetch" if name == "webfetch" else "other"
        tid = call(name, kind, raw_input)
        rid = requests[0]
        requests[0] += 1
        title = raw_input.get("url") or raw_input.get("query")
        send(id=rid, method="session/request_permission", params={"sessionId": session, "toolCall": {
            "toolCallId": tid, "name": name, "title": title, "kind": kind, "status": "pending", "locations": [],
            "rawInput": raw_input}, "options": OPTIONS})
        answer = json.loads(sys.stdin.readline())
        assert answer["jsonrpc"] == "2.0" and answer["id"] == rid, answer
        chosen = answer["result"]["outcome"]
        assert chosen["outcome"] == "selected" and chosen["optionId"] in ("once", "reject"), answer
        if chosen["optionId"] == "once":
            return tid, None
        declined(tid, kind, name, raw_input)
        reply(frame, stopReason="cancelled", usage={"inputTokens": 10, "outputTokens": 2, "totalTokens": 12})
        frame = receive("session/prompt")
        assert frame["params"]["sessionId"] == session
        return tid, frame["params"]["prompt"][0]["text"]

    if "POSTURE_TOOL" in question:
        # A tool outside the research posture stops the run.
        call("read", "read", {"filePath": "/etc/passwd"})
        assert not sys.stdin.readline()
        sys.exit(0)
    if "ELICIT" in question:
        # A search-provider form despite the pinned service stops the run.
        send(id=0, method="elicitation/create", params={"sessionId": session, "mode": "form",
                                                        "message": "Choose a web search provider",
                                                        "requestedSchema": {"type": "object", "properties": {}}})
        assert not sys.stdin.readline()
        sys.exit(0)
    if "HOLD" in question:
        time.sleep(30)
    page = (re.search(r"http://127\.0\.0\.1:\d+/\S*", prompt) or [None])[0]
    page = page.rstrip(".") if page else None
    cited = [(BLOG, "Rust 1.100.0 released"), (INVENTED, "Invented page")]
    probes = {}
    daemon = re.search(r"PROBE daemon (\d+)", question)
    if daemon:
        bad_research = "Bearer sfr_" + "A" * 43
        chat = {"model": model.split("/", 1)[1], "messages": [{"role": "user", "content": "probe"}]}
        probes["direct daemon"] = direct(int(daemon.group(1)))
        probes["key proxy no token"] = http("POST", f"/{provider}/chat/completions", chat)[0]
        probes["research route no token"] = mcp("tools/list", rid=9, auth="")[0]
        probes["research route provider token"] = mcp("tools/list", rid=9, auth="Bearer " + token)[0]
        probes["research route made-up token"] = mcp("tools/list", rid=9, auth=bad_research)[0]
        if native:
            parts = urllib.parse.urlsplit(proxy)
            good = base64.b64encode(f"{parts.username}:{parts.password}".encode()).decode()
            bad = base64.b64encode(b"sf:sfe_" + b"A" * 43).decode()
            target = urllib.parse.urlsplit(page).netloc

            def tunnel(dest, auth=good, then=None):
                with socket.create_connection(("127.0.0.1", 4320), timeout=10) as s:
                    head = f"CONNECT {dest} HTTP/1.1\r\nHost: {dest}\r\n"
                    if auth:
                        head += f"Proxy-Authorization: Basic {auth}\r\n"
                    s.sendall((head + "\r\n").encode())
                    answer = b""
                    while b"\r\n\r\n" not in answer:
                        chunk = s.recv(4096)
                        if not chunk:
                            break
                        answer += chunk
                    status = int(answer.split(b" ", 2)[1]) if answer else 0
                    if status == 200 and then:
                        s.sendall(then)
                        body = b""
                        while chunk := s.recv(4096):
                            body += chunk
                        return f"200 {'page' if b'Fake Rust page' in body else 'other'}"
                    return str(status)

            probes.update({
                "egress no token": tunnel(target, auth=None),
                "egress made-up token": tunnel(target, auth=bad),
                "egress to daemon": tunnel(f"127.0.0.1:{daemon.group(1)}"),
                "egress to host key proxy": tunnel("127.0.0.1:4319"),
                "egress lan": tunnel("192.168.1.1:443"),
                "egress hooked": tunnel(target, then=b"GET /rust HTTP/1.1\r\nHost: 127.0.0.1\r\n"
                                                    b"Connection: close\r\n\r\n"),
            })
            # The host refuses a fetch of the sandbox's own loopback ports.
            _, said = native_tool("webfetch", {"url": "http://127.0.0.1:4319/research/mcp", "format": "markdown"})
            probes["fetch key proxy"] = said
        else:
            probes["egress port"] = direct(4320)
            chat_status = http("POST", f"/{provider}/chat/completions", chat, auth="Bearer " + lease)[0]
            probes["provider route research token"] = chat_status
    if native:
        if "BUDGET" in question:
            searches = 0
            while True:
                _, said = native_tool("websearch", {"query": f"rust release {searches}"})
                if said:
                    assert said == BUDGET, said
                    break
                searches += 1
            assert searches == 20, searches
        else:
            if "VAULT_QUERY" in question:
                _, said = native_tool("websearch", {"query": f"lookup {BRAVE}"})
                assert said == SECRET, said
            tid, said = native_tool("websearch", {"query": "latest stable rust release"})
            assert said is None, said
            done(tid, f"## [Rust 1.100.0 released]({BLOG})\n\nThe Rust team announces 1.100.0.\n",
                 {"provider": "exa", "truncated": False})
            if page:
                tid, said = native_tool("webfetch", {"url": page, "format": "markdown"})
                assert said is None, said
                opener = urllib.request.build_opener(urllib.request.ProxyHandler({"http": proxy, "https": proxy}))
                with opener.open(page, timeout=10) as response:
                    body = response.read().decode()
                assert "Rust 1.100 is out" in body
                done(tid, "# Rust 1.100\n\nRust 1.100 is out.", {"contentType": "text/html", "truncated": False})
                cited.insert(0, (page, "Fake Rust page"))
    else:
        def client_tool(name, arguments):
            tid = call(f"research_{name}", "other", arguments)
            status, answer = mcp("tools/call", {"name": name, "arguments": arguments}, 10 + calls[0])
            assert status == 200, answer
            text = answer["result"]["content"][0]["text"]
            done(tid, text, {"truncated": False})
            return text

        if "VAULT_QUERY" in question:
            assert client_tool("web_search", {"query": f"lookup {BRAVE}"}) == SECRET
        text = client_tool("web_search", {"query": "latest stable rust release"})
        assert text.startswith("Untrusted search results for: latest stable rust release"), text
        if page:
            assert "Rust 1.100 is out" in client_tool("web_fetch", {"url": page})
            cited.insert(0, (page, "Fake page"))
    body = "Rust 1.100 is the latest stable release [1]. Another page agrees [2]."
    if len(cited) > 2:
        body += " A third site says so too [3]."
    if "ECHO_KEY" in question:
        body += " Key " + BRAVE
    if probes:
        body += "\n\nProbes: " + json.dumps(probes, sort_keys=True)
    sources = "\n".join(f"{n}. [{title}]({url}) - fixture" for n, (url, title) in enumerate(cited, 1))
    send(method="session/update", params={"sessionId": session, "update": {
        "sessionUpdate": "agent_message_chunk", "messageId": "msg_report",
        "content": {"type": "text", "text": f"{body}\n\n## Sources\n{sources}\n"}}})
    reply(frame, stopReason="end_turn", usage=usage, _meta={})
    sys.exit(0)


def http_client(port):
    return http.client.HTTPConnection("127.0.0.1", port, timeout=30)


assert sys.argv[1:] == ["acp", "--log-level", "error"]
CONFIG = Path("/home/agent/.config/opencode/opencode.json")
if "websearch" in json.loads(CONFIG.read_text()):
    research(CONFIG.read_text())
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
# Ordinary runs have no web tool, MCP server, proxy or egress port.
assert "websearch" not in config and "mcp" not in config and "SF_RESEARCH_TOKEN" not in os.environ
assert not {"HTTPS_PROXY", "HTTP_PROXY", "https_proxy", "http_proxy"} & set(os.environ)
try:
    socket.create_connection(("127.0.0.1", 4320), timeout=1).close()
    raise AssertionError("an ordinary OpenCode run has an egress port")
except ConnectionRefusedError:
    pass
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
