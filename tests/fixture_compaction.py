"""Compaction in the fake harnesses, shaped like Claude Code 2.1.354 and the
codex-cli 0.178.0 app-server schema. Never calls a provider.

A turn's request steers what it reports:
  CONTEXT=<tokens>     the turn's last request read this many tokens
  WINDOW=<tokens>      the model's context window (Claude: modelUsage.contextWindow)
  AUTOCOMPACT=<tokens> the harness compacted by itself mid-turn down to this size
Files in the harness home steer a host-issued compaction:
  fixture-compact-hold    the compaction never ends (restart tests)
  fixture-compact-refuse  the harness turns it down
Every launch appends its auto-compact limit to fixture-autocompact, and every
compaction its arguments to fixture-compact-args.
"""
import json
import os
from pathlib import Path
import re
import sys
import time
import uuid


class Nowhere:
    """No test home: notes are dropped, never written to a real login's home."""
    def __truediv__(self, name):
        return self

    def exists(self):
        return False

    def open(self, mode):
        return open(os.devnull, mode)

    def write_text(self, text):
        pass


def claude_home():
    home = os.environ.get("CLAUDE_CONFIG_DIR")
    return Path(home) if home else Nowhere()


def marker(request, name):
    found = re.search(rf"\b{name}=(\d+)", request)
    return int(found.group(1)) if found else None


def note(home, name, value):
    with (home / name).open("a") as file:
        file.write(value + "\n")


def launched(args, prompt):
    """Which limit this turn's launch carried."""
    limit = args[args.index("--autocompact") + 1] if "--autocompact" in args else "none"
    if "Current operator request:\n" in prompt:
        note(claude_home(), "fixture-autocompact", limit)


def claude_turn(request, emit, session):
    """Per-request usage on the turn's assistant message, a compaction the
    harness made itself, and the window in the final modelUsage."""
    tokens, window, after = (marker(request, n) for n in ("CONTEXT", "WINDOW", "AUTOCOMPACT"))
    usage, model = {}, {}
    if tokens:
        cached, written = tokens * 9 // 10, tokens // 20
        emit("assistant", message={"model": "claude-fixture", "role": "assistant",
             "content": [{"type": "text", "text": "Reading the checkout."}],
             "usage": {"input_tokens": tokens - cached - written, "cache_read_input_tokens": cached,
                       "cache_creation_input_tokens": written, "output_tokens": 40}})
        usage["cache_creation_input_tokens"] = written
        (claude_home() / f"fixture-context-{session}").write_text(str(after or tokens))
    if after:
        emit("system", subtype="compact_boundary",
             compact_metadata={"trigger": "auto", "pre_tokens": tokens, "post_tokens": after})
    if window:
        model["contextWindow"] = window
    return usage, model


def claude(args):
    """A resumed `--print /compact`."""
    home = claude_home()
    # Claude Code appends piped stdin to the prompt: it must be empty.
    note(home, "fixture-compact-args", json.dumps({"args": args, "stdin": sys.stdin.read()}))
    # Slash commands closed: Claude Code 2.1.354 answers without compacting.
    session = str(uuid.UUID(args[args.index("--resume") + 1]))

    def emit(kind, **fields):
        print(json.dumps({"type": kind, "session_id": session, **fields}), flush=True)

    emit("system", subtype="init", tools=[], mcp_servers=[], slash_commands=["compact"])
    if "--disable-slash-commands" in args:
        emit("assistant", message={"model": "<synthetic>", "role": "assistant", "content": [
            {"type": "text", "text": "/compact isn't available in this environment."}]})
        emit("result", subtype="success", is_error=False, num_turns=0, result="", local_command=None,
             usage={"input_tokens": 0}, modelUsage={})
        return
    if (home / "fixture-compact-hold").exists():
        time.sleep(600)
    emit("system", subtype="status", status="compacting")
    if (home / "fixture-compact-refuse").exists():
        emit("system", subtype="status", status=None, compact_result="failed",
             compact_error="Not enough messages to compact.")
        emit("assistant", message={"model": "<synthetic>", "role": "assistant", "content": [
            {"type": "text", "text": "Not enough messages to compact."}]})
        emit("result", subtype="success", is_error=False, num_turns=0, local_command="compact",
             result="Not enough messages to compact.", usage={"input_tokens": 0}, modelUsage={})
        return
    context = home / f"fixture-context-{session}"
    before = int(context.read_text()) if context.exists() else 4317
    after = 12000
    context.write_text(str(after))
    emit("system", subtype="status", status=None, compact_result="success")
    emit("system", subtype="init", tools=[], mcp_servers=[])
    emit("system", subtype="compact_boundary", compact_metadata={
        "trigger": "manual", "pre_tokens": before, "post_tokens": after,
        "cumulative_dropped_tokens": before - after, "duration_ms": 900})
    emit("user", message={"role": "user", "content": "This session is being continued. Summary: fixture."},
         isReplay=True)
    window = {"contextWindow": 1000000} if (home / "fixture-window").exists() else {}
    emit("result", subtype="success", is_error=False, num_turns=0, result="", local_command="compact",
         usage={"input_tokens": 0, "output_tokens": 0},
         modelUsage={"claude-fixture": {"inputTokens": 3751, "outputTokens": 1743,
                                        "cacheReadInputTokens": 9638, "cacheCreationInputTokens": 7061,
                                        **window}})


