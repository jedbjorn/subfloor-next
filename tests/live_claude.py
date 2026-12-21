#!/usr/bin/env python3
"""Opt-in LIVE smoke test: the real Subfloor daemon driving the real Claude Code CLI.

Every other automated test uses fake harnesses. This one starts a disposable trial
server (`scripts/subfloor trial ...`, own state, database and port), adds a throwaway
repository and runs a handful of tiny Haiku turns. It costs about a cent of your Claude
usage. It never touches the ordinary installation or its port.

    python3 tests/live_claude.py [--root CHECKOUT] [--port N] [--strict] [--keep]
                                 [--model haiku] [--timeout SECONDS] [--listed]

--root     built checkout to test (target/debug/subfloord and web/dist/<version> must exist).
           Defaults to the checkout containing this script.
--strict   also FAIL when (a) a failed run only says "The provider exited unsuccessfully" and
           (b) no Claude rate/limit reading was recorded. Default mode reports both.
--keep     leave the trial running (and its state) and print how to stop it.
--listed   only read the model lists and run one Ask with the listed model (one Haiku turn).
--lead-tools  instead check the daemon's lead tools on Claude Code: (a) a DevOps chat asked
           "Walk me through setup. $subfloor-docs first run" answers from the manual (the host
           supplies that excerpt; the tool call is reported), and asked "Walk me through setup."
           calls subfloor_docs; (b) an Ask asked to research a neutral public fact calls research
           and cites its report. Four Claude sessions: three lead turns on --model at low effort
           and one Sonnet research run at low effort. --devops-only stops after (a). For (a) the trial's
           Claude Code is a wrapper that copies the CLI's stream to the trial directory, which is
           removed afterwards; (b) restarts the trial on the real CLI because the research sandbox
           runs the CLI binary itself.
Exit status: 0 all steps passed, 1 a step failed.
"""
import argparse
import json
import os
import re
import shutil
import sys
import time
import uuid
from pathlib import Path

import live_support as ls
from live_support import Fail, Abort

GENERIC = "exited unsuccessfully"
EFFORT = "low"


# The DevOps welcome prompt. The host already supplies the first-run excerpt for
# $subfloor-docs, so the lead may answer from it or look up more.
SETUP = "Walk me through setup. $subfloor-docs first run"
# Without the convention nothing is supplied: the manual is only in the tool.
BARE = "Walk me through setup."
RESEARCH = ("Please research this and cite the report: what is the latest stable release of the "
            "Python programming language? Answer in two sentences.")
FIRST_RUN = "workspace.html#start-the-server-and-connect-an-account"


def wrapper(directory, real, log):
    """A Claude Code stand-in that runs the real CLI and copies the stream of runs with the
    daemon's tools to `log`."""
    script = directory / "claude-capture"
    script.write_text(f"""#!/bin/bash
case " $* " in *" --mcp-config "*) ;; *) exec {real!r} "$@" ;; esac
set -o pipefail
{real!r} "$@" | tee -a {str(log)!r}
""")
    script.chmod(0o700)
    return script


def stream_summary(log, mark=0):
    """Daemon tool names init listed and the tool uses the lead made, from the captured stream
    after byte `mark`."""
    listed, used = [], []
    text = log.read_bytes()[mark:].decode("utf-8", "replace") if log.exists() else ""
    for line in text.splitlines():
        try:
            frame = json.loads(line)
        except ValueError:
            continue
        if frame.get("type") == "system" and frame.get("subtype") == "init":
            listed = [t for t in frame.get("tools", []) if t.startswith("mcp__")]
        if frame.get("type") == "assistant":
            used += [p["name"] for p in frame["message"].get("content", [])
                     if isinstance(p, dict) and p.get("type") == "tool_use"]
    return listed, used


