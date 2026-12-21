#!/usr/bin/env python3
"""Opt-in LIVE research check: one native research run on Claude Code (Sonnet) through
the real research sandbox and egress proxy, on the operator's signed-in Claude Code.

Every other research test uses fake harnesses. This one starts a disposable trial server
(`scripts/subfloor trial ...`, own state, database and port), picks Sonnet at low effort
as the research lead, keeps the web setting Native and runs ONE research run with a
neutral public question. It costs one short Sonnet research turn of your Claude usage
(a few searches and page reads). It never touches the ordinary installation or its port.

    python3 tests/live_research.py [--root CHECKOUT] [--port N] [--dir DIR] [--keep]
                                   [--effort low] [--question TEXT] [--timeout SECONDS]

--root      built checkout to test (target/debug/subfloord and web/dist/<version> must exist).
--dir       XDG_STATE_HOME for the trial (default: a fresh short temporary directory).
--keep      leave the trial running (and its state) and print how to stop it.
Prints the report's first 25 lines, the sources, the egress host audit and the counts.
Fails unless the run counted at least one page read and at least one source was observed
by the host (not only reported by the model).
Exit status: 0 all steps passed, 1 a step failed.
"""
import argparse
import json
import sys
import time
from pathlib import Path

import live_support as ls
from live_support import Abort, Fail

# www.postgresql.org is on Claude Code's built-in WebFetch list: without the research
# run's ask rule its pages are read with no permission request, uncounted.
QUESTION = ("What is the current stable version of PostgreSQL and when was it released? "
            "Read www.postgresql.org to confirm. Answer briefly.")


def main(args):
    root = Path(args.root).resolve()
    rep = ls.Report()
    directory = Path(args.dir).resolve() if args.dir else ls.short_tempdir()
    directory.mkdir(parents=True, exist_ok=True)
    port = args.port or ls.free_port()
    trial = ls.Trial(root, port, directory, keep=args.keep, timeout=args.timeout)
    S = {}
    began = time.monotonic()
    print(f"Live research check. Checkout {root}, trial port {port}, Sonnet at {args.effort}", flush=True)
    try:
        def start():
            trial.start()
            return f"trial running on 127.0.0.1:{port} (state {trial.state})"

        def connected():
            status = trial.api("connections").get("claude")
            if status != "connected":
                raise Abort(f"Claude is '{status}'. Sign in with `claude auth login` and run this again.")
            return "claude == connected"

        def lead():
            trial.api("models/available", {"provider": "claude"}, timeout=120)
            web = trial.api("research/settings")
            if web.get("backend") != "native":
                raise Abort(f"the trial's web setting is {web.get('backend')!r}, not native")
            leads = {x["id"]: x for x in trial.api("research/leads")["leads"]}
            sonnet = leads["sonnet"]
            if not sonnet["available"]:
                raise Abort(f"Sonnet cannot research here: {sonnet['reason']!r}")
            picked = trial.api("research/leads", {"choice": {"lead": "sonnet", "effort": args.effort}},
                               method="PUT")
            if picked.get("selected") != "sonnet":
                raise Abort(f"the pick was not accepted: {ls.short(json.dumps(picked))}")
            return f"Sonnet listed as {sonnet['model']!r} → {sonnet['resolved']!r}; picked at effort {args.effort}"

        def research():
            run = trial.api("research", {"question": args.question})
            deadline = time.monotonic() + args.timeout
            while time.monotonic() < deadline:
                run = trial.api(f"research/{run['id']}?wait=45", timeout=60)
                if run["status"] not in ("queued", "running"):
                    break
            else:
                trial.api(f"research/{run['id']}/cancel", {})
                raise Fail(f"research #{run['number']} did not finish within {args.timeout}s")
            S["run"] = run
            if run["status"] != "complete":
                raise Fail(f"status {run['status']}: {run.get('message')!r}")
            if run["mode"] != "native" or run["lead"]["provider"] != "claude":
                raise Fail(f"unexpected mode or lead: {run['mode']} {run['lead']}")
            return (f"research #{run['number']} complete; lead {run['lead']}; counts {run['counts']}; "
                    f"tokens {run['tokens']}")

        def audit():
            run = S["run"]
            hosts = run["hosts"]
            if not run["counts"]["egress_bytes"] or not hosts:
                raise Fail(f"no egress recorded: {run['counts']} {hosts}")
            if not any(h.endswith("anthropic.com") for h in hosts):
                raise Fail(f"the API traffic did not go through the egress proxy: {hosts}")
            bad = [h for h in hosts if h.split(":")[0] in ("127.0.0.1", "localhost") or h.endswith(".ts.net")]
            if bad:
                raise Fail(f"local destinations in the egress audit: {bad}")
            return f"{len(hosts)} egress hosts, {run['counts']['egress_bytes']} bytes"

        def counted():
            run = S["run"]
            sources = run.get("sources", [])
            if run["counts"]["fetches"] < 1:
                raise Fail(f"no page read was counted: {run['counts']}")
            if not any(s["read"] or s["observed"] for s in sources):
                raise Fail("every source is only reported by the model")
            reads = sum(1 for c in run.get("calls", []) if c["tool"] == "WebFetch")
            unasked = sum(1 for c in run.get("calls", []) if c["status"] == "unasked")
            return (f"{run['counts']['fetches']} page reads counted ({reads} WebFetch calls, {unasked} without "
                    f"a permission request); {sum(1 for s in sources if s['read'] or s['observed'])} of "
                    f"{len(sources)} sources observed by the host")

        rep.step("1 start trial", start)
        rep.step("2 connections", connected)
        rep.step("3 Sonnet as the research lead", lead)
        rep.step("4 native research run", research)
        if "run" in S:
            rep.step("5 egress audit", audit)
            rep.step("6 web calls counted", counted)
            run = S["run"]
            print("\n--- report (first 25 lines) ---")
            print("\n".join((run.get("report") or "").splitlines()[:25]))
            print("\n--- sources ---")
            for s in run.get("sources", []):
                tag = "read" if s["read"] else ("observed" if s["observed"] else "reported by the model")
                print(f"{s['n']}. {s['title']} {s['url']} [{tag}]")
            print("\n--- calls (queries, URLs, egress) ---")
            for c in run.get("calls", []):
                extra = f" {c['bytes']} bytes" if c.get("bytes") is not None else ""
                print(f"{c['tool']} {c['status']} {c['target']}{extra}")
            print("\n--- hosts ---")
            print(", ".join(run.get("hosts", [])))
            print(f"\n--- counts --- {run['counts']} tokens {run['tokens']}")
    except Abort:
        pass
    finally:
        trial.close(rep)
    verdict = "FAILED" if rep.failed else "passed"
    print(f"{'✗' if rep.failed else '✓'} live research check {verdict} "
          f"({rep.failed} failing step{'s' * (rep.failed != 1)}, {round(time.monotonic() - began)}s)", flush=True)
    return rep.failed


if __name__ == "__main__":
    here = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--root", default=str(here), help="built checkout to test (default: this one)")
    parser.add_argument("--port", type=int, help="trial port (default: a free one)")
    parser.add_argument("--dir", help="XDG_STATE_HOME for the trial (default: a fresh temporary directory)")
    parser.add_argument("--keep", action="store_true", help="leave the trial running")
    parser.add_argument("--effort", default="low")
    parser.add_argument("--question", default=QUESTION)
    parser.add_argument("--timeout", type=int, default=900, help="seconds to wait for the research run")
    sys.exit(ls.run_script(main, parser.parse_args()))
