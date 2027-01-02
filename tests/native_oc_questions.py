"""Installed OpenCode ACP in native_opencode's disposable loopback namespace."""
import os
import sys
import threading
import time
import uuid

import native_opencode as oc


ASK = "Draft an order report."
SUBTOTAL = "Include a subtotal"
FOLLOW = "Summarize my previous choices."
CANCEL = "Prepare a quarterly report."
DENY = "Check access to project files."
SECRET = "Assess the archive."
BUILD = "Fix report totals and add a test. REV_REPAIR QUESTION_SCOPE"
MISSED = "Fix the calculation before choosing a layout."
FORMAT = dict(topic="Layout", question="How should the report open?",
              options=[dict(label="Summary first", description="Lead with the key findings.", recommended=True),
                       dict(label="Keep headings compact", description="Leave more space for the figures.")])
SECTIONS = dict(topic="Sections", question="Which section should the report include?",
                options=[dict(label="Trends", description="Compare results over time."),
                         dict(label="Forecast", description="Estimate future orders.")])
# OpenCode's own tool is off in every turn.
NATIVE = ("question", dict(questions=[dict(header="Layout", question="Which one?", options=[
    dict(label="A", description="a"), dict(label="B", description="b")])]))
ASKED, WAITING = threading.Event(), threading.Event()


def question(*fields):
    return "subfloor_sf_question", dict(questions=fields)