def codex_home():
    home = os.environ.get("CODEX_HOME")
    return Path(home) if home else Nowhere()


def start_failure(home, session):
    fault = home / "resume-fault"
    if fault.exists():
        note(home, "resume-attempts", session)
        return fault.read_text()


def codex_launched(params):
    assert "model_context_window" not in params.get("config", {})
    note(codex_home(), "fixture-autocompact",
         str(params.get("config", {}).get("model_auto_compact_token_limit", "none")))


def codex_turn(request, emit, session):
    tokens, window, after = (marker(request, n) for n in ("CONTEXT", "WINDOW", "AUTOCOMPACT"))
    if tokens:
        emit("thread/tokenUsage/updated", tokenUsage={
            "total": {"totalTokens": tokens + 40},
            "last": {"inputTokens": tokens, "cachedInputTokens": tokens * 9 // 10, "cacheWriteInputTokens": 0,
                     "outputTokens": 40, "reasoningOutputTokens": 0, "totalTokens": tokens + 40},
            "modelContextWindow": window or 272000})
        (codex_home() / f"fixture-context-{session}").write_text(str(after or tokens))
    if after:
        emit("item/started", item={"type": "contextCompaction", "id": "auto"})
        emit("thread/tokenUsage/updated", tokenUsage={
            "total": {"totalTokens": tokens + after}, "modelContextWindow": window or 272000,
            "last": {"inputTokens": 0, "cachedInputTokens": 0, "outputTokens": 0, "totalTokens": after}})
        emit("item/completed", item={"type": "contextCompaction", "id": "auto"})


def codex(frame, params, session):
    """A read-only thread/resume followed by thread/compact/start."""
    home = codex_home()
    note(home, "fixture-compact-args", json.dumps({"argv": sys.argv[1:], "params": params}))
    assert params["sandbox"] == "read-only" and params["excludeTurns"] and "dynamicTools" not in params

    def send(data):
        print(json.dumps(data), flush=True)

    send({"id": frame["id"], "result": {"thread": {"id": session}, "approvalPolicy": "never"}})
    start = json.loads(sys.stdin.readline())
    assert start["method"] == "thread/compact/start" and start["params"] == {"threadId": session}, start
    if (home / "fixture-compact-refuse").exists():
        send({"id": start["id"], "error": {"code": -32600, "message": "Nothing to compact yet."}})
        return
    send({"id": start["id"], "result": {}})
    if (home / "fixture-compact-hold").exists():
        time.sleep(600)
    turn = str(uuid.uuid4())

    def emit(method, **fields):
        send({"method": method, "params": {"threadId": session, "turnId": turn, **fields}})

    context = home / f"fixture-context-{session}"
    before = int(context.read_text()) if context.exists() else 50000
    after = 31000
    context.write_text(str(after))
    emit("turn/started", turn={"id": turn, "status": "inProgress"})
    emit("item/started", item={"type": "contextCompaction", "id": "c1"})
    emit("thread/tokenUsage/updated", tokenUsage={
        "total": {"totalTokens": before + 900}, "modelContextWindow": 272000,
        "last": {"inputTokens": 0, "cachedInputTokens": 0, "cacheWriteInputTokens": 0, "outputTokens": 0,
                 "reasoningOutputTokens": 0, "totalTokens": after}})
    emit("item/completed", item={"type": "contextCompaction", "id": "c1"})
    emit("turn/completed", turn={"id": turn, "status": "completed"})
