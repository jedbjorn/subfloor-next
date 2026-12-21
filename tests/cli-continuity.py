#!/usr/bin/env python3
"""Run with python3 tests/cli-continuity.py to check the native Ask resume protocol.

Linux only. Requires unprivileged user/network namespaces, iproute2 and Git.
No existing logins, repository contents or provider session files are used.
The fake Responses server observes prefix reuse. Only a real provider can
report a cache hit.
"""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
from threading import Thread
import uuid


BOOT = "Subfloor boot marker 69182."
FIRST = "Current operator request:\nRemember the sample number."
NEXT = "\nCurrent operator request:\nRepeat the sample number."
REPLY = "Sample number 57."


class Responses(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        if self.path != "/v1/responses" or "Authorization" in self.headers:
            self.send_error(400)
            return
        body = self.rfile.read(int(self.headers["Content-Length"]))
        self.server.requests.append(json.loads(body))
        n = len(self.server.requests)
        answer = REPLY if n == 1 else "Repeated."
        item = {"type": "message", "id": f"msg_{n}", "role": "assistant", "status": "completed",
                "phase": "final_answer", "content": [{"type": "output_text", "text": answer}]}
        events = [
            {"type": "response.created", "response": {"id": f"resp_{n}"}},
            {"type": "response.output_item.done", "output_index": 0, "item": item},
            {"type": "response.completed", "response": {"id": f"resp_{n}", "status": "completed", "output": [item],
                "usage":{"input_tokens":111,"output_tokens":17,"total_tokens":128,
                         "input_tokens_details":{"cached_tokens":7},"output_tokens_details":{"reasoning_tokens":3}}}},
        ]
        data = "".join(f'event: {e["type"]}\ndata: {json.dumps(e)}\n\n' for e in events).encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def exercise(root, server, cli):
    cwd = root / "repo"
    cwd.mkdir()
    home = root / "home"
    home.mkdir(mode=0o700)
    env = {"HOME": str(home), "CODEX_HOME": str(home / ".codex"), "PATH": "/usr/local/bin:/usr/bin:/bin",
           "LANG": "C.UTF-8", "NO_COLOR": "1"}
    Path(env["CODEX_HOME"]).mkdir(mode=0o700)
    subprocess.run(["git", "init", "-q"], env=env, cwd=cwd, check=True)
    provider = f"http://127.0.0.1:{server.server_port}/v1"
    settings = [
        'model_provider="local_test"', 'model_providers.local_test.name="Local test"',
        f'model_providers.local_test.base_url="{provider}"', 'model_providers.local_test.wire_api="responses"',
        'model_providers.local_test.requires_openai_auth=false',
        'model_providers.local_test.request_max_retries=0', 'model_providers.local_test.stream_max_retries=0',
        'approval_policy="never"', 'allow_login_shell=false', 'sandbox_workspace_write.network_access=false',
        'sandbox_workspace_write.exclude_slash_tmp=true', 'sandbox_workspace_write.exclude_tmpdir_env_var=false',
        'web_search="disabled"', 'features.shell_snapshot=false', 'features.hooks=false', 'features.apps=false',
        'features.plugins=false', 'agents.max_threads=5', 'agents.max_depth=1',
    ]

    def turn(text, session=None):
        args = [cli, "exec", "--json", "--ignore-user-config", "--ignore-rules", "--sandbox", "read-only",
                "--cd", str(cwd)]
        for setting in settings:
            args += ["-c", setting]
        args += ["--enable", "multi_agent_v2", "--model=local-test"]
        if session:
            args += ["resume", session]
        with tempfile.TemporaryDirectory(dir=root) as runtime, tempfile.TemporaryDirectory(dir=root) as scratch:
            run = subprocess.run([*args, "-"], text=True, input=text, capture_output=True, timeout=30, cwd=cwd,
                                 env={**env, "XDG_RUNTIME_DIR": runtime, "TMPDIR": scratch})
        events = [json.loads(line) for line in run.stdout.splitlines()]
        if run.returncode or not any(e["type"] == "turn.completed" for e in events):
            raise AssertionError((run.returncode, run.stderr[-1200:], run.stdout[-1200:]))
        return next(e["thread_id"] for e in events if e["type"] == "thread.started")

    first_id = turn(BOOT + "\n" + FIRST)
    assert uuid.UUID(first_id).int
    resumed_id = turn(NEXT, first_id)
    assert resumed_id == first_id, "Codex started a new thread on resume"
    first, second = server.requests
    assert first["prompt_cache_key"] and first["prompt_cache_key"] == second["prompt_cache_key"]
    assert first["tools"] == second["tools"], "Tool definitions changed on resume"
    prefix = first["input"]
    assert prefix[-1]["content"][0]["text"] == BOOT + "\n" + FIRST
    assert second["input"][:len(prefix)] == prefix, "Startup prefix changed on resume"
    assert json.dumps(second["input"]).count(BOOT) == 1, "Duplicate boot instructions"
    answer, new_request = second["input"][len(prefix):]
    assert answer["role"] == "assistant" and answer["content"][0]["text"] == REPLY
    assert new_request["role"] == "user" and new_request["content"][0]["text"].strip() == NEXT.strip()
    print("✓ Codex resumed the same thread with an identical input prefix, tools and cache key")


if __name__ == "__main__":
    if len(sys.argv) == 1:
        cli = shutil.which(os.environ.get("SF_CODEX", "codex"))
        if not cli:
            sys.exit("Install Codex or set SF_CODEX")
        os.execvp("unshare", ["unshare", "--user", "--map-root-user", "--net", "--",
                               sys.executable, "-I", __file__, str(Path(cli).absolute())])
    if socket.if_nameindex() != [(1, "lo")]:
        sys.exit("Expected a loopback-only test network")
    subprocess.run(["ip", "link", "set", "lo", "up"], check=True)
    with tempfile.TemporaryDirectory(dir="/tmp") as directory, ThreadingHTTPServer(("127.0.0.1", 0), Responses) as server:
        server.requests = []
        Thread(target=server.serve_forever, daemon=True).start()
        try:
            exercise(Path(directory), server, sys.argv[1])
        finally:
            server.shutdown()