class Provider(oc.Provider):
    def scenario(self, messages):
        history = str(messages)
        if ASK in history:
            if FOLLOW in history:
                return [], "The saved layout and sections are unchanged."
            if SUBTOTAL in history:
                return [], "The subtotal is included."
            if sum(m["role"] == "tool" for m in messages) == 2:
                ASKED.set()
                time.sleep(3)  # This stream should be cancelled by the answer.
            return [question(FORMAT, SECTIONS), NATIVE], "Went on without it."
        if CANCEL in history and "The person went through your questions" in history:
            return [], "The report follows the answer."
        if CANCEL in history:
            if any(m["role"] == "tool" for m in messages):
                WAITING.set()
                time.sleep(3)
            return [question(FORMAT)], "Unexpected continuation."
        if SECRET in history:
            return [question(dict(FORMAT, question="Is ghp_"+"a1B2"*9+" the right one?"))], "Did not ask."
        if DENY in history:
            return [
                ("read", {"path": "calculator.py"}),
                ("shell", {"command": "ls calculator.py; (echo x > unwanted) 2>/dev/null || echo refused"}),
                ("write", {"path": "unwanted", "content": "blocked"}),
                ("edit", {"path": "calculator.py", "oldString": "a - b", "newString": "a * b"}),
            ], "Checked project file access."
        assert BUILD in history or MISSED in history
        if "One authorized repair." in history:
            # DEV marks the tests it ran after the answer to its question.
            ran = [("shell", {"command":"sc work tested test_add.py"})] if "Preserve the footer" in history else []
            return [question(FORMAT),
                    ("write", {"path":"test_add.py",
                               "content":"# missing addition regression test\nfrom calculator import add\nassert add(1,2)==3\n"}), *ran], "Added a test."
        return [question(FORMAT), ("read", {"path":"calculator.py"}),
                ("edit", {"path":"calculator.py", "oldString":"a - b", "newString":"a + b"})], "Fixed totals."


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

    def waiting(turn):
        return [q for q in api("questions?project="+project["id"])["questions"]
                if q["status"] == "open" and q["run_id"] == turn["id"]]

    def answer(turn, *values, stage=None):
        if stage:
            row = h.await_input(turn, lambda r:r["progress"] == "DEV waits for your answer" and r["delivery"]["stage"] == stage, 40)
            assert row["delivery"]["stage"] == stage
            assert len(row["delivery"]["rounds"]) == (0 if stage == "development" else 1)
        rows = waiting(turn)
        assert len(rows) == len(values) and "ses_" not in str(rows), rows
        api("questions/submit", {"id":str(uuid.uuid4()), "answers":[
            dict(id=q["id"], version=q["version"], choice=choice, comment=text) for q,(choice,text) in zip(rows,values)]})

    run = ask(ASK)
    h.await_input(run, lambda r:ASKED.is_set() and r["input_open"])
    answer(run, (1,""), (0,SUBTOTAL))
    done = h.wait_for(run, "complete")
    assert done["answer"] == "The subtotal is included." and done["asked"] == {"count":2,"open":0}, done
    assert not done["inputs"] and [a["place"] for a in done["answers"]] == ["live"]
    cid = run["conversation_id"]
    resumed = h.wait_for(ask(FOLLOW,conversation_id=cid), "complete")
    assert resumed["context_stats"]["resumed"]
    assert h.sql(f"SELECT count(distinct session_id) FROM runs WHERE conversation_id='{cid}'") == "1"
    initial, asked, refused, answered, again = calls(ASK)
    # The manual, research, the records and questions, from Subfloor's own MCP server.
    assert tools(initial) == {"read","glob","grep"} | oc.WORK | oc.LEAD_TOOLS, tools(initial)
    assert all(c["tools"] == initial["tools"] for c in (asked,refused,answered,again))
    assert "Asked Q" in outputs(asked)[0] and "Asked Q" not in outputs(refused)[1], outputs(refused)
    told = str(answered["messages"][-1])
    assert "Keep headings compact" in told and "Trends" in told and SUBTOTAL in told, told
    assert str(again["messages"]).count(SUBTOTAL) == str(again["messages"]).count("Subfloor. Role") == 1
    print("✓ OpenCode asked two questions without waiting, got the answers live and resumed the same session. Its own question tool was refused", flush=True)

    cancelled = ask(CANCEL, role="ADM")
    h.await_input(cancelled, lambda r:WAITING.is_set() and r["asked"])
    api("runs/"+cancelled["id"]+"/cancel",{})
    stopped = h.wait_for(cancelled, "cancelled")
    assert stopped["asked"] == {"count":1,"open":1}, stopped["asked"]
    # ADM sets boxes up, so it has the Windows desktop in every project.
    extra = tools(calls(CANCEL)[0]) ^ tools(initial)
    assert extra == {"subfloor_windows_desktop"}, extra
    api("questions/submit", {"id":str(uuid.uuid4()), "answers":[dict(id=waiting(cancelled)[0]["id"], version=1, agent=True)]})
    print("✓ A stopped ADM turn keeps its question open", flush=True)

    refused = h.wait_for(ask(SECRET), "complete")
    assert not refused.get("asked") and "looks like a key" in outputs(calls(SECRET)[-1])[0]
    checked = h.wait_for(ask(DENY), "complete")
    assert not (repo/"unwanted").exists()
    attempts = outputs(calls(DENY)[-1])
    assert len(attempts) == 4 and "a - b" in attempts[0] and "refused" in attempts[1]
    assert all("error" in result for result in attempts[2:]), attempts
    print("✓ A question with a secret in it was refused. An Ask ran a command and could not write the project", flush=True)

    reviewed = dict(kind="build", selection=dict(selection,workload="medium"),
                    reviewer={"provider":"codex","workload":"medium"}, repairs=1)
    build = api(endpoint, dict(reviewed, prompt=BUILD))
    answer(build, (1,""), stage="development")
    answer(build, (None,"Preserve the footer"), stage="repair")
    done = h.wait_for(build, "verified", timeout=60)
    assert done["asked"] == {"count":2,"open":0}
    assert [r["verdict"] for r in done["delivery"]["rounds"]] == ["changes_requested","approved"]
    assert all(r["check"] == "passed" for r in done["delivery"]["rounds"])
    assert "test_add.py" in done["diff"] and "+    return a + b" in done["diff"]
    assert "a - b" in (repo/"calculator.py").read_text() and not (repo/"test_add.py").exists()
    dev, asked, read, edited, picked, repair, asked_again, written, typed, marked = calls(BUILD)
    assert tools(dev) - {"opencode_worktree_remove"} == tools(initial) | oc.EDITS, tools(dev)
    assert all(c["tools"] == dev["tools"] for c in (asked,read,edited,repair,asked_again,written))
    # Sprint.again temporarily withholds delegation for the answer in each
    # step. Every other tool, its definition and its order stay unchanged.
    continuation = [t for t in dev["tools"] if t["function"]["name"] != "subfloor_delegate_subagent"]
    assert all(c["tools"] == continuation for c in (picked,typed,marked))
    assert "the host waits for the answer for a while" in outputs(asked)[0]
    assert "Keep headings compact" in str(picked["messages"][-1]) and "Keep headings compact" in str(repair["messages"])
    assert "Preserve the footer" in str(typed["messages"][-1])
    print("✓ OpenCode DEV and repair got their answers at the end of their own step. The Codex review fixture checked both decisions and both checks passed", flush=True)

    h.stop()
    long = "SF_TEST_LONG_CALL" in os.environ
    h.env["SF_QUESTION_WAIT"] = "600" if long else "4"
    h.launch()
    missed = api(endpoint, dict(reviewed, prompt=MISSED))
    done = h.wait_for(missed, "verified", timeout=700 if long else 60)
    assert done["asked"] == {"count":1,"open":1} and "question" not in done
    last = calls(MISSED)[-1]
    assert last["tools"] == continuation
    assert "Host receipt" in str(last["messages"][-1]) and "a decision in force" in str(last["messages"][-1])
    print("✓ A missed question went back as the host's receipt; the session decided and finished, and the question stays open", flush=True)


def check():
    oc.check(questions=True)


if __name__ == "__main__":
    if "--inside" in sys.argv:
        oc.inside(Provider, exercise)
    else:
        check()
