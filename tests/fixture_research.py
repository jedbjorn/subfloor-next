"""Research turns for tests/fixture-codex. Frame shapes follow Codex 0.178.0
as recorded in the research spike: `webSearch` items with `search` and
`openPage` actions, and dynamic `item/tool/call` requests. Markers in the
research question pick a behaviour."""
import json
import os
import re
import sys
import time
import uuid
from pathlib import Path

ON = ("code_mode", "code_mode_host")
OFF = ("shell_tool", "unified_exec", "shell_snapshot", "multi_agent", "multi_agent_v2",
       "default_mode_request_user_input", "request_permissions_tool", "hooks", "apps", "plugins",
       "remote_control", "remote_plugin", "memories", "view_image", "image_generation",
       "computer_use", "browser_use", "goals")

BLOG = "https://blog.rust-lang.org/2026/11/27/Rust-1.100.0/"
RELEASES = "https://blog.rust-lang.org/releases/"
INVENTED = "https://invented.example/rust"


def read():
    line = sys.stdin.readline()
    if not line:
        sys.exit(0)
    return json.loads(line)


def receive(method):
    frame = read()
    assert frame.get("method") == method, frame
    return frame


def reply(frame, **data):
    print(json.dumps({"id": frame["id"], "result": data}), flush=True)