def lead_tools(args):
    root = Path(args.root).resolve()
    rep = ls.Report()
    directory = ls.short_tempdir()
    port = args.port or ls.free_port()
    real = shutil.which(os.environ.get("SF_CLAUDE", "claude"))
    if not real:
        print("Install Claude Code or set SF_CLAUDE", flush=True)
        return 1
    real = str(Path(real).resolve())
    log = directory / "claude-stream.jsonl"
    capture = wrapper(directory, real, log)
    trial = ls.Trial(root, port, directory, extra_env={"SF_CLAUDE": str(capture)}, keep=False,
                     timeout=args.timeout)
    lead = {"provider": "claude", "model": args.model, "effort": EFFORT}
    S = {}
    began = time.monotonic()
    print(f"Live Claude lead tools check. Checkout {root}, trial port {port}, lead {args.model} at {EFFORT}",
          flush=True)
    try:
        def start():
            trial.start()
            return f"trial running on 127.0.0.1:{port} with the capturing wrapper"

        def connections():
            status = trial.api("connections").get("claude")
            if status != "connected":
                raise Abort(f"Claude is '{status}'. Sign in with `claude auth login` and run this again.")
            claude = trial.api("models/available", {"provider": "claude"}, timeout=120)["claude"]
            ids = [m["id"] for m in claude["models"]]
            if args.model not in ids:
                raise Abort(f"{args.model!r} is not listed; Claude Code lists {ids}")
            return f"claude == connected; lists {ids}"

        def devops(prompt):
            mark = log.stat().st_size if log.exists() else 0
            receipt = trial.api("ops/runs", {"prompt": prompt, "request_id": str(uuid.uuid4()), "choice": lead})
            deadline = time.monotonic() + args.timeout
            while time.monotonic() < deadline:
                chat = trial.api("ops?conversation_id=" + receipt["conversation_id"])
                turn = next(t for t in chat["turns"] if t["id"] == receipt["id"])
                if turn["status"] not in ("queued", "running"):
                    break
                time.sleep(1)
            else:
                raise Fail("the DevOps turn did not finish")
            listed, used = stream_summary(log, mark)
            S.setdefault("devops", []).append((prompt, turn, listed, used))
            if turn["status"] != "complete":
                raise Fail(f"status {turn['status']}: {ls.failure_message(turn)!r}")
            if "mcp__subfloor__subfloor_docs" not in listed:
                raise Fail(f"init did not list subfloor_docs: {listed}")
            return turn, listed, used

        def supplied():
            turn, listed, used = devops(SETUP)
            if FIRST_RUN not in turn["answer"] and "mcp__subfloor__subfloor_docs" not in used:
                raise Fail(f"neither the supplied guide link nor a lookup: {ls.short(turn['answer'])!r}")
            return f"init listed {listed}; tool uses {used or 'none (answered from the supplied excerpt)'}"

        def bare():
            turn, listed, used = devops(BARE)
            if "mcp__subfloor__subfloor_docs" not in used:
                raise Fail(f"no subfloor_docs call; tool uses {used}")
            return f"tool uses {used}"

        def restart():
            # The research sandbox runs the CLI binary itself, so (b) needs the real CLI.
            result = trial.command("stop", timeout=240)
            if result.returncode:
                raise Abort("trial stop failed: " + result.stdout[-300:])
            trial.env["SF_CLAUDE"] = real
            trial.start()
            leads = {x["id"]: x for x in trial.api("research/leads")["leads"]}
            if not leads["sonnet"]["available"]:
                raise Abort(f"Sonnet cannot research here: {leads['sonnet']['reason']!r}")
            picked = trial.api("research/leads", {"choice": {"lead": "sonnet", "effort": EFFORT}}, method="PUT")
            if picked.get("selected") != "sonnet":
                raise Abort("the Sonnet research lead was not accepted")
            return f"trial restarted on {real}; research lead Sonnet at {EFFORT}"

        def research():
            repo = directory / "notes-repo"
            ls.git_repo(repo, {"README.md": "Notes.\n"})
            pid = trial.api("projects", {"path": str(repo), "verify": "true"})["id"]
            run = trial.run(pid, "ask", RESEARCH, {**lead, "workload": "question"})
            S["research"] = run
            if run["status"] != "complete":
                raise Fail(f"status {run['status']}: {ls.failure_message(run)!r}")
            started = run.get("research") or []
            if not started:
                raise Fail(f"the lead started no research: {ls.short(run['answer'])!r}")
            key = trial.sql(f"SELECT request_key FROM research_runs WHERE parent_run_id='{run['id']}' LIMIT 1")
            numbers = [f"#{r['number']}" for r in started]
            cited = any(n in run["answer"] for n in numbers) or bool(re.search(r"\[\d+\]|https?://", run["answer"]))
            if not cited:
                raise Fail(f"the answer cites neither the run nor its sources: {ls.short(run['answer'])!r}")
            return (f"research {[(r['number'], r['status'], r['searches'], r['fetches']) for r in started]}; "
                    f"started by tool call {key or '(psql unavailable)'}")

        rep.step("1 start trial", start)
        rep.step("2 connections and model list", connections)
        rep.step("3a (a) DevOps: Walk me through setup. $subfloor-docs first run", supplied)
        rep.step("3b (a) DevOps: Walk me through setup. (manual only in the tool)", bare)
        if not args.devops_only:
            rep.step("4 restart on the real CLI, Sonnet research lead", restart)
            rep.step("5 (b) Ask researches and cites its report", research)
    except Abort:
        pass
    finally:
        trial.close(rep)
    print("\n--- transcript summary ---")
    for prompt, turn, listed, used in S.get("devops", []):
        print(f"(a) DevOps {prompt!r} [{turn['status']}] tools listed {listed}; tool uses {used}")
        print("    " + "\n    ".join(line for line in turn["answer"].splitlines()[:8] if line.strip()))
    if "research" in S:
        run = S["research"]
        print(f"(b) Ask [{run['status']}] research {[(r['number'], r['status']) for r in run.get('research') or []]}")
        print("    " + "\n    ".join(run["answer"].splitlines()[:4]))
    verdict = "FAILED" if rep.failed else "passed"
    print(f"{'✗' if rep.failed else '✓'} live Claude lead tools check {verdict} "
          f"({rep.failed} failing step{'s' * (rep.failed != 1)}, {round(time.monotonic() - began)}s)", flush=True)
    return rep.failed


