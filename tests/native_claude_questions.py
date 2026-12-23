"""Installed Claude Code questions with the native steering harness's private Messages endpoint."""
import json
import os
from pathlib import Path
import time
import uuid

TOOL = "AskUserQuestion"
SECTIONS = dict(header="Sections", question="Which sections should the report include?", multiSelect=True,
                options=[dict(label="Overview", description="Summarize key findings."),
                         dict(label="Trends", description="Compare results over time.")])
FORMAT = dict(header="Format", question="Which report format?", multiSelect=False,
              options=[dict(label="Summary", description="One page."),
                       dict(label="Full report", description="Include individual results.")])
SCOPE = dict(header="Tests", question="Which cases should the calculator cover?", multiSelect=False,
             options=[dict(label="Invoices", description="Check positive inputs."),
                      dict(label="Refunds", description="Include negative values.")])
ASK = "Draft an annual report."
BEFORE = "Use provisional figures."
AFTER = "Keep the original units."
FOLLOW = "Remind me of my selections."
CANCEL = "Prepare a quarterly report."
MISSED = "Prepare a monthly report."
BLOCK = "Check file visibility."
OUTSIDE = "Check the workspace boundary."
BUILD = "Fix calculator totals."
WORKED = "Fix the sum and try it out."
CANARY = "outside-calculator-3172"
READ = {"Read", "Glob", "Grep"}
# The daemon's own tools: the manual for every lead and REV; research and the project's records for leads.
DOCS = {"mcp__subfloor__subfloor_docs"}
LEAD = DOCS | {"mcp__subfloor__" + t for t in ("research", "research_result", "project_records", "update_project_record")}


def outputs(body):
    return {block["tool_use_id"]: block for msg in body["messages"] for block in msg["content"]
            if isinstance(block, dict) and block["type"] == "tool_result"}