def run():
    argv = sys.argv
    native = 'web_search="live"' in argv
    assert native or 'web_search="disabled"' in argv
    assert sum(a.startswith("web_search=") for a in argv) == 1
    for name in ON:
        assert f"features.{name}=true" in argv, name
    for name in OFF:
        assert f"features.{name}=false" in argv, name
    for setting in ('approval_policy="never"', "sandbox_workspace_write.network_access=false",
                    "skills.bundled.enabled=false", "project_doc_max_bytes=0"):
        assert setting in argv, setting
    assert "--enable" not in argv
    # An empty scratch directory: no checkout, no project files.
    assert Path.cwd().parent.name == "runner-scratch" and not list(Path.cwd().iterdir())
    assert not set(os.environ).intersection({"SF_RESEARCH_LOOPBACK", "SF_RESEARCH_UPSTREAM_BRAVE",
                                             "SF_DATABASE_URL", "SF_STATE"})
    home = Path(os.environ["CODEX_HOME"])

    initial = receive("initialize")
    assert initial["params"]["capabilities"]["experimentalApi"] is True
    reply(initial)
    receive("initialized")
    web = "live" if native else "disabled"
    if (home / "research-posture-mismatch").exists():
        web = "disabled" if native else "live"
    features = {**{f: True for f in ON}, **{f: False for f in OFF}, "tool_suggest": True}
    reply(receive("config/read"), config={
        "web_search": web, "tools": None, "features": features,
        "sandbox_workspace_write": {"writable_roots": [], "network_access": False},
        "agents": {"enabled": "agents.enabled=false" not in sys.argv},
        "mcp_servers": {"untrusted": {"command": "ignored"}}})
    reply(receive("skills/list"), data=[{"skills": [{"path": "/private/skill"}]}])
    frame = receive("thread/start")
    params = frame["params"]
    assert params["ephemeral"] is True and params["approvalPolicy"] == "never"
    assert params["environments"] == [] and params["selectedCapabilityRoots"] == []
    assert "sandbox" not in params and Path(params["cwd"]) == Path.cwd()
    assert params["config"]["mcp_servers"]["untrusted"] == {"enabled": False}
    assert params["config"]["skills"]["config"] == [{"path": "/private/skill", "enabled": False}]
    policy = params["permissions"]
    assert params["config"]["permissions"][policy] == {"filesystem": {":root": "none"},
                                                      "network": {"enabled": False}}
    names = [t["name"] for t in params["dynamicTools"]]
    assert names == ([] if native else ["web_search", "web_fetch"]), names
    for tool in params["dynamicTools"]:
        assert tool["type"] == "function" and tool["deferLoading"] is False
    session = str(uuid.uuid4())
    reply(frame, thread={"id": session, "ephemeral": True, "environments": []},
          activePermissionProfile={"id": policy, "extends": None}, runtimeWorkspaceRoots=[],
          instructionSources=[], approvalPolicy="never", cwd=str(Path.cwd()),
          model=params.get("model"), reasoningEffort=params["config"].get("model_reasoning_effort"),
          sandbox={"type": "readOnly", "networkAccess": False})
    frame = receive("turn/start")
    assert frame["params"]["threadId"] == session
    prompt = frame["params"]["input"][0]["text"]
    turn = str(uuid.uuid4())
    (home / "research-prompt").write_text(prompt)
    reply(frame, turn={"id": turn})
    question = prompt.split("Research question:\n", 1)[1].split("\n", 1)[0]

    def emit(method, **p):
        print(json.dumps({"method": method, "params": {"threadId": session, "turnId": turn, **p}}),
              flush=True)

    if "HOLD" in question:
        # Held until cancelled, stopped by a restart or released by the test.
        until = time.monotonic() + 30
        while time.monotonic() < until and not (home / "research-release").exists():
            time.sleep(.1)
    if "FAIL_TURN" in question:
        emit("turn/completed", turn={"id": turn, "status": "failed", "error": {"message": "provider text"}})
        sys.exit(1)

    cited = []
    if native:
        searches = 21 if "BUDGET" in question else 1
        for n in range(searches):
            item = {"type": "webSearch", "id": f"exec-{n}", "query": "", "action": None, "results": None}
            emit("item/started", item=item)
            emit("item/completed", item={**item, "query": "latest stable rust release",
                 "action": {"type": "search", "query": "latest stable rust release", "queries": None},
                 "results": [{"type": "text_result", "domain": "blog.rust-lang.org", "ref_id": f"turn0search{n}",
                              "snippet": "Release announcements", "title": "The Rust Release Announcements",
                              "url": RELEASES}]})
        emit("item/completed", item={"type": "webSearch", "id": "exec-open", "query": BLOG,
             "action": {"type": "openPage", "url": BLOG},
             "results": [{"type": "text_result", "domain": "blog.rust-lang.org", "ref_id": "turn0view0",
                          "snippet": "Total lines: 80", "title": "Announcing Rust 1.100.0", "url": BLOG}]})
        cited = [(BLOG, "Announcing Rust 1.100.0"), (RELEASES, "Release announcements"),
                 (INVENTED, "Invented page")]
    else:
        page = re.search(r"http://127\.0\.0\.1:\d+/\S*", prompt).group().rstrip(".")
        calls = [("call-1", "web_search", {"query": "latest stable rust release"}),
                 ("call-2", "web_fetch", {"url": page})]
        results = []
        for n, (call, tool, args) in enumerate(calls, start=50):
            emit("item/started", item={"type": "dynamicToolCall", "id": call, "namespace": None,
                 "tool": tool, "arguments": args, "status": "inProgress"})
            print(json.dumps({"id": n, "method": "item/tool/call", "params": {
                "supportedResultFormat": "structuredContent", "threadId": session, "turnId": turn,
                "callId": call, "namespace": None, "tool": tool, "arguments": args}}), flush=True)
            answer = read()
            assert answer["id"] == n and answer["result"]["success"] is True, answer
            results.append(answer["result"]["contentItems"][0]["text"])
        assert results[0].startswith("Untrusted search results for: latest stable rust release"), results[0]
        assert BLOG in results[0]
        assert results[1].startswith("Untrusted page content from " + page), results[1]
        assert "Rust 1.100 is out" in results[1]
        # Replays and tools the run does not offer are refused.
        print(json.dumps({"id": 60, "method": "item/tool/call", "params": {
            "threadId": session, "turnId": turn, "callId": "call-1", "namespace": None,
            "tool": "web_search", "arguments": {"query": "again"}}}), flush=True)
        again = read()
        assert again["id"] == 60 and again["result"]["success"] is False, again
        print(json.dumps({"id": 61, "method": "item/tool/call", "params": {
            "threadId": session, "turnId": turn, "callId": "call-9", "namespace": None,
            "tool": "shell", "arguments": {"command": ["pwd"]}}}), flush=True)
        refused = read()
        assert refused["id"] == 61 and refused["error"]["code"] == -32601, refused
        cited = [(page, "Fake page"), (BLOG, "Rust 1.100.0 released"), (INVENTED, "Invented page")]

    emit("thread/tokenUsage/updated", tokenUsage={"total": {"totalTokens": 1300},
         "last": {"inputTokens": 1200, "outputTokens": 100}})
    body = ("Rust 1.100 is the latest stable release [1]. The release list agrees [2]. "
            "A third site says so too [3].")
    if "This follows up earlier research #" in prompt:
        assert "Earlier sources:" in prompt and BLOG in prompt
        body = "Building on earlier research. " + body
    if "ECHO_KEY" in question:
        body += " Key " + (home / "vault-echo").read_text().strip()
    sources = "\n".join(f"{n}. [{title}]({url}) - fixture" for n, (url, title) in enumerate(cited, 1))
    emit("item/completed", item={"type": "agentMessage", "phase": "final_answer",
                                 "text": f"{body}\n\n## Sources\n{sources}\n"})
    emit("turn/completed", turn={"id": turn, "status": "completed"})
