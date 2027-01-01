"""Fake provider for the vault Test probe, on 127.0.0.1 only. Answers by the
presented key: `ok` keys get 200, `rejected` keys 401 (422 on Brave's search
path, as Brave does), anything else 500.
Every body carries PROVIDER_TEXT, which must never reach Subfloor's output."""
import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

PROVIDER_TEXT = "provider-text-must-not-leak"


class Upstream:
    def __init__(self, ok=(), rejected=()):
        self.ok, self.rejected, self.seen = set(ok), set(rejected), []
        fake = self

        class Handler(BaseHTTPRequestHandler):
            def do_GET(self):
                key = (self.headers.get("x-api-key") or self.headers.get("x-subscription-token")
                       or (self.headers.get("authorization") or "").removeprefix("Bearer "))
                fake.seen.append({"path": self.path, "headers": {k.lower(): v for k, v in self.headers.items()}})
                refused = 422 if self.path.startswith("/res/v1/") else 401
                status = 200 if key in fake.ok else refused if key in fake.rejected else 500
                body = json.dumps({"message": PROVIDER_TEXT, "key": key}).encode()
                self.send_response(status)
                self.send_header("content-type", "application/json")
                self.send_header("content-length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            do_POST = do_GET

            def log_message(self, *args):
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.origin = f"http://127.0.0.1:{self.server.server_port}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def close(self):
        self.server.shutdown()
        self.server.server_close()


HELD = []


def closed_origin():
    """A loopback origin nothing listens on. The port stays taken, or another suite's server gets it."""
    import socket
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    HELD.append(s)
    return f"http://127.0.0.1:{s.getsockname()[1]}"


def route(env, origin, closed=()):
    """Point every built-in upstream at `origin` (kinds in `closed` at a dead
    port) for the daemon, so no probe ever leaves loopback."""
    dead = closed_origin()
    for kind in ("openai", "anthropic", "deepseek", "ollama-cloud", "github", "cloudflare", "brave", "tavily", "typesafe"):
        var = "SF_VAULT_UPSTREAM_" + kind.upper().replace("-", "_")
        env[var] = dead if kind in closed else origin
