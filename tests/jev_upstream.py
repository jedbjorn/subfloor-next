"""A loopback stand-in for TypeSafe's Jev API (POST /v1/systemone). It checks
the shape the real one documents and answers with the probabilities the test
sets. The real API is never called."""
import json
import re
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Jev:
    def __init__(self, key):
        self.key, self.seen, self.problems = key, [], []
        self.status, self.delay, self.failures = 200, 0, 0
        self.sure()
        fake = self

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                body = self.rfile.read(int(self.headers["content-length"]))
                try:
                    sent = fake.checked(self, body)
                except Exception as e:
                    fake.problems.append(repr(e))
                    return self.reply(422, {"error": "invalid"})
                fake.seen.append({"at": time.monotonic(), "text": body.decode(), **sent})
                time.sleep(fake.delay)
                status = fake.status
                if fake.failures:
                    fake.failures -= 1
                    status = 529
                self.reply(status, fake.answer(sent) if status == 200 else {"error": "fake"})

            def reply(self, status, data):
                body = json.dumps(data).encode()
                try:
                    self.send_response(status)
                    self.send_header("content-type", "application/json")
                    self.send_header("content-length", str(len(body)))
                    self.end_headers()
                    self.wfile.write(body)
                except OSError:
                    pass  # The host stopped waiting.

            def log_message(self, *args):
                pass

        self.server = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.origin = f"http://127.0.0.1:{self.server.server_port}"
        threading.Thread(target=self.server.serve_forever, daemon=True).start()

    def sure(self, lasting=.96, faithful=.97, relation="new", p=.96, stream="none", repeat="none"):
        """What the next answers say."""
        self.says = dict(lasting=lasting, faithful=faithful, relation=relation, p=p, stream=stream, repeat=repeat)

    def checked(self, handler, body):
        assert handler.path == "/v1/systemone", handler.path
        assert handler.headers["authorization"] == "Bearer " + self.key, "key"
        assert handler.headers["content-type"] == "application/json"
        sent = json.loads(body)
        assert set(sent) == {"model", "state", "questions"} and sent["model"] == "jev-1.16.0", list(sent)
        assert len(body) <= 48 * 1024, len(body)
        for name, q in sent["questions"].items():
            assert q["type"] in ("noul", "choice") and q["instructions"], name
            assert set(q) <= {"type", "instructions", "criteria"}, q
            assert q["type"] == "noul" or len(q["criteria"]) >= 2 or name in ("relation", "stream"), q
        return sent

    def answer(self, sent):
        says, answers = self.says, {}
        for name, q in sent["questions"].items():
            if q["type"] == "noul":
                answers[name] = {"noul": says[name]}
                continue
            pick, options = says[name], list(q["criteria"])
            assert pick in options, (pick, options)
            p = says["p"] if name == "relation" else .9
            rest = (1 - p) / max(1, len(options) - 1)
            probabilities = {o: p if o == pick else rest for o in options}
            answers[name] = {"choice": pick, "confidence": p, "probabilities": probabilities}
        return {"answers": answers, "usage": {"input_tokens": 900}}

    def numbers(self):
        """The decisions the last request listed."""
        return [int(re.sub(r"\D", "", d["id"])) for d in self.seen[-1]["state"]["decisions_on_record"]]

    def close(self):
        self.server.shutdown()
        self.server.server_close()