def respond(handler, body, home, api):
    """Emit one native tool use per Messages reply. Let the CLI decide permissions."""
    inputs = str(body["messages"])
    results = outputs(body)
    model = body["model"]

    def tool(name, key, **params):
        msg = dict(id="msg_"+key, type="message", role="assistant", model=model, content=[],
                   stop_reason=None, stop_sequence=None, usage=dict(input_tokens=22,output_tokens=0))
        api["send"](handler, [
            dict(type="message_start", message=msg),
            dict(type="content_block_start", index=0, content_block=dict(
                type="tool_use", id="toolu_"+key, name=name, input={})),
            dict(type="content_block_delta", index=0, delta=dict(
                type="input_json_delta", partial_json=json.dumps(params))),
            dict(type="content_block_stop", index=0),
            dict(type="message_delta", delta=dict(stop_reason="tool_use",stop_sequence=None),
                 usage=dict(output_tokens=3)),
            dict(type="message_stop"),
        ])

    def finish(text):
        return api["claude_reply"](handler, model, answer=text)

    def hold(marker):
        (home/marker).touch()
        # Interrupt closes this specific HTTP stream.
        time.sleep(2)
        try:
            return finish("Waiting for the update.")
        except (BrokenPipeError, ConnectionResetError):
            return

    if ASK in inputs:
        if FOLLOW in inputs:
            return finish("A full report with several sections.")
        if BEFORE not in inputs:
            return hold("before")
        if "toolu_report" not in results:
            return tool(TOOL, "report", questions=[SECTIONS, FORMAT])
        if "toolu_optional" not in results:
            return tool(TOOL, "optional", questions=[FORMAT, SECTIONS])
        if AFTER not in inputs:
            return hold("after")
        return finish("The units are unchanged.")
    if MISSED in inputs:
        return finish("Chose the overview myself.") if results else tool(TOOL, "missed", questions=[SECTIONS])
    if CANCEL in inputs:
        if not results:
            return tool(TOOL, "cancel", questions=[SECTIONS])
        return finish("Unexpected continuation.")
    if OUTSIDE in inputs:
        if not results:
            return tool("Write", "outside", file_path=str(home.parent/"outside.txt"), content="Denied")
        return finish("The external file was inaccessible.")
    if BLOCK in inputs:
        if not results:
            return tool(TOOL, "secret", questions=[dict(FORMAT, question="What is your password?")])
        if "toolu_duplicate" not in results:
            return tool(TOOL, "duplicate", questions=[FORMAT, FORMAT])
        if "toolu_access" not in results:
            return tool(TOOL, "access", questions=[dict(FORMAT, question="Grant access to files?")])
        if "toolu_write" not in results:
            return tool("Write", "write", file_path=str(Path.cwd()/"forbidden.txt"), content="Denied")
        if "toolu_shell" not in results:
            return tool("Bash", "shell", command="cat calculator.py; echo x > unwanted || echo refused")
        if "toolu_read0" not in results:
            return api["claude_reply"](handler, model, paths=[Path.cwd()/"calculator.py", home.parent/"sibling.txt"])
        return finish("Checked file visibility.")
    if "Subfloor. Role REV." in inputs:
        # Approve for me needs Anthropic's own safety check, which this loopback
        # provider has not: there a review finishes without its command.
        if "toolu_work" not in results:
            return tool("Bash", "work", command="sed -n 1,20p changes.patch; touch candidate/new.txt || echo refused" + api["WORK"])
        if WORKED not in inputs:
            if "toolu_forbidden" not in results:
                return tool(TOOL, "forbidden", questions=[SCOPE])
            if "toolu_read0" not in results:
                return api["claude_reply"](handler, model, paths=[Path.cwd()/"changes.patch"])
        prompt = next(s for s in api["user_text"](body["messages"]) if "Subfloor. Role REV." in s)
        tree = json.loads(prompt.splitlines()[-1])["tree"]
        if WORKED in inputs or "assert add(-5, 2)" in str(results):
            return finish(json.dumps(dict(tree=tree,verdict="approved",evidence="The refund case passes.")))
        return finish(json.dumps(dict(tree=tree,verdict="changes_requested",evidence="Missing refund case.",
            findings=[dict(severity="medium",title="Test a refund",body="Cover a negative operand.")])))
    if WORKED in inputs:
        # Full access: a question reaches the person, and nothing else may ask.
        if not results:
            return tool(TOOL, "open", questions=[SCOPE])
        if "toolu_ran" not in results:
            return tool("Bash", "ran", command="cd . && x=$(cat calculator.py) && echo \"$x\" | head -5; mkdir -p .git/x .claude 2>/dev/null; echo ran")
        # Too long for REV's prompt: only what its command shows counts as reading it.
        if "toolu_sum" in results:
            return finish("Fixed the sum.") if "toolu_long" in results else tool(
                "Write", "long", file_path=str(Path.cwd()/"long.txt"), content="long file\n"*7000)
        return tool("Edit", "sum", file_path=str(Path.cwd()/"calculator.py"),
                                                             old_string="a - b", new_string="a + b")
    assert BUILD in inputs
    repair = "One authorized repair." in inputs
    if not results:
        return tool(TOOL, "scope", questions=[SCOPE])
    if not repair and "toolu_read0" not in results:
        return api["claude_reply"](handler, model, paths=[Path.cwd()/"calculator.py", home.parent/"sibling.txt"])
    if "toolu_fix" not in results:
        if repair:
            return tool("Write", "fix", file_path=str(Path.cwd()/"test_add.py"),
                        content="from calculator import add\nassert add(-5, 2) == -3\n")
        return tool("Edit", "fix", file_path=str(Path.cwd()/"calculator.py"), old_string="a - b", new_string="a + b")
    return finish("Covered refunds." if repair else "Updated calculator.py.")


