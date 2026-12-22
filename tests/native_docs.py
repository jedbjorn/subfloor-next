"""Installed Codex app-server with scripted local responses, via --native-docs."""
import json
from pathlib import Path
import re
import runpy
import subprocess
import time
import uuid

# Native fixtures also load through runpy under python -I.
urls = runpy.run_path(str(Path(__file__).with_name("doc_urls.py")))
docs_url, site_base = urls["docs_url"], urls["site_base"]

TOOL = "subfloor_docs"
ASK = "Explain the readiness check for example 735."
NEXT = "$subfloor-docs workspace#add-a-project"
LATER = "Repeat the example number."
LIVE = f"[Live drive]({docs_url('help/admin.html#live-drive')})"
MIXED = f"[Consult other models during a Build]({docs_url('help/models.html#consult-other-models-during-a-build')})"
VM = "tailscale#let-devops-enroll-a-trusted-dev-machine"
ADVICE = "Keep both operands."
# Like every model in the account catalog, these run all tools through exec.
CODE_MODE = ("local-ops", "local-review", "local-build")
# Never reachable where Subfloor turns delegation or questions off.
DELEGATION = {"collaboration", "list_agent_models"}
CLOSED = DELEGATION | {"request_user_input_async", "message_user__request_user_input"}


def catalog(slugs=CODE_MODE):
    """Model metadata as codex-cli 0.178.0 reads it from the account's model list."""
    return {"models": [{
        "slug": slug, "display_name": slug, "description": "Fixture code-mode model",
        "base_instructions": "You are a scripted test model.",
        "default_reasoning_level": "medium",
        "supported_reasoning_levels": [{"effort": "medium", "description": "Medium"}],
        "shell_type": "unified_exec", "visibility": "list", "supported_in_api": True, "priority": 1,
        "availability_nux": None, "upgrade": None, "support_verbosity": False, "default_verbosity": None,
        "apply_patch_tool_type": "freeform", "truncation_policy": {"mode": "tokens", "limit": 10000},
        "experimental_supported_tools": ["request_user_input_async", "send_message_to_user_async", "clock",
                                         "multi_agent_v2_in_code_mode"],
        "supports_search_tool": True, "use_responses_lite": True, "context_window": 272000,
        "tool_mode": "code_mode_only", "multi_agent_version": "v2",
    } for slug in slugs]}


def outputs(body):
    found = {}
    for i in body["input"]:
        if i.get("type") == "function_call_output":
            found[i["call_id"]] = i["output"]
        elif i.get("type") == "custom_tool_call_output":
            # exec reports its status first, then each text() value.
            # A failure such as a disabled code-mode host is a plain string.
            items = i["output"]
            found[i["call_id"]] = items if isinstance(items, str) else "".join(x["text"] for x in items[1:])
    return found


def tools(body):
    """Tool names the model can call, directly or from exec, as the installed CLI offers them."""
    listed = list(body.get("tools", []))
    for item in body["input"]:
        if item.get("type") == "additional_tools":
            listed += item["tools"]
    names = set()
    for tool in listed:
        if tool.get("type") == "namespace" and tool["name"] == "functions":
            listed += tool["tools"]
            continue
        names.add(tool.get("name"))
        if tool.get("name") == "exec":
            names |= set(re.findall(r"^### `([^`]+)`$", tool["description"], re.M))
    return names - {"DeferredToolPlaceholder", "message_user"}


def respond(handler, body, api):
    """Select the next model reply. Every tool runs via the installed app-server."""
    reply = api["codex_reply"]
    results = outputs(body)

    model = body["model"]

    def use(key, name, arguments):
        if model in CODE_MODE:
            return reply(handler, {"type": "custom_tool_call", "name": "exec", "call_id": key, "id": "ctc_" + key,
                                   "status": "completed", "input": f"text(await tools.{name}({json.dumps(arguments)}));"})
        return reply(handler, {"type": "function_call", "name": name, "call_id": key,
                               "id": "fc_" + key, "arguments": json.dumps(arguments)})

    def call(key, query):
        return use(key, TOOL, {"query": query})

    if model == "local-ops":
        if not results:
            return call("machine", VM)
        answer = "Use a dedicated dev account."
    elif model == "local-helper":
        answer = ADVICE
    elif model == "local-build":
        if not results:
            return call("build", "models#consult-other-models-during-a-build")
        if "consult" not in results:
            return use("consult", "consult_helper", {"workload": "quick",
                       "brief": "What should the subtraction preserve?", "snippet": "a - b"})
        answer = "Left the implementation unchanged."
    elif model == "local-review":
        if not results:
            return call("review", "admin#live-drive")
        # A successful manual lookup must never be treated as a source read.
        prompt = next(s for s in api["user_text"](body["input"]) if "Subfloor. Role REV." in s)
        tree = json.loads(prompt.splitlines()[-1])["tree"]
        answer = json.dumps({"tree": tree, "verdict": "approved", "evidence": "The check passed."})
    else:
        assert model == "local-ask"
        if LATER in str(body["input"]):
            answer = "735"
        elif NEXT in str(body["input"]):
            if "exact" not in results:
                return call("exact", docs_url("help/models.html#consult-other-models-during-a-build"))
            answer = MIXED
        else:
            if "search" not in results:
                return call("search", "live drive")
            answer = LIVE
    return reply(handler, {"type": "message", "id": "msg_docs", "role": "assistant", "status": "completed",
                           "phase": "final_answer", "content": [{"type": "output_text", "text": answer}]})


