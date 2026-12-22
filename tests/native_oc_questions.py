"""Installed OpenCode ACP in native_opencode's disposable loopback namespace."""
import os
import sys
import threading
import time
import uuid

import native_opencode as oc


ASK = "Draft an order report."
AFTER = "Group the report by region."
FOLLOW = "Summarize my previous choices."
BEFORE = "Compare the report options."
REDIRECT = "Compare annual reports instead."
SKIP = "Consider a report subtitle if useful."
RESUME = "Omit the subtitle and finish."
CANCEL = "Prepare a quarterly report."
DENY = "Check access to project files."
BUILD = "Fix report totals and add a test. REV_REPAIR QUESTION_SCOPE"
PARTIAL = "Fix the calculation before choosing a layout."
EXPIRE = "Which report format is missing?"
FORMAT = dict(header="Layout", question="How should the report open?",
              options=[dict(label="Summary first", description="Lead with the key findings."),
                       dict(label="Keep headings compact", description="Leave more space for the figures.")])
SECTIONS = dict(header="Sections", question="Which sections should the report include?", multiple=True,
                options=[dict(label="Trends", description="Compare results over time."),
                         dict(label="Forecast", description="Estimate future orders.")])
FOOTER = dict(header="Footer", question="What belongs at the bottom of the page?", options=[])
# Shape recorded from a real gpt-oss:20b call: OpenCode accepts the extra keys.
COLOR = dict(header="Color Preference", question="Which color do you prefer?", type="single_select",
             options=[dict(label=c, description=c, value=c) for c in ("red", "blue")])
RECORDED = "Pick the chart color."
UNSUPPORTED = "OpenCode asked a question in a form Subfloor cannot show. Follow up in chat to tell it how to proceed."
BLOCKED = {
    "Assess the archive.": [dict(FORMAT, question="What is your password?")],
    "Check the shared folder.": [dict(FORMAT, question="Grant access to all folders?")],
    "Look at the report template.": [dict(FORMAT, secret=True)],
    "Compare both layouts.": [FORMAT, FORMAT],
}
STARTED, ANSWERED = threading.Event(), threading.Event()


def question(*fields):
    return "question", dict(questions=fields)


class Provider(oc.Provider):
    def scenario(self, messages):
        history = str(messages)
        if ASK in history:
            if FOLLOW in history:
                return [], "The saved layout and sections are unchanged."
            if AFTER in history:
                return [], "Grouped by region."
            if sum(m["role"] == "tool" for m in messages) == 2:
                ANSWERED.set()
                time.sleep(3)  # This stream should be cancelled by steering.
            return [question(FORMAT, SECTIONS), question(FOOTER)], "Unsteered."
        if BEFORE in history:
            if REDIRECT not in history:
                STARTED.set()
                time.sleep(3)
            return [question(FORMAT)], "Unexpected continuation."
        if RESUME in history:
            return [], "Subtitle omitted."
        if RECORDED in history:
            return [question(COLOR)], "Using the chosen color."
        if EXPIRE in history:
            return [question(FORMAT)], "Chose the summary myself."
        if SKIP in history or CANCEL in history:
            return [question(FORMAT)], "Unexpected continuation."
        for marker, fields in BLOCKED.items():
            if marker in history:
                return [question(*fields)], "Unexpected continuation."
        if DENY in history:
            return [
                ("read", {"path": "/workspace/calculator.py"}),
                ("shell", {"command": "ls calculator.py; (echo x > /workspace/unwanted) 2>/dev/null || echo refused"}),
                ("write", {"path": "/workspace/unwanted", "content": "blocked"}),
                ("edit", {"path": "/workspace/calculator.py", "oldString": "a - b", "newString": "a * b"}),
            ], "Checked project file access."
        assert BUILD in history or PARTIAL in history
        if "One authorized repair." in history:
            return [question(FORMAT),
                    ("write", {"path":"/workspace/test_add.py",
                               "content":"# missing addition regression test\nfrom calculator import add\nassert add(1,2)==3\n"})], "Added a test."
        edits = [("read", {"path":"/workspace/calculator.py"}),
                 ("edit", {"path":"/workspace/calculator.py", "oldString":"a - b", "newString":"a + b"})]
        if PARTIAL in history:
            return [*edits, question(FORMAT)], "Unexpected continuation."
        return [question(FORMAT), *edits], "Fixed totals."


