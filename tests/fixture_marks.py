"""The stand-ins mark what they decide with the real `sc` command, as an agent
does. Their cases say it as one JSON object or as marked lines; this runs the
commands for it and leaves only words for the message.

`run(words, text)` is how `sc` runs in this harness; `through` sets the tool
for a turn without a shell. After `judge`, `unmarked` says whether the host
asks once more in the same session, and `draft` is what was marked."""
import json
import re
import shlex
import subprocess
from pathlib import Path

ASKED = "The app reads nothing in your message: only the command counts."
unmarked = False
draft = None


def recall(home, session, prompt):
    """What an agent knows in a conversation that goes on: this message, then
    the earlier ones. The app says each thing once."""
    memory = Path(home) / "memory"
    memory.mkdir(exist_ok=True)
    kept = memory / session
    earlier = kept.read_text() if kept.exists() else ""
    kept.write_text(prompt + "\n" + earlier)
    if not prompt.startswith("Subfloor. Role DEV. One authorized repair."):
        return prompt
    # It repairs the whole, no longer the unit it built.
    return prompt + "\n" + re.sub(r"\nAssigned unit: .*", "", earlier)


def _shell(words, text):
    done = subprocess.run(["sc", *words], input=text, capture_output=True, text=True, timeout=100)
    return done.returncode == 0, (done.stdout or done.stderr).strip()


run = _shell
tool_call = None


def in_shell(shell):
    """OpenCode's own shell is the only one with the command."""
    global run

    def there(words, text):
        done = subprocess.run([shell, "-c", shlex.join(["sc", *words])], input=text,
                              capture_output=True, text=True, timeout=100)
        return done.returncode == 0, (done.stdout or done.stderr).strip()
    run = there


def through(call):
    """The tool `sc`, on a Dependabot PR."""
    global run, tool_call
    tool_call = call
    run = lambda words, text: call("sc", {"words": [text if w == "-" else w for w in words]})


def sc(*words, text=None):
    ok, said = run([str(w) for w in words], text)
    assert ok, (words, said)
    return said


def publish(folder):
    """Give the person every file in it. Returns what the app did not take, in its words."""
    refused = []
    for path in sorted(Path(folder).iterdir()):
        ok, said = run(["output", "publish", str(path)], None)
        assert (said.startswith(("Published " if ok else "") + path.name)
                or (ok and said == f"{path.name} is published already, unchanged.")), said
        if not ok:
            refused.append(said)
    return refused