def exercise(h, root):
    (root.parent / "native-docs").touch()

    def calls(model):
        data = (root.parent / "codex/calls").read_text().splitlines()
        return [c for c in map(json.loads, data) if c["model"] == model]

    def check(body, key, topic):
        expected = subprocess.check_output(["scripts/subfloor", "cli", "docs", topic],
                                           env=h.env, text=True).rstrip()
        assert 0 < len(expected.encode()) <= 4096
        data = outputs(body)[key]
        if isinstance(data, list):
            item, = data
            data = item["text"]
        assert data.rstrip() == expected, (key, data[:150], expected[:150])

    def lead(name):
        return {"provider": "codex", "model": name, "effort": "medium"}

    # Private DevOps can consult public guides without a project or a checkout.
    ops = h.request("ops/runs", {"prompt": "Describe example 54.", "request_id": str(uuid.uuid4()),
                                "choice": lead("local-ops")})
    for _ in range(300):
        row, = h.request("ops?conversation_id=" + ops["conversation_id"])["turns"]
        if row["status"] not in ("queued", "running"):
            break
        time.sleep(.05)
    assert row["status"] == "complete" and row["answer"] and row["context_stats"]["receipt"] == 0, row
    assert not h.request("state")["projects"] and not list((h.state / "worktrees").iterdir())
    first, after = calls("local-ops")
    assert tools(first) == tools(after) and TOOL in tools(first)
    assert not tools(first) & (CLOSED | {"shell", "exec_command", "shell_command", "write_stdin"})
    check(after, "machine", VM)
    print("✓ Private DevOps read a shipped guide through code mode with no project, shell or delegation", flush=True)

    project = h.request("projects", {"name": "Calculator", "path": str(root), "verify": "grep 'a - b' calculator.py"})
    url = "projects/" + project["id"]

    def ask(prompt, **extra):
        return h.wait_for(h.request(url + "/runs", {"kind": "ask", "prompt": prompt,
                          "selection": {"workload": "question", **lead("local-ask")}, **extra}), "complete")

    initial = ask(ASK)
    cid = initial["conversation_id"]
    second = ask(NEXT, conversation_id=cid)
    last = ask(LATER, conversation_id=cid)
    assert [r["answer"] for r in (initial, second, last)] == [LIVE, MIXED, "735"]
    assert second["context_stats"]["docs"]["section"] == "workspace#add-a-project"
    assert all(r["context_stats"]["resumed"] for r in (second, last))
    assert h.sql(f"SELECT count(distinct session_id) FROM runs WHERE conversation_id='{cid}'") == "1"
    start, searched, resumed, exact, idle = calls("local-ask")
    assert {TOOL, "collaboration"} <= tools(start) and "consult_helper" not in tools(start)
    assert LIVE not in str(start["input"]) and "SF_PROOF_DIR" not in str(start["input"])
    check(searched, "search", "live drive")
    check(exact, "exact", "models#consult-other-models-during-a-build")
    assert docs_url("help/workspace.html#add-a-project") in str(resumed["input"][-1])
    assert LATER in str(idle["input"][-1]) and "/help/" not in str(idle["input"][-1])
    assert site_base() not in str(idle["input"][-1])
    for body in (searched, resumed, exact, idle):
        assert body["tools"] == start["tools"]
        assert body["prompt_cache_key"] and body["prompt_cache_key"] == start["prompt_cache_key"]
        assert body["input"][:len(start["input"])] == start["input"]
        assert str(body["input"]).count("Subfloor. Role") == 1
    assert "SF_PROOF_DIR" not in str([initial, second, last])
    assert str(idle["input"]).count("$subfloor-docs · Public reference only") == 1
    print("✓ Installed Codex used topic and exact lookups across resume. Same tools, prefix and cache key. One request for ordinary follow-up", flush=True)

    helper = lead("local-helper")
    h.request(url + "/presets", {"role": "DEV", "workload": "quick", **helper})
    run = h.wait_for(h.request(url + "/runs", {
        "kind": "build", "prompt": "Keep the original subtraction.", "request_id": str(uuid.uuid4()),
        "selection": {"workload": "big", **lead("local-build"), "expected": lead("local-build")},
        "mixed_helpers": [{"workload": "quick", "expected": helper, "expected_fallback": None}],
        "reviewer": {"workload": "big", **lead("local-review")}, "repairs": 0,
    }), "blocked", timeout=50)
    build, manual, advised = calls("local-build")
    # This Build accepts questions. Mixed helpers replace native delegation.
    assert {TOOL, "consult_helper"} <= tools(build) and not tools(build) & DELEGATION
    check(manual, "build", "models#consult-other-models-during-a-build")
    child, = calls("local-helper")
    assert not tools(child) and TOOL not in str(child) and MIXED not in str(child)
    assert ADVICE in str(outputs(advised)["consult"])
    receipt, = run["mixed_helpers"]["calls"]
    assert receipt["status"] == "complete" and not run["jobs"] and not run["diff"]
    review, verdict = calls("local-review")
    assert {TOOL, "shell"} <= tools(review)
    assert not tools(review) & (CLOSED | {"exec_command", "shell_command", "write_stdin", "view_image"})
    check(verdict, "review", "admin#live-drive")
    attempt, = run["delivery"]["rounds"]
    assert attempt["check"] == "passed" and "did not inspect" in attempt["gaps"]
    print("✓ Code-mode lead used docs and one text-only helper. A guide read alone could not verify an unchanged candidate", flush=True)
