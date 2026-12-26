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
                # Before the pause: what it says may be set anew meanwhile.
                answer, status = fake.answer(sent), fake.status
                time.sleep(fake.delay)
                if fake.failures:
                    fake.failures -= 1
                    status = 529
                self.reply(status, answer if status == 200 else {"error": "fake"})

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

    def sure(self, lasting=.96, faithful=.97, p=.96, later=.04, stream="none", repeat="none", same=None, replaces=(),
             features=(), refines=(), exception=(), conflicts=()):
        """What the next answers say. Name decisions and features by number."""
        self.cases = {}
        relations = {n: relation for relation, numbers in (("replaces", replaces), ("refines", refines),
                                                           ("exception", exception), ("conflicts", conflicts))
                     for n in numbers}
        self.says = dict(lasting=lasting, faithful=faithful, p=p, later=later, stream=stream, repeat=repeat, same=same,
                         relations=relations, features=set(features))

    def case(self, title, **says):
        """What the answer says about the decision with this title, when one turn submits several."""
        usual, cases = self.says, self.cases
        self.sure(**says)
        self.says, self.cases = usual, {**cases, title: self.says}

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
            assert q["type"] == "noul" or len(q["criteria"]) >= 2 or name == "stream", q
        state = sent["state"]
        listed = [e["id"] for e in state["decisions_on_record"] + state["features"]]
        assert {n for n in sent["questions"] if re.search(r"_\d+$", n)} == set(listed), listed
        assert len(listed) == len(set(listed)) and len(state["features"]) <= 12, listed
        return sent

    def answer(self, sent):
        says, answers = self.cases.get(sent["state"]["submission"]["decision"].split("\n")[0], self.says), {}
        missing = {f"decision_{n}" for n in says["relations"]} | {f"feature_{n}" for n in says["features"]}
        missing -= set(sent["questions"])
        if missing:
            self.problems.append(f"not asked about {missing}")
        for name, q in sent["questions"].items():
            kind, _, number = name.partition("_")
            if q["type"] == "noul":
                answers[name] = {"noul": says[name] if not number else .93 if int(number) in says["features"] else .03}
                continue
            options = list(q["criteria"])
            if kind == "decision":
                pick = "same" if int(number) == says["same"] else says["relations"].get(int(number), "stands")
            else:
                pick = says[name]
            assert pick in options, (pick, options)
            p = says["p"] if kind == "decision" else .9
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