def exercise(h, repo):
    api = h.request
    project = api("projects", {"name":"Order totals", "path":str(repo),
                  "verify":h.CHECK+"\nif test -f test_add.py; then python3 -B test_add.py; fi"})
    endpoint = "projects/"+project["id"]+"/runs"
    selection = {"provider":"opencode", "model":"demo/"+oc.MODEL, "workload":"question"}

    def ask(prompt, **extra):
        return api(endpoint, dict(kind="ask", prompt=prompt, selection=selection, **extra))

    def calls(marker):
        return [c for c in oc.CALLS if marker in str(c["messages"])]

    def tools(call):
        return {t["function"]["name"] for t in call["tools"]}

    def outputs(call):
        return [m["content"] for m in call["messages"] if m["role"] == "tool"]

    def pending(turn, stage=None):
        row = h.await_input(turn, lambda r:any(q["status"]=="pending" for q in r["questions"]))
        q, = api("questions")
        assert q["run_id"] == turn["id"] and q["provider"] == "opencode" and q["stage"] == stage
        assert q["status"] == "pending" and q["answers"] is None
        assert q["id"] == row["questions"][-1]["id"] and "ses_" not in str(q)
        if stage:
            assert len(row["delivery"]["rounds"]) == (0 if stage == "development" else 1)
        return f"runs/{turn['id']}/questions/{q['id']}", q["fields"]

    def answer(url, *values, status=200):
        data = {"answers":[dict(choices=choices, text=text) for choices,text in values]} if values else {"skip":True}
        api(url, {"id":str(uuid.uuid4()),**data}, status=status)

    run = ask(ASK)
    url, (layout, sections) = pending(run)
    assert layout["max"] == layout["min"] == sections["min"] == 1 and sections["max"] == 3
    assert layout["custom"] and sections["custom"] and not layout["multiple"] and sections["multiple"]
    assert layout["options"] == FORMAT["options"] and sections["options"] == SECTIONS["options"]
    steer = "runs/"+run["id"]+"/steer"
    api(steer, h.update("Hold this draft."), status=409)
    answer(url, ([1],""), ([0,1],"Refunds"))
    typed, (footer,) = pending(run)
    assert footer["custom"] and footer["options"] == []
    answer(url, ([0],""), ([1],""), status=409)
    answer(typed, ([],"Include a subtotal"))
    h.await_input(run, lambda r:ANSWERED.is_set())
    api(steer, h.update(AFTER))
    done = h.wait_for(run, "complete")
    assert done["answer"] == "Grouped by region." and done["inputs"][0]["status"] == "accepted"
    assert [q["status"] for q in done["questions"]] == ["sent","sent"]
    cid = run["conversation_id"]
    resumed = h.wait_for(ask(FOLLOW,conversation_id=cid), "complete")
    assert resumed["context_stats"]["resumed"] and not resumed["questions"]
    assert h.sql(f"SELECT count(distinct session_id) FROM runs WHERE conversation_id='{cid}'") == "1"
    initial, picked, custom, redirected, again = calls(ASK)
    # The manual, research and the records, from Subfloor's own MCP server, for a PLN/DEV/ADM lead.
    lead = oc.LEAD_TOOLS
    assert tools(initial) == {"read","glob","grep","question","shell"} | lead, tools(initial)
    assert all(c["tools"] == initial["tools"] for c in (picked,custom,redirected,again))
    assert "Keep headings compact" in outputs(picked)[0] and "Trends, Forecast, Refunds" in outputs(picked)[0]
    assert "Include a subtotal" in outputs(custom)[1] and AFTER in str(redirected["messages"])
    assert str(again["messages"]).count("Include a subtotal") == str(again["messages"]).count("Subfloor. Role") == 1
    print("✓ OpenCode answered a mixed form and a typed-only question, accepted a correction and resumed the same session", flush=True)

    before = ask(BEFORE)
    h.await_input(before, lambda r:r["input_open"] and STARTED.is_set())
    api("runs/"+before["id"]+"/steer", h.update(REDIRECT))
    stopped = h.wait_for(before, "blocked")
    assert stopped["question"] == FORMAT["question"] and not stopped["questions"] and not api("questions")
    assert stopped["inputs"][0]["status"] == "accepted" and len(calls(BEFORE)) == 2
    assert REDIRECT in str(calls(BEFORE)[-1]["messages"])
    print("✓ A redirected prompt did not open a question while awaiting its steering receipt", flush=True)

    skipped = ask(SKIP, role="ADM")
    url, _ = pending(skipped)
    answer(url)
    stopped = h.wait_for(skipped, "blocked")
    assert stopped["question"] == FORMAT["question"] and stopped["questions"][0]["status"] == "skipped"
    assert len(calls(SKIP)) == 1 and tools(calls(SKIP)[0]) == tools(initial)
    continued = h.wait_for(ask(RESUME,role="ADM",conversation_id=skipped["conversation_id"]), "complete")
    assert continued["context_stats"]["resumed"] and continued["answer"] == "Subtitle omitted."
    cancelled = ask(CANCEL)
    url, _ = pending(cancelled)
    api("runs/"+cancelled["id"]+"/cancel",{})
    stopped = h.wait_for(cancelled, "cancelled")
    assert stopped["questions"][0]["status"] == "interrupted" and not stopped.get("question") and len(calls(CANCEL)) == 1
    answer(url, ([1],""), status=409)
    print("✓ ADM Skip stopped for an explicit new request. Cancellation closed its own question without continuation", flush=True)

    for marker in BLOCKED:
        stopped = h.wait_for(ask(marker), "blocked")
        assert stopped["question"] == UNSUPPORTED and not stopped["questions"] and len(calls(marker)) == 1, stopped
    checked = h.wait_for(ask(DENY), "complete")
    assert not checked["questions"] and not (repo/"unwanted").exists()
    attempts = outputs(calls(DENY)[-1])
    assert len(attempts) == 4 and "a - b" in attempts[0] and "refused" in attempts[1]
    assert all("error" in result for result in attempts[2:]), attempts
    print("✓ Secret, permission, duplicate and unsupported fields were refused and stopped visibly. An Ask ran a command and could not write the project", flush=True)

    colored = ask(RECORDED)
    url, (color,) = pending(colored)
    assert [o["label"] for o in color["options"]] == ["red", "blue"] and color["custom"] and not color["multiple"]
    answer(url, ([1],""))
    done = h.wait_for(colored, "complete")
    assert done["answer"] == "Using the chosen color." and [q["status"] for q in done["questions"]] == ["sent"]
    assert len(calls(RECORDED)) == 2 and "blue" in outputs(calls(RECORDED)[-1])[0]
    print("✓ A question with model-added type and value keys reached the operator and returned the chosen value", flush=True)

    reviewed = dict(kind="build", selection=dict(selection,workload="medium"),
                    reviewer={"provider":"codex","workload":"medium"}, repairs=1)
    partial = api(endpoint, dict(reviewed, prompt=PARTIAL))
    url, _ = pending(partial, "development")
    answer(url)
    stopped = h.wait_for(partial, "blocked")
    first, = stopped["delivery"]["rounds"]
    assert first["check"] == "blocked" and not first.get("reviewer") and not first.get("verdict")
    assert "+    return a + b" in stopped["diff"] and stopped["question"] == FORMAT["question"]
    assert len(calls(PARTIAL)) == 3 and stopped["questions"][0]["status"] == "skipped"
    print("✓ A skipped Build question kept the partial patch and stopped before the check and review", flush=True)

    build = api(endpoint, dict(reviewed, prompt=BUILD))
    url, _ = pending(build, "development")
    answer(url, ([1],""))
    url, _ = pending(build, "repair")
    answer(url, ([],"Preserve the footer"))
    done = h.wait_for(build, "verified")
    assert [q["status"] for q in done["questions"]] == ["sent","sent"]
    assert [r["verdict"] for r in done["delivery"]["rounds"]] == ["changes_requested","approved"]
    assert all(r["check"] == "passed" for r in done["delivery"]["rounds"])
    assert "test_add.py" in done["diff"] and "+    return a + b" in done["diff"]
    assert "a - b" in (repo/"calculator.py").read_text() and not (repo/"test_add.py").exists()
    dev, picked, read, edited, repair, typed, written = calls(BUILD)
    assert tools(dev) - {"opencode_worktree_remove"} == tools(initial) | {"write","edit","shell"}, tools(dev)
    assert all(c["tools"] == dev["tools"] for c in (picked,read,edited,repair,typed,written))
    assert "Keep headings compact" in outputs(picked)[0] and "Keep headings compact" in str(repair["messages"])
    assert "Preserve the footer" in outputs(typed)[0]
    print("✓ OpenCode DEV and repair answered in their own stage. The Codex review fixture checked both decisions and both checks passed", flush=True)

    h.stop()
    long = "SF_TEST_LONG_CALL" in os.environ
    h.env["SF_TIMEOUT"] = "7200" if long else "6"
    h.launch()
    expired = ask(EXPIRE)
    url, _ = pending(expired)
    done = h.wait_for(expired, "complete", timeout=700 if long else 30)
    assert done["questions"][0]["status"] == "expired" and "question" not in done
    assert done["answer"] == "Chose the summary myself." and not api("questions")
    asked, decided = calls(EXPIRE)
    assert "active decisions" in str(decided["messages"][-1]) and decided["tools"] == asked["tools"]
    answer(url, ([1],""), status=409)
    print("✓ A missed question went back as the host's receipt, the session decided and finished, and late input was rejected", flush=True)


def check():
    oc.check(questions=True)


if __name__ == "__main__":
    if "--inside" in sys.argv:
        oc.inside(Provider, exercise)
    else:
        check()
