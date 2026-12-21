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
Exit status: 0 all steps passed, 1 a step failed.
"""
import argparse
import sys
import time
from pathlib import Path

import live_support as ls
from live_support import Fail, Abort

GENERIC = "exited unsuccessfully"
EFFORT = "low"


def main(args):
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
    sys.exit(ls.run_script(main, parser.parse_args()))
