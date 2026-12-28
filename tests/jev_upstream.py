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
        self.bad_section = None
        self.overlap = None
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
                if fake.overlap and "candidates" in sent["state"]:
                    if sum("candidates" in r["state"] for r in fake.seen) > 1:
                        fake.overlap.set()
                    if not fake.overlap.wait(timeout=5):
                        fake.problems.append("candidate pages did not overlap")
                time.sleep(25 if fake.bad_section == "slow" and sent["state"].get("section") == "review history" else fake.delay)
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

    def sure(self, lasting=.96, faithful=.97, p=.96, later=.04, same=None, changes=()):
        """Score all filings alike until the next call."""
        self.says = dict(lasting=lasting, faithful=faithful, p=p, later=later, same=same, changes=set(changes))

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
            assert q["type"] == "noul" or len(q["criteria"]) >= 2, q
        state = sent["state"]
        if "rev_case" in state:
            assert state["rev_case"] and state["addition"]["might_already_do_the_job"] == ["prior.py"]
            assert set(sent["questions"]) == {"need"}
            assert set(sent["questions"]["need"]["criteria"]) == {"keep", "reuse"}
            return sent
        if set(sent["questions"]) == {"basis"}:
            assert state["decisions"] and "candidates" not in state
            return sent
        if "addition" in state:
            assert set(sent["questions"]) == {f"file_{i}" for i in range(len(state["candidates"]))}
            assert all(set(q["criteria"]) == {"reuse", "other"} for q in sent["questions"].values())
            return sent
        if "timing" in sent["questions"]:
            assert set(sent["questions"]["timing"]["criteria"]) == {"now", "later"}
            assert state["finding"]["severity"] in ("high", "medium")
            return sent
        listed = [e["id"] for e in state["decisions_on_record"]]
        assert {n for n in sent["questions"] if re.search(r"_\d+$", n)} == set(listed), listed
        assert len(listed) == len(set(listed)) <= 20, listed
        return sent

    def answer(self, sent):
        says, answers = self.says, {}
        if "rev_case" in sent["state"]:
            p = .1 if sent["state"]["addition"]["path"] == "calculator.py" else .9
            scores = {"unknown": 1} if self.bad_section == "need" else {"keep": p, "reuse": 1 - p}
            return {"answers": {"need": {"probabilities": scores}}}
        if set(sent["questions"]) == {"basis"}:
            decisions = sent["state"]["decisions"]
            if sent["state"]["addition"]["path"] == "more.py":
                scores = {f"decision_{d['number']}": 1 / len(decisions) for d in decisions}
                return {"answers": {"basis": {"probabilities": scores}}}
            first, second, tied = decisions[:3]
            scores = {f"decision_{first['number']}": .5, f"decision_{second['number']}": .3,
                      f"decision_{tied['number']}": .1, "none": .1}
            return {"answers": {"basis": {"probabilities": scores}}}
        if "addition" in sent["state"]:
            doubt = sent["state"]["addition"]["path"] in ("calculator.py", "new total.py")
            for i, file in enumerate(sent["state"]["candidates"]):
                p = .9 if doubt and file["path"] == "prior.py" else .05
                scores = {"unknown": 1} if self.bad_section == "addition" else {"reuse": p, "other": 1 - p}
                answers[f"file_{i}"] = {"probabilities": scores}
            return {"answers": answers}
        if "timing" in sent["questions"]:
            answers["timing"] = {"probabilities": {"now": .1, "later": .9}}
            if sent["state"]["section"] == self.bad_section:
                answers["timing"] = {"probabilities": {"unknown": 1}}
            if "basis" in sent["questions"]:
                option = next(k for k in sent["questions"]["basis"]["criteria"] if k != "none")
                answers["basis"] = {"probabilities": {option: 1}}
            return {"answers": answers}
        missing = {f"decision_{n}" for n in says["changes"]} - set(sent["questions"])
        if missing:
            self.problems.append(f"not asked about {missing}")
        for name, q in sent["questions"].items():
            if q["type"] == "noul":
                answers[name] = {"noul": says[name]}
                continue
            number = int(name.removeprefix("decision_"))
            options = list(q["criteria"])
            pick = "same" if number == says["same"] else "changes" if number in says["changes"] else "stands"
            assert pick in options, (pick, options)
            p = says["p"]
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
