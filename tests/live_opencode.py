#!/usr/bin/env python3
"""Opt-in LIVE smoke test: the real Subfloor daemon driving the real OpenCode CLI.

OpenCode is opt-in in Subfloor: SF_OPENCODE names the executable and the server owner's token
vault holds the provider key and model list (see docs/models.md "Configure OpenCode"). OpenCode
itself only ever sees a per-run token for the vault key proxy. This script starts a disposable
trial server, stores the key in the TRIAL's vault through `sf vault add` on stdin, runs a few
small turns against the provider you supply and deletes everything afterwards. It never reads
your own OpenCode or Subfloor configuration.

Inputs come only from the environment, never from arguments or files:
    SF_LIVE_OPENCODE_KEY        required. Unset -> prints SKIP and exits 0.
    SF_LIVE_OPENCODE_PROVIDER   default ollama-cloud
    SF_LIVE_OPENCODE_BASE_URL   default https://ollama.com/v1
    SF_LIVE_OPENCODE_MODEL      default ollama-cloud/gpt-oss:20b  (full provider/model id)

    python3 tests/live_opencode.py [--root CHECKOUT] [--port N] [--strict] [--keep]
                                   [--opencode PATH] [--timeout SECONDS] [--fake] [--selftest]

--opencode  absolute path of the executable (default: $SF_OPENCODE, `opencode` on PATH,
            then ~/.opencode/bin/opencode).
--strict    also require a specific rejected-key diagnostic, matching native session
            handles and positive reported cache reads for the exact resumed lead.
            This smoke test has no passage/control pair. It cannot prove a cache hit.
--fake      exercise this script's control flow against the repository's fake ACP child
            (tests/opencode_acp.py) with a dummy key. No provider and no network are used.
--selftest  only unit-check the input rules, leak scan and usage validation.
Exit status: 0 all steps passed (or SKIP), 1 a step failed.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import stat
import subprocess
import sys
import time
import urllib.parse
import uuid

import live_support as ls
from live_support import Fail, Abort

GENERIC = "Check the key and model"
FAKE = {"provider": "demo", "base_url": "http://127.0.0.1:12345/v1", "key": "demo-fixture-private",
        "model": "demo/office-8107"}
BAD_KEY = "sk-invalid-0000000000000000"
BAD_FAKE_KEY = "demo-rejected-0000"
# Built-in vault kinds and their canonical bases (src/vault/providers.rs).
BUILTIN = {"openai": "https://api.openai.com/v1", "anthropic": "https://api.anthropic.com/v1",
           "deepseek": "https://api.deepseek.com", "ollama-cloud": "https://ollama.com/v1"}


# --- input rules, mirrored from src/runner/opencode/profile.rs and src/vault ---------------
def valid_model(identifier):
    provider, slash, model = identifier.partition("/")
    if not slash or len(identifier) > 128 or len(provider) > 32 or not provider:
        return False
    if not ("a" <= provider[0] <= "z"):
        return False
    if not all(("a" <= c <= "z") or ("0" <= c <= "9") or c == "-" for c in provider):
        return False
    for segment in model.split("/"):
        if not segment or not (segment[0].isascii() and segment[0].isalnum()):
            return False
        if not all((c.isascii() and c.isalnum()) or c in "-_.:" for c in segment):
            return False
    return True


def valid_endpoint(raw):
    try:
        url = urllib.parse.urlsplit(raw)
        host = url.hostname
    except ValueError:
        return False
    if not raw.isascii() or any(c in raw for c in "{}\\?#") or any(c.isspace() or ord(c) < 32 for c in raw):
        return False
    if url.username is not None or url.password is not None or not host:
        return False
    return url.scheme == "https" or (url.scheme == "http" and host in ("localhost", "127.0.0.1", "::1"))


def valid_account(provider, base_url, key, models):
    """Return the first rule broken, or None. `models` are the bare ids, as stored on the entry."""
    if not valid_endpoint(base_url):
        return "base_url must be https (or http on loopback) without credentials, query or fragment"
    if not 8 <= len(key) <= 8192 or not all(33 <= ord(c) <= 126 for c in key):
        return "the key must be 8-8192 printable ASCII characters"
    if len(provider) > 32 or "/" in provider or not models:
        return "provider must be up to 32 characters without '/', and models must not be empty"
    for name in models:
        if not valid_model(f"{provider}/{name}"):
            return f"model id {provider}/{name} breaks the provider/model rules"
    return None


def vault_entry(provider, base_url):
    """`sf vault add` arguments: a built-in kind at its own base, else openai-compatible."""
    if BUILTIN.get(provider, "").rstrip("/") == base_url.rstrip("/"):
        return ["--kind", provider]
    return ["--kind", "openai-compatible", "--alias", provider, "--base-url", base_url]


def resumed_usage(trial, run, model, strict):
    """One exact lead only. The recent list has no run IDs and may mix chats.
    OpenCode reports uncached input and cached reads separately. One ledger
    row can cover several requests, so even positive reads are not hit proof."""
    if not run or not run["context_stats"]["resumed"]:
        raise Fail("no resumed turn to measure")
    if any(run.get(key) for key in ("inputs", "research", "jobs")) or (run.get("mixed_helpers") or {}).get("calls"):
        raise Fail("mixed turn, cache reads unverified")
    rid = uuid.UUID(run["id"])
    result = trial.sql(f"""SELECT coalesce(json_agg(json_build_object(
        'lead',u.step='lead' AND u.part='' AND u.route IS NULL AND r.provider='opencode'
            AND r.kind='ask' AND r.status='complete' AND NOT r.native_compacted AND r.model=u.model,
        'model',u.model,'input',u.input_tokens,'cached',u.cached_input_tokens,'output',u.output_tokens)), '[]')
        FROM model_usage u JOIN runs r ON r.id=u.run_id WHERE u.run_id='{rid}'""")
    if result is None and not strict:
        return "Exact usage unavailable without psql. Cache reads unverified."
    rows = json.loads(result or "[]")
    if len(rows) != 1 or rows[0]["lead"] is not True or rows[0]["model"] != model:
        raise Fail("missing, ambiguous or mismatched lead usage")
    used = rows[0]
    counts = [used[k] for k in ("input", "cached", "output")]
    if any(n is not None and (type(n) is not int or n < 0) for n in counts):
        raise Fail("invalid reported token counts")
    if strict and None in counts:
        raise Fail("incomplete lead usage, cache reads unverified")
    if strict and used["cached"] == 0:
        raise Fail("zero cached input tokens, cache miss")
    show = lambda n: "unknown" if n is None else str(n)
    return (f"Resumed lead on {model}. Uncached input {show(used['input'])}, cached input "
            f"{show(used['cached'])}, output {show(used['output'])}. " +
            ("Cache miss." if used["cached"] == 0 else "Passage reuse unverified."))


def selftest():
    for good in ("demo/office-8107", "my-team/api/name:v1.2", "ollama-cloud/gpt-oss:20b"):
        assert valid_model(good), good
    for bad in ("demo", "/x", "Cloud/x", "demo/@", "demo//x", "demo/../m", "demo/x y", "-flag/a"):
        assert not valid_model(bad), bad
    for good in ("https://example.test/v1", "http://127.0.0.1:8123/v1", "http://[::1]:8020", "https://ollama.com/v1"):
        assert valid_endpoint(good), good
    for bad in ("http://cloud.example/v1", "https://key@cloud.example", "file:///a", "https://a/{env:key}",
                "https://a/b?key"):
        assert not valid_endpoint(bad), bad
    assert valid_account("ollama-cloud", "https://ollama.com/v1", "k" * 8, ["gpt-oss:20b"]) is None
    assert valid_account("ollama-cloud", "https://ollama.com/v1", "short", ["gpt-oss:20b"])
    assert valid_account("ollama-cloud", "https://ollama.com/v1", "key with space", ["gpt-oss:20b"])
    assert valid_account("a/b", "https://ollama.com/v1", "k" * 8, ["x"])
    assert valid_account("demo", "https://ollama.com/v1", "k" * 8, [])
    assert vault_entry("ollama-cloud", "https://ollama.com/v1/") == ["--kind", "ollama-cloud"]
    assert vault_entry("openai", "https://proxy.example.test/v1")[1] == "openai-compatible"
    import tempfile
    with tempfile.TemporaryDirectory() as tmp:
        state = Path(tmp)
        (state / "elsewhere").write_text("log: secret-value leaked")
        assert leaks("secret-value", [state]) == [state / "elsewhere"]
        (state / "elsewhere").write_text("clean")
        assert leaks("secret-value", [state]) == []
    print("✓ Input rules match profile.rs and the vault; leak scan finds a planted key")
    run = {"id": str(uuid.uuid4()), "context_stats": {"resumed": True}}
    row = {"lead": True, "model": FAKE["model"], "input": 41, "cached": 500, "output": 7}
    class Fixture:
        def sql(self, stmt):
            assert f"WHERE u.run_id='{run['id']}'" in stmt
            return json.dumps(self.rows)
    trial = Fixture()
    trial.rows = [row]
    report = resumed_usage(trial, run, FAKE["model"], True)
    assert "cached input 500" in report and "unverified" in report
    for trial.rows in ([], [row, row], [{**row, "lead": False}], [{**row, "model": "other"}],
                       [{**row, "cached": None}], [{**row, "cached": 0}]):
        try:
            resumed_usage(trial, run, FAKE["model"], True)
        except Fail:
            continue
        raise AssertionError("ambiguous or missing usage passed")
    assert "Cache miss" in resumed_usage(trial, run, FAKE["model"], False)
    print("✓ The exact resumed lead excludes mixed, missing, mismatched and zero cache evidence")


# --- leak scan: the key may appear in no file at all (the vault stores ciphertext) ----------
def leaks(key, roots):
    """Paths (not contents) of regular files that contain `key`."""
    needle = key.encode()
    hits = []
    for top in roots:
        for base, dirs, files in os.walk(top):
            for name in files:
                path = Path(base, name)
                try:
                    if not stat.S_ISREG(path.lstat().st_mode):
                        continue
                    tail = b""
                    with open(path, "rb") as handle:
                        while True:
                            chunk = handle.read(1 << 20)
                            if not chunk:
                                break
                            if needle in tail + chunk:
                                hits.append(path)
                                break
                            tail = (tail + chunk)[-len(needle):]
                except OSError:
                    continue
    return hits


def find_opencode(explicit):
    for candidate in (explicit, os.environ.get("SF_OPENCODE"), shutil.which("opencode"),
                      str(Path.home() / ".opencode/bin/opencode")):
        if candidate and Path(candidate).is_file():
            return Path(candidate).resolve()
    return None


def main(args):
    if args.selftest:
        selftest()
        return 0
    key = FAKE["key"] if args.fake else os.environ.get("SF_LIVE_OPENCODE_KEY", "")
    if not key:
        print("SKIP: set SF_LIVE_OPENCODE_KEY (and optionally SF_LIVE_OPENCODE_PROVIDER, "
              "SF_LIVE_OPENCODE_BASE_URL, SF_LIVE_OPENCODE_MODEL) to run the live OpenCode check.")
        return 0
    if args.fake:
        provider, base_url, model = FAKE["provider"], FAKE["base_url"], FAKE["model"]
    else:
        provider = os.environ.get("SF_LIVE_OPENCODE_PROVIDER", "ollama-cloud")
        base_url = os.environ.get("SF_LIVE_OPENCODE_BASE_URL", "https://ollama.com/v1")
        model = os.environ.get("SF_LIVE_OPENCODE_MODEL", f"{provider}/gpt-oss:20b")
        if "/" not in model:  # tolerate a bare model name
            model = f"{provider}/{model}"
    rep = ls.Report([key, BAD_KEY])
    if not model.startswith(provider + "/"):
        print(f"✗ SF_LIVE_OPENCODE_MODEL '{model}' must start with the provider '{provider}/'")
        return 1
    bare = model[len(provider) + 1:]
    problem = valid_account(provider, base_url, key, [bare])
    if problem:
        print("✗ " + problem)
        return 1

    root = Path(args.root).resolve()
    directory = ls.short_tempdir()
    port = args.port or ls.free_port()
    if args.fake:
        binary = directory / "fixture-opencode"
        binary.write_bytes((Path(__file__).with_name("opencode_acp.py")).read_bytes())
        binary.chmod(0o700)
    else:
        binary = find_opencode(args.opencode)
        if not binary:
            shutil.rmtree(directory, ignore_errors=True)
            print("✗ OpenCode executable not found. Pass --opencode PATH or set SF_OPENCODE.")
            return 1
        if binary.stat().st_mode & 0o022 or not binary.stat().st_mode & 0o111:
            shutil.rmtree(directory, ignore_errors=True)
            print(f"✗ {binary} must be executable and not group/world writable (the daemon refuses it otherwise).")
            return 1
    trial = ls.Trial(root, port, directory, extra_env={"SF_OPENCODE": str(binary)}, keep=args.keep,
                     timeout=args.timeout)
    selection = {"provider": "opencode", "workload": "quick", "model": model}
    S = {}
    began = time.monotonic()
    print(f"Live OpenCode check{' (FAKE ACP child, no provider)' if args.fake else ''}. Checkout {root}, trial port "
          f"{port}, {binary}, model {model}, endpoint {base_url}{', strict' if args.strict else ''}", flush=True)
    try:
        def start():
            trial.start()
            return f"trial running on 127.0.0.1:{port} with SF_OPENCODE set"

        def store_key():
            args_ = ["vault", "add", "Live OpenCode", *vault_entry(provider, base_url), "--models", bare]
            done = subprocess.run([str(trial.launcher), "trial", "cli", *args_], cwd=trial.root, env=trial.env,
                                  input=key + "\n", capture_output=True, text=True, timeout=60)
            if done.returncode or key in done.stdout + done.stderr:
                raise Abort("sf vault add failed: " + rep.redact(done.stderr.strip()[-300:]))
            entry = json.loads(done.stdout)
            S["entry"] = entry["id"]
            return f"stored the key in the trial vault ({' '.join(vault_entry(provider, base_url)[:2])}) via stdin"

        def connections():
            status = trial.api("connections").get("opencode")
            if not status or status.get("status") != "configured":
                raise Abort(f"OpenCode is {status!r}; the daemon rejected the vault entry or executable. "
                            "Check SF_OPENCODE and Configure OpenCode in docs/models.md.")
            if model not in status.get("models", []):
                raise Abort(f"configured models {status.get('models')} do not include {model}")
            return f"opencode configured, models {status['models']}"

        def project():
            repo = directory / "calculator-repo"
            files = {"calculator.py": ls.CALCULATOR}
            if args.fake:
                files[".test-repository"] = "Subfloor integration test"  # the fake child insists on it
            ls.git_repo(repo, files)
            S["pid"] = trial.api("projects", {"path": str(repo), "verify": ls.CHECK})["id"]
            S["repo"] = repo
            return f"project {S['pid'][:8]} at {repo}"

        def ask():
            run = trial.run(S["pid"], "ask", "Read calculator.py. Does add() add or subtract? Answer in one word.",
                            selection)
            S["conv"], S["ask"] = run["_conversation"], run
            if run["status"] != "complete":
                raise Fail(f"status {run['status']}: {ls.failure_message(run)!r}")
            answer = run["answer"].strip()
            if not answer:
                raise Fail("empty answer")
            if not args.fake and "subtract" not in answer.lower():
                raise Fail(f"answer does not mention subtract: {ls.short(answer)!r}")
            if run["provider"] != "opencode" or run["model"] != model:
                raise Fail(f"ran on {run['provider']}/{run['model']}, expected opencode/{model}")
            return f"answer {ls.short(answer, 80)!r} in {run['_seconds']}s on {run['model']}"

        def build():
            prompt = "Fix add() so it adds."
            run = trial.run(S["pid"], "build", prompt, selection, S["conv"])
            if run["status"] not in ("verified", "complete"):
                raise Fail(f"status {run['status']}: {ls.failure_message(run)!r}")
            ls.patch_of(trial, run)
            return f"status {run['status']} ({run['progress']!r}) in {run['_seconds']}s, patch contains '+    return a + b'"

        def follow_up():
            run = trial.run(S["pid"], "ask", "What does add(2, 3) return now? Answer with the number only.",
                            selection, S["conv"])
            if run["status"] != "complete" or not run["answer"].strip():
                raise Fail(f"status {run['status']}: {ls.failure_message(run)!r}")
            S["follow"] = run
            return f"answer {ls.short(run['answer'], 60)!r}; resumed={run['context_stats']['resumed']}"

        def resume():
            run = trial.run(S["pid"], "ask", "Repeat your previous answer, nothing else.", selection, S["conv"])
            if run["status"] != "complete":
                raise Fail(f"status {run['status']}: {ls.failure_message(run)!r}")
            if not run["context_stats"]["resumed"]:
                raise Fail("context_stats.resumed is False; the native OpenCode session was not resumed")
            before, after = trial.session(S["follow"]["id"]), trial.session(run["id"])
            if not before or not after:
                if args.strict or before is not None or after is not None:
                    raise Fail("missing native session handle")
                S["resumed"] = run
                return "Agent reported a resume. Native handle unverified without psql."
            if before != after:
                raise Fail("native session changed although resumed=True")
            S["resumed"] = run
            return "The follow-ups shared a native session handle."

        def usage():
            return resumed_usage(trial, S.get("resumed"), model, args.strict)

        def scan():
            def check():
                found = []
                for path in ("connections", "state", "models"):
                    if key in json.dumps(trial.api(path)):
                        found.append("/api/" + path)
                if key in json.dumps(trial.api("state?project=" + S["pid"])):
                    found.append("/api/state?project")
                found += [str(p) for p in leaks(key, [trial.state, S["repo"]])]
                if found:
                    raise Fail("the API key value appears in plain text in: " + ", ".join(found[:8]))
                return "the key appears in no file or API response (state dir incl. database, worktrees, checkout)"
            return check

        def bad_key():
            entry = next(e for e in trial.api("vault")["entries"] if e["id"] == S["entry"])
            trial.api(f"vault/entries/{S['entry']}/rotate",
                      {"version": entry["version"], "value": BAD_FAKE_KEY if args.fake else BAD_KEY})
            # The fake child never sees a key: it replays the recorded rejected-key frame.
            run = trial.run(S["pid"], "ask", "reject the key" if args.fake else "Say hi.", selection)
            if run["status"] == "complete":
                raise Fail(f"a rejected key still completed: {ls.short(run['answer'])!r}")
            message = ls.failure_message(run)
            if GENERIC in message:
                if args.strict:
                    raise Fail(f"user-visible failure is only the generic {message!r}")
                return f"status {run['status']}; user-visible message: {message!r} [generic; --strict would fail]"
            return f"status {run['status']}; user-visible message: {message!r}"

        rep.step("1 start trial", start)
        rep.step("2 store the key in the vault", store_key)
        rep.step("3 connections", connections)
        rep.step("4 add project", project)
        rep.step("5 ask as DEV", ask)
        if "conv" not in S:
            rep.bad("6-8 build and follow-ups skipped: the first Ask did not create a conversation")
        else:
            rep.step("6 build", build)
            rep.step("7a follow-up ask", follow_up)
            if "follow" in S:
                rep.step("7b second follow-up resumes the native session", resume)
        rep.step("8 resumed lead telemetry", usage)
        rep.step("9 key in no plain-text file", scan())
        rep.step("10 rejected key", bad_key)
        rep.step("11 key still in no plain-text file", scan())
    except Abort:
        pass
    finally:
        trial.close(rep)
    verdict = "FAILED" if rep.failed else "passed"
    print(f"{'✗' if rep.failed else '✓'} OpenCode smoke check {verdict}, passage reuse unverified "
          f"({rep.failed} failing step{'s' * (rep.failed != 1)}, {round(time.monotonic() - began)}s)", flush=True)
    return rep.failed


if __name__ == "__main__":
    here = Path(__file__).resolve().parents[1]
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--root", default=str(here), help="built checkout to test (default: this one)")
    parser.add_argument("--port", type=int, help="trial port (default: a free one)")
    parser.add_argument("--strict", action="store_true")
    parser.add_argument("--keep", action="store_true", help="leave the trial running")
    parser.add_argument("--opencode", help="absolute path of the OpenCode executable")
    parser.add_argument("--timeout", type=int, default=240, help="seconds to wait for each run")
    parser.add_argument("--fake", action="store_true", help="use the fake ACP child and a dummy key")
    parser.add_argument("--selftest", action="store_true", help="unit-check the input rules and exit")
    sys.exit(ls.run_script(main, parser.parse_args()))