def main(args):
    if args.lead_tools:
        return lead_tools(args)
    root = Path(args.root).resolve()
    rep = ls.Report()
    directory = ls.short_tempdir()
    port = args.port or ls.free_port()
    trial = ls.Trial(root, port, directory, keep=args.keep, timeout=args.timeout)
    selection = {"provider": "claude", "workload": "quick", "model": args.model, "effort": EFFORT}
    S = {}
    began = time.monotonic()
    print(f"Live Claude check. Checkout {root}, trial port {port}, model {args.model}"
          f"{', strict' if args.strict else ''}", flush=True)
    try:
        def start():
            trial.start()
            return f"trial running on 127.0.0.1:{port} (state {trial.state})"

        def connections():
            status = trial.api("connections").get("claude")
            if status != "connected":
                raise Abort(f"Claude is '{status}'. Sign in with `claude auth login` and run this again.")
            return "claude == connected"

        def project():
            repo = directory / "calculator-repo"
            ls.git_repo(repo, {"calculator.py": ls.CALCULATOR})
            S["pid"] = trial.api("projects", {"path": str(repo), "verify": ls.CHECK})["id"]
            return f"project {S['pid'][:8]} at {repo}"

        def listed():
            # The picker's source: what each CLI lists, read without a model turn.
            data = trial.api("models/available")
            claude, codex = data["claude"], data["codex"]
            if claude["status"] != "live" or not claude["models"]:
                raise Fail(f"Claude Code list is {claude['status']}: {claude['reason']!r}")
            ids = [m["id"] for m in claude["models"]]
            if args.model not in ids:
                raise Fail(f"{args.model!r} is not listed; Claude Code lists {ids}")
            efforts = next(m for m in claude["models"] if m["id"] == args.model).get("efforts") or [EFFORT]
            if EFFORT not in efforts:
                raise Fail(f"{args.model} does not list effort {EFFORT}: {efforts}")
            default = (claude["default"] or {}).get("label", "none")
            names = ", ".join(m["label"] for m in claude["models"])
            return (f"Claude Code lists {names} (default {default!r}); Codex {codex['status']} with "
                    f"{len(codex['models'])} models; the Ask uses listed id {args.model!r}")

        def ask():
            run = trial.run(S["pid"], "ask", "Does add() add or subtract? Answer in one word.", selection)
            S["conv"], S["ask"] = run["_conversation"], run
            if run["status"] != "complete":
                raise Fail(f"status {run['status']}: {ls.failure_message(run)!r}")
            if "subtract" not in run["answer"].lower():
                raise Fail(f"answer does not mention subtract: {ls.short(run['answer'])!r}")
            return f"answer {ls.short(run['answer'], 80)!r} in {run['_seconds']}s, model {run['model']}"

        def build():
            prompt = "Fix add() so it adds."
            run = trial.run(S["pid"], "build", prompt, selection, S["conv"])
            S["build"] = run
            if run["status"] not in ("verified", "complete"):
                raise Fail(f"status {run['status']}: {ls.failure_message(run)!r}")
            ls.patch_of(trial, run)
            return (f"status {run['status']} ({run['progress']!r}) in {run['_seconds']}s, "
                    f"patch contains '+    return a + b'")

        def follow_up():
            run = trial.run(S["pid"], "ask", "What does add(2, 3) return now? Answer with the number only.",
                            selection, S["conv"])
            S["follow"] = run
            if run["status"] != "complete":
                raise Fail(f"status {run['status']}: {ls.failure_message(run)!r}")
            if not run["answer"].strip():
                raise Fail("empty answer")
            sess = trial.session(run["id"])
            S["follow_session"] = sess
            built = trial.session(S["build"]["id"])
            first = trial.session(S["ask"]["id"])
            if sess is None:
                return f"answer {ls.short(run['answer'], 60)!r}; session ids need psql, which is not installed"
            # An Ask after a Build has a different access scope, so a fresh native session is expected.
            kind = "reused" if sess in (built, first) else "new native session (scope changed after Build)"
            return (f"answer {ls.short(run['answer'], 60)!r}; resumed={run['context_stats']['resumed']}, "
                    f"{kind}; sessions ask {first[:8]} build {built[:8]} follow-up {sess[:8]} (read via psql on "
                    f"the trial socket; the API hides them)")

        def resume():
            run = trial.run(S["pid"], "ask", "Repeat your previous answer, nothing else.", selection, S["conv"])
            if run["status"] != "complete":
                raise Fail(f"status {run['status']}: {ls.failure_message(run)!r}")
            sess = trial.session(run["id"])
            resumed = run["context_stats"]["resumed"]
            if not resumed:
                raise Fail(f"context_stats.resumed is False (session {str(sess)[:8]}); the native session was not reused")
            if sess is not None and sess != S["follow_session"]:
                raise Fail(f"session changed {S['follow_session'][:8]} -> {sess[:8]} although resumed=True")
            where = "session ids via psql on the trial socket" if sess is not None else "psql unavailable, used context_stats only"
            return f"resumed=True, native session {str(sess)[:8] or 'n/a'} reused ({where})"

        def bogus():
            run = trial.run(S["pid"], "ask", "Say hi.", {**selection, "model": "claude-nonexistent-9"})
            if run["status"] != "failed":
                raise Fail(f"expected a failed run, got {run['status']}: {ls.short(run['answer'])!r}")
            message = ls.failure_message(run)
            if GENERIC in message:
                if args.strict:
                    raise Fail(f"user-visible failure is only the generic {message!r}")
                return f"run failed; user-visible message: {message!r} [generic; --strict would fail]"
            return f"run failed; user-visible message: {message!r}"

        def usage():
            windows = [w for w in trial.api("models")["cache"]["data"]["windows"] if w["provider"] == "claude"]
            stored = trial.sql("SELECT count(*) FROM rate_windows WHERE provider='claude'")
            seen = [r["usage"] for r in trial.api("models")["recent"] if r["provider"] == "claude" and r["usage"]]
            tokens = ", ".join(f"{k} {sum(u[k] or 0 for u in seen)}"
                               for k in ("input_tokens", "cached_input_tokens", "output_tokens"))
            found = len(windows) + int(stored or 0)
            summary = f"{len(seen)} usage rows ({tokens}); rate windows via API {len(windows)}, in table {stored or 'n/a'}"
            if found:
                return "rate/limit reading recorded: " + summary
            if args.strict:
                raise Fail("no Claude rate/limit reading recorded: " + summary)
            return "NO rate/limit reading recorded [report only; --strict would fail]: " + summary

        rep.step("1 start trial", start)
        rep.step("2 connections", connections)
        rep.step("2b listed models", listed)
        rep.step("3 add project", project)
        rep.step("4 ask", ask)
        if args.listed:
            pass
        elif "conv" not in S:
            rep.bad("5-6 build and follow-ups skipped: the first Ask did not create a conversation")
        else:
            rep.step("5 build", build)
            if "build" in S:
                rep.step("6a follow-up ask after build", follow_up)
                if "follow_session" in S:
                    rep.step("6b second follow-up reuses native session", resume)
        if not args.listed:
            rep.step("7 error surfacing (bogus model)", bogus)
            rep.step("8 usage reading", usage)
    except Abort:
        pass
    finally:
        trial.close(rep)
    verdict = "FAILED" if rep.failed else "passed"
    print(f"{'✗' if rep.failed else '✓'} live Claude check {verdict} "
          f"({rep.failed} failing step{'s' * (rep.failed != 1)}, {round(time.monotonic() - began)}s)", flush=True)
    return rep.failed


if __name__ == "__main__":
    here = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--root", default=str(here), help="built checkout to test (default: this one)")
    parser.add_argument("--port", type=int, help="trial port (default: a free one)")
    parser.add_argument("--strict", action="store_true", help="fail on generic errors and missing usage readings")
    parser.add_argument("--keep", action="store_true", help="leave the trial running")
    parser.add_argument("--model", default="haiku")
    parser.add_argument("--timeout", type=int, default=240, help="seconds to wait for each run")
    parser.add_argument("--listed", action="store_true", help="only the model lists and one Ask")
    parser.add_argument("--lead-tools", action="store_true",
                        help="only the daemon lead tools: a DevOps docs lookup and an Ask that researches")
    parser.add_argument("--devops-only", action="store_true", help="with --lead-tools, stop after the DevOps turns")
    sys.exit(ls.run_script(main, parser.parse_args()))