def judge(reply):
    """Mark what a PLN or REV case decided. Returns its words for people."""
    global unmarked, draft
    try:
        found = json.loads(reply)
    except ValueError:
        found = None
    unmarked = True
    if not isinstance(found, dict):
        return reply
    refused = []

    def mark(*words, text=None):
        ok, said = run([str(w) for w in words], text)
        if not ok:
            refused.append(said)
        for number in re.findall(r"^Finding #(\d+) saved", said):
            item["id"] = int(number)
        return ok

    def liberties(found):
        for item in found["items"]:
            mark("liberties", "confirmed" if item["mark"] == "confirmed" else "missing", item["id"], item["note"])
        for item in found["undeclared"]:
            mark("liberties", "undeclared", item["what"], "--where", item["where"], "--why", item["why"])

    if "verdict" in found:
        draft = found
        if found.get("hasty"):
            # It approves before it looked at what else is to be marked.
            assert not mark("review", "approve"), "approved with open liberties"
        if "liberties" in found:
            liberties(found["liberties"])
        for c in found.get("tried", []):
            mark("check", c["result"], c["criterion"], c["note"], *(["--settled"] if c.get("settled") else []))
        for item in found.get("findings") or []:
            mark("review", "finding", item["severity"], item["title"], item["body"],
                 *(["--again", item["id"]] if item.get("id") else []), *(["--settled"] if item.get("settled") else []),
                 *[w for path in item.get("paths") or [] for w in ("--path", path)])
        verdict = found["verdict"]
        if verdict == "approved":
            options = ["--live-check"] if found.get("live_check") else []
            if "left" in found:
                options += ["--left", found["left"]] if found["left"] else ["--built"]
            if found.get("unrelated"):
                options += ["--unrelated", found["unrelated"]["title"], "--why", found["unrelated"]["why"]]
            done = mark("review", "approve", *options)
        elif verdict == "changes_requested":
            done = mark("review", "changes")
        else:
            done = mark("review", verdict, found["gaps"])
        words = found["evidence"]
    elif "feasible" in found:
        if found["spec"]:
            mark("plan", "spec", "-", text=found["spec"])
        if found.get("criteria"):
            mark("plan", "criteria", "-", text=found["criteria"])
        for unit in found.get("units", []):
            mark("plan", "unit", unit["title"], unit["task"],
                 *(["--verify", unit["verify"]] if unit.get("verify") else []),
                 *(["--after", ",".join(map(str, unit["requires"]))] if unit.get("requires") else []),
                 *(["--report"] if unit.get("kind") == "report" else []))
        if found.get("estimate_minutes"):
            mark("plan", "estimate", *found["estimate_minutes"])
        done = mark("plan", "ready" if found["feasible"] else "blocked", found["reason"])
        if not done:
            done = mark("plan", "blocked", refused[-1])
        words = found["reason"]
    elif "changes" in found:
        done = mark("spec", "correct", found["changes"], "-", text=found["spec"]) if found["spec"] else \
            mark("spec", "ask", found["changes"])
        words = found["changes"]
    elif "docs" in found:
        parts = [mark("conclude", "summary", found["summary"]),
                 bool(found["docs"]) and mark("conclude", "guide", "-", text=found["docs"])]
        if "left" in found:
            parts.append(mark("conclude", "left", found["left"]) if found["left"] else mark("conclude", "built"))
        for item in found.get("flags", []):
            where = next(k for k in ("closed", "feature", "stream") if k in item)
            mark("conclude", "flag", item["number"], "--" + where, item[where])
        done, words = all(parts), "The conclusion is marked."
    else:
        # DEV's assessment of a Dependabot PR is only words.
        done, words = True, found["summary"]
    unmarked = not done
    return words + "".join(" Refused: " + r for r in refused)


LIBERTIES = re.compile(r"\n*```liberties\n(.*?)\n```", re.S)


def work(answer):
    """Mark what a DEV case says beside its report, and leave that out."""
    for block in LIBERTIES.findall(answer):
        for item in json.loads(block):
            sc("liberty", "took", item["what"], *[w for k in ("where", "why", "decision", "variance") if item.get(k)
                                                 for w in ("--" + k, item[k])])
    answer = LIBERTIES.sub("", answer)
    kept = []
    for line in answer.split("\n"):
        if line.startswith("Question for you: "):
            sc("work", "stop", line.split(": ", 1)[1])
        elif line.startswith("Checked: "):
            sc("work", "tested", line.split(": ", 1)[1])
        elif line.startswith("Added: "):
            sc("work", "added", *re.split(" [—-] ", line.split(": ", 1)[1], maxsplit=1))
        else:
            kept.append(line)
    return "\n".join(kept).rstrip()


def act(*words, text=None):
    """One command that does something, and what it answered."""
    return run([str(w) for w in words], text)


def launch(what):
    """`sc launch` for a case's JSON: its own names, and a preset as a seat."""
    options = [w for name in ("criteria", "feature", "spec", "units", "continues") if name in what
               for w in ("--" + name, what[name])]
    for seat, model in {**what.get("presets", {}), **what.get("seats", {})}.items():
        options += ["--seat", f"{seat}={model}"]
    for name, on in what.get("options", {}).items():
        options += ["--" + name.replace("_", "-"), "on" if on else "off"]
    return act("launch", what["kind"], *(["-"] if what.get("request") else []), *options, text=what.get("request"))


def message(what):
    """`sc message` for a case's JSON: on a thread, or to a role."""
    seat = ["--seat", what["seat"]] if "seat" in what else []
    if "thread" in what:
        return act("message", "reply", "-", "--thread", what["thread"], "--kind", what["kind"], text=what["body"])
    return act("message", "send", what["to"], what["kind"], "-", *seat, text=what["body"])


def handoff(what):
    return act("handoff", what["to"], what["what"], *(["--notes", "-"] if what.get("notes") else []),
               text=what.get("notes"))


