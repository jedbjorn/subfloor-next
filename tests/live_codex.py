#!/usr/bin/env python3
"""Opt-in LIVE check: a restricted Codex run calls a Subfloor dynamic tool for real.

Every other Codex test uses scripted model replies. Current Codex catalog models call
every tool through the code-mode host, so a launch setting can silently leave the guide,
helper and review tools unreachable while runs still "complete". This starts a disposable
trial server (own state, database and port), sends one private DevOps request per model
and requires the exact guide link that only the subfloor_docs tool returns. DevOps runs
without a checkout, shell or delegation. Each model costs one short Codex turn.

    python3 tests/live_codex.py [--root CHECKOUT] [--port N] [--state DIR] [--keep]
                                [--model ID ...] [--timeout SECONDS]

--model   listed Codex model id (repeatable). Default: the newest listed Sol and Luna.
--state   XDG_STATE_HOME for the trial (default: a fresh short temporary directory).
Exit status: 0 all steps passed, 1 a step failed.
"""
import argparse
import re
import sys
import time
import uuid
from pathlib import Path

import live_support as ls
from live_support import Fail, Abort

QUERY = "CLI jobs"
ANCHOR = "#start-a-job"
# Worded so the host adds no guide excerpt of its own (src/doc_context.rs):
# only a subfloor_docs call can return this link.
PROMPT = (f"Call your documentation lookup tool once with the query '{QUERY}'. "
          "Reply with only the first URL it returns, as plain text without Markdown.")


def newest(ids, family):
    """The highest listed version of one family, e.g. gpt-6.2-sol over gpt-6-sol."""
    found = []
    for model in ids:
        match = re.fullmatch(rf"gpt-(\d+(?:\.\d+)*)-{family}", model)
        if match:
            found.append((tuple(int(p) for p in match[1].split(".")), model))
    return max(found)[1] if found else None


def main(args):
    root = Path(args.root).resolve()
    rep = ls.Report()
    directory = Path(args.state).resolve() if args.state else ls.short_tempdir()
    directory.mkdir(mode=0o700, parents=True, exist_ok=True)
    port = args.port or ls.free_port()
    trial = ls.Trial(root, port, directory, keep=args.keep, timeout=args.timeout)
    S = {}
    began = time.monotonic()
    print(f"Live Codex tool check. Checkout {root}, trial port {port}", flush=True)
    try:
        def start():
            trial.start()
            return f"trial running on 127.0.0.1:{port} (state {trial.state})"

        def connections():
            status = trial.api("connections").get("codex")
            if status != "connected":
                raise Abort(f"Codex is '{status}'. Sign in with `codex login` and run this again.")
            return "codex == connected"

        def listed():
            codex = trial.api("models/available")["codex"]
            ids = [m["id"] for m in codex["models"]]
            if codex["status"] != "live" or not ids:
                raise Fail(f"Codex list is {codex['status']}: {codex.get('reason')!r}")
            chosen = args.model or [m for m in (newest(ids, "sol"), newest(ids, "luna")) if m]
            missing = [m for m in chosen if m not in ids]
            if missing or not chosen:
                raise Fail(f"{missing or 'no Sol or Luna model'} not listed; Codex lists {ids}")
            S["models"] = chosen
            return f"Codex lists {', '.join(ids)}; checking {', '.join(chosen)}"

        def expected():
            result = trial.command("cli", "docs", QUERY, timeout=60)
            link = re.search(r"https?://\S+?" + re.escape(ANCHOR), result.stdout)
            if result.returncode or not link:
                raise Fail("sf docs did not return the section: " + ls.short(result.stdout, 300))
            S["link"] = link[0]
            return f"the guide lookup for {QUERY!r} returns {S['link']}"

        def ops(model):
            def step():
                request = str(uuid.uuid4())
                receipt = trial.api("ops/runs", {"prompt": PROMPT, "request_id": request,
                                                 "choice": {"provider": "codex", "model": model, "effort": "low"}})
                deadline = time.monotonic() + args.timeout
                while time.monotonic() < deadline:
                    turns = trial.api("ops?conversation_id=" + receipt["conversation_id"])["turns"]
                    row, = (t for t in turns if t["request_id"] == request)
                    if row["status"] not in ("queued", "running"):
                        break
                    time.sleep(0.5)
                else:
                    raise Fail(f"no answer within {args.timeout}s")
                if row["status"] != "complete":
                    raise Fail(f"status {row['status']}: {row['progress']!r} {ls.short(row['answer'], 300)!r}")
                if row["context_stats"].get("docs"):
                    raise Fail("the host added a guide excerpt, so this run cannot show a tool call")
                if S["link"] not in row["answer"]:
                    raise Fail(f"answer lacks {S['link']}, so subfloor_docs was not used: "
                               f"{ls.short(row['answer'], 300)!r}")
                return f"{row['model']} returned {S['link']}"
            return step

        rep.step("1 start trial", start)
        rep.step("2 connections", connections)
        rep.step("3 listed models", listed)
        rep.step("4 expected guide link", expected)
        for n, model in enumerate(S.get("models", []), start=1):
            rep.step(f"5.{n} restricted DevOps run on {model} calls subfloor_docs", ops(model))
    except Abort:
        pass
    finally:
        trial.close(rep)
    verdict = "FAILED" if rep.failed else "passed"
    print(f"{'✗' if rep.failed else '✓'} live Codex tool check {verdict} "
          f"({rep.failed} failing step{'s' * (rep.failed != 1)}, {round(time.monotonic() - began)}s)", flush=True)
    return rep.failed


if __name__ == "__main__":
    here = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--root", default=str(here), help="built checkout to test (default: this one)")
    parser.add_argument("--port", type=int, help="trial port (default: a free one)")
    parser.add_argument("--state", help="XDG_STATE_HOME for the trial (default: a fresh temporary directory)")
    parser.add_argument("--keep", action="store_true", help="leave the trial running")
    parser.add_argument("--model", action="append", help="listed Codex model id (repeatable)")
    parser.add_argument("--timeout", type=int, default=240, help="seconds to wait for each run")
    sys.exit(ls.run_script(main, parser.parse_args()))
