"""Installed OpenCode acceptance. Run through integration.py --native-opencode.

All account data, provider traffic, project and Postgres state are disposable.
The outer Bubblewrap namespace has only loopback, including for child runners.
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
import threading
import time

ROOT = Path(__file__).resolve().parents[1]
MODEL = "office-8107"
KEY = "disposable-local-key"  # Rule::Token: 8+ printable characters
FIRST = "Investigate the arithmetic in order 403."
CORRECT = "Focus on the sum for order 403."
AGAIN = "Use integer units for order 403."
NEXT = "Which operation does the function use?"
BUILD = "Fix addition in the order calculator."
CALLS = []
STARTED = threading.Event()
REDIRECTED = threading.Event()
RELEASE = threading.Event()


def check(*, questions=False):
    if not __debug__:
        sys.exit("Run the installed checks with Python assertions enabled")
    cli = shutil.which(os.environ.get("SF_OPENCODE", "opencode"))
    if not cli:
        sys.exit("Install OpenCode or set SF_OPENCODE")
    host = ROOT / ("bin" if (ROOT / "bin/subfloord").is_file() else "target/debug")
    with tempfile.TemporaryDirectory() as tmp:
        passwd = Path(tmp) / "passwd"
        passwd.write_text(f"fixture:x:{os.getuid()}:{os.getgid()}:Tests:/home/fixture:/bin/sh\n")
        args = ["bwrap", "--unshare-all", "--die-with-parent", "--new-session", "--clearenv",
                "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--tmpfs", "/run",
                "--dir", "/home/fixture", "--setenv", "HOME", "/home/fixture",
                "--setenv", "PATH", "/usr/bin:/bin", "--setenv", "LANG", "C.UTF-8",
                "--ro-bind", passwd, "/etc/passwd", "--ro-bind", Path(cli).resolve(), "/h/opencode",
                "--ro-bind", host/"subfloord", "/app/bin/subfloord"]
        for path in ["/usr", "/bin", "/lib", "/lib64"]:
            args.extend(["--ro-bind-try", path, path])
        files = ["scripts/env", "scripts/subfloor", "tests/native_opencode.py",
                 "tests/integration.py", "tests/context_integrity.py"]
        if questions:
            files += ["tests/native_oc_questions.py", "tests/fixture-codex", "tests/fixture_delivery.py"]
        for path in files:
            args.extend(["--ro-bind", ROOT/path, "/app/"+path])
        script = "tests/native_oc_questions.py" if questions else "tests/native_opencode.py"
        args.extend(["--chdir", "/app", "--", "python3", "-B", script, "--inside"])
        subprocess.run(args, check=True, timeout=100)


class Provider(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def scenario(self, messages):
        history = str(messages)
        if FIRST in history and AGAIN not in history:
            (REDIRECTED if CORRECT in history else STARTED).set()
            RELEASE.wait(8)
        answer = "Use addition."
        if BUILD in history:
            tools = [
                ("read", {"path": "/workspace/calculator.py"}),
                ("write", {"path": "/home/agent/.config/opencode/opencode.json", "content": "blocked"}),
                ("write", {"path": "/h/opencode", "content": "blocked"}),
                ("write", {"path": "/data/auth.json", "content": "blocked"}),
                ("write", {"path": "/workspace/opencode.json", "content": "blocked"}),
                ("edit", {"path": "/workspace/calculator.py", "oldString": "a - b", "newString": "a + b"}),
            ]
        elif NEXT in history:
            tools = [
                ("read", {"path": "/workspace/script"}),
                ("read", {"path": "/home/agent/.config/opencode/opencode.json"}),
                ("read", {"path": "/workspace/.git/config"}),
                ("edit", {"path": "/workspace/calculator.py", "oldString": "a - b", "newString": "a * b"}),
            ]
            answer = "It subtracts.\n\nQuestion for you: Should I fix this?"
        else:
            tools = []
        return tools, answer

    def do_POST(self):
        data = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        messages = data["messages"]
        CALLS.append(data)
        assert self.path == "/v1/chat/completions" and self.headers.get("authorization") == "Bearer "+KEY
        assert data["model"] == MODEL and data["stream"] is True and KEY not in str(data)
        tools, answer = self.scenario(messages)
        out = []
        reason = "stop"
        index = sum(m["role"] == "tool" for m in messages)
        if index < len(tools):
            name, args = tools[index]
            delta = {"role": "assistant", "content": "I am inspecting the project.",
                     "tool_calls": [{"index": 0, "id": f"call_{index}", "type": "function",
                                     "function": {"name": name, "arguments": json.dumps(args)}}]}
            reason = "tool_calls"
        else:
            delta = {"role": "assistant", "content": answer}
        for payload, stop in [(delta, None), ({}, reason)]:
            chunk = {"id": "test", "object": "chat.completion.chunk", "created": int(time.time()),
                     "model": MODEL, "choices": [{"index": 0, "delta": payload, "finish_reason": stop}]}
            if stop:
                chunk["usage"] = {"prompt_tokens": 125, "completion_tokens": 9, "total_tokens": 134}
            out.append("data: "+json.dumps(chunk)+"\n\n")
        body = ("".join(out)+"data: [DONE]\n\n").encode()
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Content-Length", str(len(body)))
        try:
            self.end_headers()
            self.wfile.write(body)
        except (BrokenPipeError, ConnectionResetError):
            pass


def exercise(h, repo):
    project = h.request("projects", {"name":"Order totals", "path": str(repo), "verify": h.CHECK})
    def turn(kind, prompt, **more):
        selection = {"provider": "opencode", "model": "demo/"+MODEL, "workload": "question" if kind=="ask" else "quick"}
        return h.request("projects/"+project["id"]+"/runs", {"kind":kind, "prompt":prompt, "selection":selection, **more})
    for invalid in [".opencode", "OpenCode.jsonc", "opencode.json"]:
        (repo/invalid).write_text("{}")
        denied = h.wait_for(turn("ask", FIRST), "failed")
        assert "OpenCode settings" in denied["progress"] and not CALLS
        (repo/invalid).unlink()
    link = repo/"link"
    link.symlink_to("/home/agent/.config/opencode/opencode.json")
    denied = h.wait_for(turn("ask", FIRST), "failed")
    assert "relative links" in denied["progress"] and not CALLS
    link.unlink()
    initial = turn("ask", FIRST)
    h.await_input(initial, lambda row: row["input_open"] and STARTED.is_set())
    update = h.update(CORRECT)
    h.request("runs/"+initial["id"]+"/steer", update)
    h.request("runs/"+initial["id"]+"/steer", update)
    h.await_input(initial, lambda row: row["input_open"] and REDIRECTED.is_set())
    h.request("runs/"+initial["id"]+"/steer", h.update(AGAIN))
    first = h.wait_for(initial,"complete")
    RELEASE.set()
    assert [(i["body"], i["status"]) for i in first["inputs"]] == [(CORRECT,"accepted"),(AGAIN,"accepted")]
    assert first["answer"] == "Use addition." and len(CALLS) == 3, first
    cid = initial["conversation_id"]
    h.stop()
    h.launch()
    second = h.wait_for(turn("ask", NEXT, conversation_id=cid), "blocked")
    assert second["context_stats"]["resumed"] and second["question"] == "Should I fix this?",second
    assert second["answer"].startswith("It subtracts.")
    assert h.sql(f"select count(distinct session_id) from runs where conversation_id='{cid}'")=="1"
    assert len(CALLS)==8 and all(str(CALLS[3]["messages"]).count(s)==1 for s in (FIRST,CORRECT,AGAIN,NEXT,"Subfloor. Role"))
    assert set(t["function"]["name"] for t in CALLS[3]["tools"]) == {"read","glob","grep","question"}
    reads=[m["content"] for m in CALLS[-1]["messages"] if m["role"]=="tool"]
    assert "a - b" in reads[0] and "permission.rejected" in reads[1] and "error" in reads[2] and "error" in reads[3],reads
    build = h.wait_for(turn("build", BUILD),"verified")
    assert "+    return a + b" in build["diff"] and "return a - b" in (repo/"calculator.py").read_text()
    assert len(CALLS)==15 and build["answer"]=="Use addition."
    usage = h.request("models")["recent"][0]["usage"]
    assert usage["model"]=="demo/"+MODEL and usage["input_tokens"]==875 and usage["output_tokens"]==63,usage
    assert KEY not in str(h.request("models")) and KEY not in str(h.request("state"))
    tools = {t["function"]["name"] for t in CALLS[-1]["tools"]}
    assert tools - {"opencode_worktree_remove"} == {"read","glob","grep","write","edit","question"},tools
    writes=[m["content"] for m in CALLS[-1]["messages"] if m["role"]=="tool"]
    assert all("permission.rejected" in w for w in writes[1:5]), writes
    assert not list((h.state/"runner-scratch").iterdir())
    print("✓ Installed OpenCode accepted two corrections once each, resumed after restart, asked a question, confined file tools and verified a private Build")


def inside(provider=Provider, run_checks=exercise):
    if not __debug__ or Path.cwd()!=Path("/app") or os.environ["HOME"]!="/home/fixture" or socket.if_nameindex()!=[(1,"lo")]:
        sys.exit("Expected an isolated disposable test environment")
    import integration as h
    with ThreadingHTTPServer(("127.0.0.1",0), provider) as server:
        threading.Thread(target=server.serve_forever,daemon=True).start()
        h.state = Path("/tmp/state")
        h.state.mkdir(mode=0o700)
        repo = Path("/tmp/orders")
        repo.mkdir()
        (repo/".test-repository").write_text("Subfloor integration test")
        (repo/"calculator.py").write_text("def add(a, b):\n    return a - b\n")
        (repo/"script").symlink_to("calculator.py")
        subprocess.run(["git","init","-q"], cwd=repo, check=True)
        subprocess.run(["git","add","."], cwd=repo, check=True)
        subprocess.run(["git","-c","user.name=Test","-c","user.email=test@example.test",
                        "commit","-qm","fixture"],cwd=repo,check=True)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0))
            h.port = sock.getsockname()[1]
        h.env = dict(os.environ, SF_STATE=str(h.state), SF_PORT=str(h.port), SF_OPENCODE="/h/opencode",
                     SF_TIMEOUT="25", OPENAI_API_KEY="ignored-test-key")
        if provider is not Provider:
            home = Path("/tmp/fixture-codex-home")
            home.mkdir(mode=0o700)
            h.env.update(SF_CODEX="/app/tests/fixture-codex", CODEX_HOME=str(home))
        h.daemon = None
        try:
            h.launch()
            # The key lives only in the vault; OpenCode gets a run token.
            h.request("vault/entries", {"name": "Demo", "kind": "openai-compatible", "alias": "demo",
                                        "base_url": f"http://127.0.0.1:{server.server_port}/v1",
                                        "models": [MODEL], "value": KEY})
            run_checks(h,repo)
        finally:
            RELEASE.set()
            h.stop()
            subprocess.run(["scripts/subfloor","stop"],env=h.env,check=True)
            server.shutdown()


if __name__=="__main__":
    if "--inside" in sys.argv:
        inside()
    else:
        check()