ORDER = ("request", "target", "device", "account", "project", "folder", "cli", "addon", "work", "kind", "platform",
         "vm", "snapshot", "name", "command", "do")
WORDS = {"cancel": "cancel-request"}


def ops(what):
    """`sc ops` for one operation as JSON, or `sc message` for DevOps' own."""
    what = dict(what)
    name = what.pop("action")
    if name == "message":
        return message(what)
    words = ["ops", WORDS.get(name, name.replace("_", "-"))]
    for key in ORDER:
        if key in what:
            value = what.pop(key)
            words.append(value.replace("_", "-") if key == "do" else value)
    words += what.pop("parts", [])
    if "deploys" in what:
        words.append("yes" if what.pop("deploys") else "no")
    for check in what.pop("named_checks", []):
        words += ["--check", check["label"] + "=" + check["script"]]
    for pack in what.pop("packs", []):
        words += ["--pack", pack]
    if what.pop("activate", True) is False:
        words.append("--inactive")
    if name == "block":
        words.append(what.pop("note"))
    for key, value in what.items():
        flag = "--" + key.replace("_", "-")
        if value is not False:
            words += [flag] if value is True else [flag, value]
    return act(*words)


STOPPED = "I stopped there."
NEWS = "\n\nChanged in the inventory\n"


class Inventory:
    """What a turn sees of the machines, kept current from what `sc ops`
    answers. A case names a target `@label`, a device `#name` and a project
    `$name`. `%` is the first machine request."""

    def __init__(self, prompt):
        self.now = json.loads(prompt.rsplit("Current inventory\n", 1)[1].splitlines()[0])
        self.did = []

    def handle(self, value):
        kind, name = (value[:1], value[1:]) if isinstance(value, str) else ("", "")
        server = self.now.get("server", {})
        if kind == "@":
            return next((t["target"] for t in self.now["targets"] if name in (t["label"], t.get("name"))), "m99")
        if kind == "#":
            return next((d["device"] for d in server.get("devices", []) if d["name"] == name), "d99")
        if kind == "$":
            return next((p["project"] for p in server.get("projects", []) if p["name"] == name), "p99")
        if value == "%":
            return next((r["request"] for r in self.now["pending"]), "r99")
        return value

    def run(self, what):
        """Whether the operation worked."""
        if "tool" in what:
            assert tool_call is not None, what
            ok, said = tool_call(what["tool"], what["args"])
        else:
            ok, said = ops({k: self.handle(v) for k, v in what.items()})
        said, _, news = said.partition(NEWS)
        for key, value in json.loads(news or "{}").items():
            self.now[key] = {**self.now[key], **value} if key == "server" and key in self.now else value
        ok = ok and "This did not work. " not in said
        self.did.append({"operation": what, "ok": ok, "said": said})
        return ok

    def steps(self, steps):
        """Operations in turn, up to the first that fails without `anyway`, then the words."""
        for step in steps:
            if not isinstance(step, dict):
                return step
            anyway = step.pop("anyway", False)
            if not self.run(step) and not anyway:
                return STOPPED
        return "Done. The receipts above show what changed."


def halted(row):
    """The turn whose operation the host refused, without the stand-in's last words."""
    assert row["status"] == "complete" and row["answer"].endswith(STOPPED), row
    return {**row, "answer": row["answer"].removesuffix(STOPPED).rstrip()}


def split(reply):
    """`sc stream split` for each new stream of a case. Returns its words."""
    global unmarked
    words, block, rest = reply.partition("\n```json\n")
    if block:
        for child in json.loads(rest.rsplit("\n```", 1)[0])["children"]:
            ok, said = act("stream", "split", child["name"], child["purpose"], *child["features"])
            if ok:
                unmarked = said != "The split is complete."
    return words.strip()


def sprint(what):
    """`sc sprint` for one act of a case's JSON."""
    units = what.get("units", [what["unit"]] if what["do"] == "skip" else [])
    text = [what["text"]] if "text" in what else []
    options = [w for k in ("unit", "question") if k in what and not (k == "unit" and units) for w in ("--" + k, what[k])]
    return act("sprint", what["do"], what["sprint"], *units, *text, *options)