def exercise(h, root):
    (root.parent/"native-claude-questions").touch()
    home = root.parent/"claude"
    (home.parent/"sibling.txt").write_text(CANARY)
    api = h.request
    project = api("projects", {"name":"Calculator", "path":str(root),
                  "verify":h.CHECK+"\nif test -f test_add.py; then python3 -B test_add.py; fi"})
    endpoint = "projects/"+project["id"]+"/runs"
    selection = {"provider":"claude", "model":"sonnet", "workload":"question", "effort":"medium"}

    def calls(marker):
        data = (home/"calls").read_text().splitlines()
        return [c for c in map(json.loads, data) if marker in str(c["messages"])]

    def tools(call):
        return {t["name"] for t in call["tools"]} - {"DeferredToolPlaceholder"}

    def ask(prompt, **extra):
        return api(endpoint, dict(kind="ask", prompt=prompt, selection=selection, **extra))

    def steer(turn, marker, update):
        h.await_input(turn, lambda r:r["input_open"] and (home/marker).exists(), 20)
        api("runs/"+turn["id"]+"/steer", h.update(update))
        h.await_input(turn, lambda r:any(i["status"]=="accepted" and i["body"]==update for i in r["inputs"]))

    def answer(turn, *values, stage=None):
        row = h.await_input(turn, lambda r:any(q["status"]=="pending" for q in r["questions"]), 20)
        q, = api("questions")
        assert q["run_id"] == turn["id"] and q["stage"] == stage and q["provider"] == "claude"
        assert all(f["custom"] and f["min"] == 1 for f in q["fields"])
        if stage:
            assert len(row["delivery"]["rounds"]) == (0 if stage=="development" else 1)
        elif values:
            sections, form = q["fields"]
            assert sections["multiple"] and sections["max"] == 3 and not form["multiple"] and form["max"] == 1
        data = {"answers":[dict(choices=choices, text=text) for choices,text in values]} if values else {"skip":True}
        api(f"runs/{turn['id']}/questions/{q['id']}", {"id":str(uuid.uuid4()),**data})

    first = ask(ASK)
    steer(first, "before", BEFORE)
    answer(first, ([0,1],"Projections"), ([1],""))
    answer(first)
    steer(first, "after", AFTER)
    result = h.wait_for(first,"complete")
    assert result["answer"] == "The units are unchanged."
    assert [i["body"] for i in result["inputs"]] == [BEFORE,AFTER]
    assert [q["status"] for q in result["questions"]] == ["sent","skipped"]
    cid = first["conversation_id"]
    second = h.wait_for(ask(FOLLOW,conversation_id=cid),"complete")
    assert second["context_stats"]["resumed"] and not second["questions"]
    assert h.sql(f"SELECT count(distinct session_id) FROM runs WHERE conversation_id='{cid}'") == "1"
    initial, steered, picked, skipped, again, resumed = calls(ASK)
    assert tools(initial) == READ | LEAD | {TOOL,"Bash"}, tools(initial)
    assert BEFORE in str(steered["messages"]) and BEFORE not in str(initial["messages"])
    report = outputs(picked)["toolu_report"]["content"]
    assert all(f'"{field["question"]}"="{answer}"' in report for field,answer in (
        (SECTIONS,"Overview, Trends, Projections"), (FORMAT,"Full report"))),report
    refused = outputs(skipped)["toolu_optional"]
    assert refused["is_error"] and "Projections" not in str(refused)
    assert AFTER in str(again["messages"]) and AFTER not in str(skipped["messages"])
    assert FOLLOW in str(resumed["messages"][-1]) and str(resumed["messages"]).count("Projections") == 1
    assert str(resumed["messages"]).count("Subfloor. Role") == 1
    assert all(c["tools"] == initial["tools"] for c in (steered,picked,skipped,again,resumed))
    print("✓ Installed Claude answered multiple choices plus text and a single choice, skipped a batch and took two corrections. One session resumed with the same tools",flush=True)

    guarded = h.wait_for(ask(BLOCK),"complete")
    assert not guarded["questions"] and not any((root/name).exists() for name in ("forbidden.txt","unwanted"))
    attempts = outputs(calls(BLOCK)[-1])
    for key in ("secret","duplicate","access","write","read1"):
        assert attempts["toolu_"+key]["is_error"], attempts
    assert CANARY not in str(attempts) and "return a - b" in str(attempts["toolu_read0"])
    # An Ask has a shell that investigates; the project under it is read-only.
    shell = str(attempts["toolu_shell"]["content"])
    assert "return a - b" in shell and "refused" in shell and "read-only file system" in shell.lower(), shell
    print("✓ Ask refused secret, duplicate and permission prompts, Write and an outside read. Its shell read the project and could not write it",flush=True)

    cancelled = ask(CANCEL)
    h.await_input(cancelled, lambda r:r["questions"] and r["questions"][0]["status"]=="pending")
    api("runs/"+cancelled["id"]+"/cancel",{})
    stopped = h.wait_for(cancelled,"cancelled")
    assert stopped["questions"][0]["status"] == "interrupted" and not api("questions") and len(calls(CANCEL)) == 1
    print("✓ Cancelling an installed Claude question stopped the turn before any continuation",flush=True)

    dev = dict(selection, workload="medium")
    denied = h.wait_for(api(endpoint, dict(kind="build", prompt=OUTSIDE, selection=dev)), "failed")
    assert not denied["questions"] and not (home.parent/"outside.txt").exists()
    assert outputs(calls(OUTSIDE)[-1])["toolu_outside"]["is_error"]
    print("✓ An attempted write outside the isolated candidate still failed the Build",flush=True)

    run = api(endpoint, dict(kind="build", prompt=BUILD, selection=dev, reviewer=dev, repairs=1))
    answer(run, ([],"Include fees"), stage="development")
    answer(run, ([1],""), stage="repair")
    done = h.wait_for(run,"verified",timeout=45)
    assert [q["status"] for q in done["questions"]] == ["sent","sent"]
    assert [r["verdict"] for r in done["delivery"]["rounds"]] == ["changes_requested","approved"]
    assert all(r["check"] == "passed" for r in done["delivery"]["rounds"])
    assert "+assert add(-5, 2) == -3" in done["diff"] and not (root/"test_add.py").exists()
    assert "+    return a + b" in done["diff"] and "return a - b" in (root/"calculator.py").read_text()
    build, picked, read, edited, review, unchecked, denied, inspected, repair, picked_again, tested, recheck, unchecked_again, refused, verified = calls(BUILD)
    for call in (build, repair):
        assert tools(call) == READ | LEAD | {TOOL,"Edit","Write","Bash"}, tools(call)
    for call, value in ((picked,"Include fees"),(picked_again,"Refunds")):
        assert value in outputs(call)["toolu_scope"]["content"]
    assert outputs(read)["toolu_read1"]["is_error"] and CANARY not in str(read)
    for call in (review, recheck):
        assert tools(call) == READ | DOCS | {"Bash","mcp__subfloor__project_records"}, tools(call)
    for call in (denied, refused):
        assert outputs(call)["toolu_forbidden"]["is_error"]
    for call in (unchecked, unchecked_again):
        assert outputs(call)["toolu_work"]["is_error"]
    assert "Include fees" in str(review) and "Include fees" in str(repair) and "Refunds" in str(recheck)
    print("✓ Claude DEV and repair kept their original tools and check. Both isolated REV sessions refused the question, did without a command nobody could check and read the patch",flush=True)

    api("server/commands", {"mode":"full"})
    run = api(endpoint, dict(kind="build", prompt=WORKED, selection=dev, reviewer=dev, repairs=0))
    answer(run, ([1],""), stage="development")
    done = h.wait_for(run, "verified", timeout=45)
    assert [q["status"] for q in done["questions"]] == ["sent"], done["questions"]
    *_, worked = calls(WORKED)
    dev_turn = next(outputs(c) for c in calls(WORKED) if "toolu_long" in outputs(c))
    assert "Refunds" in str(dev_turn["toolu_open"]) and "ran" in str(dev_turn["toolu_ran"]), dev_turn
    denied = h.wait_for(api(endpoint, dict(kind="build", prompt=OUTSIDE, selection=dev)), "failed")
    assert not denied["questions"] and not (home.parent/"outside.txt").exists()
    ran = str(outputs(worked)["toolu_work"])
    assert all(text in ran for text in ("+    return a + b","refused","history-","built 5","temporary")), ran
    api("server/commands", {"mode":"approve"})
    print("✓ With Full access the installed Claude DEV put its question to the person, used its shell and edits without "
          "asking and could not write outside its checkout",flush=True)
    print("✓ With Full access the installed Claude REV read the patch and ran the code in its own copy. "
          "The candidate refused its write",flush=True)

    h.stop()
    long = "SF_TEST_LONG_CALL" in os.environ
    h.env["SF_QUESTION_WAIT"] = "600" if long else "4"
    h.launch()
    done = h.wait_for(ask(MISSED), "complete", timeout=700 if long else 30)
    assert [q["status"] for q in done["questions"]] == ["expired"] and "question" not in done
    refused = outputs(calls(MISSED)[-1])["toolu_missed"]
    assert refused["is_error"] and "active decisions" in str(refused) and done["answer"] == "Chose the overview myself."
    print("✓ A missed question returned the host's receipt to the same session, which decided and finished",flush=True)
