#!/usr/bin/env python3
"""Opt-in LIVE smoke test: the real Subfloor daemon driving the real OpenCode CLI.

OpenCode is opt-in in Subfloor: SF_OPENCODE names the executable and a hand-written, private
`profiles/local/opencode/account.json` carries the provider, base URL, key and model list
(see docs/models.md "Configure OpenCode"). This script starts a disposable trial server,
writes that file into the TRIAL's state only, runs a few small turns against the provider you
supply and deletes everything afterwards. It never reads your own OpenCode configuration.

Inputs come only from the environment, never from arguments or files:
    SF_LIVE_OPENCODE_KEY        required. Unset -> prints SKIP and exits 0.
    SF_LIVE_OPENCODE_PROVIDER   default ollama-cloud
    SF_LIVE_OPENCODE_BASE_URL   default https://ollama.com/v1
    SF_LIVE_OPENCODE_MODEL      default ollama-cloud/gpt-oss:20b  (full provider/model id)

    python3 tests/live_opencode.py [--root CHECKOUT] [--port N] [--strict] [--keep]
                                   [--opencode PATH] [--timeout SECONDS] [--fake] [--selftest]

--opencode  absolute path of the executable (default: $SF_OPENCODE, `opencode` on PATH,
            then ~/.opencode/bin/opencode).
--strict    also FAIL when a rejected key only yields the generic "Check the manual API, key and
            model" text, and when cached/total token fields are missing from the usage row.
--fake      exercise this script's control flow against the repository's fake ACP child
            (tests/opencode_acp.py) with a dummy key. No provider and no network are used.
--selftest  only unit-check the account.json writer against the rules in profile.rs.
Exit status: 0 all steps passed (or SKIP), 1 a step failed.
"""
import argparse
import json
import os
from pathlib import Path
import shutil
import stat
import sys
import time
import urllib.parse

import live_support as ls
from live_support import Fail, Abort

GENERIC = "Check the manual API, key and model"
FAKE = {"provider": "demo", "base_url": "http://127.0.0.1:12345/v1", "key": "demo-fixture-private",
        "model": "demo/office-8107"}
BAD_KEY = "sk-invalid-0000000000000000"
BAD_FAKE_KEY = "demo-rejected"


# --- account.json rules, mirrored from src/runner/opencode/profile.rs ---------------------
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
    """Return the first rule broken, or None. `models` are the bare ids, as written in account.json."""
    if not valid_endpoint(base_url):
        return "base_url must be https (or http on loopback) without credentials, query or fragment"
    if not key or len(key) > 8192 or not all(33 <= ord(c) <= 126 for c in key):
        return "api_key must be 1-8192 printable ASCII characters"
    if len(provider) > 32 or "/" in provider or not models:
        return "provider must be up to 32 characters without '/', and models must not be empty"
    for name in models:
        if not valid_model(f"{provider}/{name}"):
            return f"model id {provider}/{name} breaks the provider/model rules"
    return None


def write_account(state, provider, base_url, key, models):
    """Create or replace account.json: dirs 0700, file 0600, owned by us, single link."""
    problem = valid_account(provider, base_url, key, models)
    if problem:
        raise Fail("refusing to write account.json: " + problem)
    folder = Path(state) / "profiles" / "local" / "opencode"
    for path in (folder.parent.parent, folder.parent, folder):
        path.mkdir(mode=0o700, exist_ok=True)
        path.chmod(0o700)
    target = folder / "account.json"
    staged = folder / ".account.json.new"
    staged.unlink(missing_ok=True)
    fd = os.open(staged, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
    with os.fdopen(fd, "w") as handle:
        json.dump({"provider": provider, "base_url": base_url, "api_key": key, "models": models}, handle)
    os.replace(staged, target)  # a rename keeps the link count at 1
    return target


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
    assert valid_account("ollama-cloud", "https://ollama.com/v1", "k", ["gpt-oss:20b"]) is None
    assert valid_account("ollama-cloud", "https://ollama.com/v1", "", ["gpt-oss:20b"])
    assert valid_account("ollama-cloud", "https://ollama.com/v1", "k y", ["gpt-oss:20b"])
    assert valid_account("a/b", "https://ollama.com/v1", "k", ["x"])
    assert valid_account("demo", "https://ollama.com/v1", "k", [])
    import tempfile
    with tempfile.TemporaryDirectory() as tmp:
        state = Path(tmp) / "s"
        state.mkdir(mode=0o700)
        path = write_account(state, "demo", "http://127.0.0.1:1/v1", "secret", ["m"])
        info = path.lstat()
        assert stat.S_ISREG(info.st_mode) and stat.S_IMODE(info.st_mode) == 0o600
        assert info.st_uid == os.geteuid() and info.st_nlink == 1
        for d in (path.parent, path.parent.parent, path.parent.parent.parent):
            assert stat.S_IMODE(d.stat().st_mode) == 0o700 and d.stat().st_uid == os.geteuid()
        assert json.loads(path.read_text()) == {"provider": "demo", "base_url": "http://127.0.0.1:1/v1",
                                                "api_key": "secret", "models": ["m"]}
        write_account(state, "demo", "http://127.0.0.1:1/v1", "other", ["m"])  # rewrite keeps the rules
        assert path.lstat().st_nlink == 1 and stat.S_IMODE(path.lstat().st_mode) == 0o600
        assert not [p for p in path.parent.iterdir() if p.name != "account.json"]
        (state / "elsewhere").write_text("log: secret leaked")
        assert leaks("secret", [state], path) == [state / "elsewhere"]
        (state / "elsewhere").write_text("clean")
        assert leaks("secret", [state], path) == []
    print("✓ account.json writer matches the rules in profile.rs; leak scan finds a planted key")


# --- leak scan: the key may live only in account.json ---------------------------------------
def leaks(key, roots, allowed):
    """Paths (not contents) of regular files that contain `key`, other than `allowed`."""
    needle = key.encode()
    hits = []
    for top in roots:
        for base, dirs, files in os.walk(top):
            for name in files:
                path = Path(base, name)
                if path == allowed:
                    continue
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
    account = trial.state / "profiles/local/opencode/account.json"
    S = {}
    began = time.monotonic()
    print(f"Live OpenCode check{' (FAKE ACP child, no provider)' if args.fake else ''}. Checkout {root}, trial port "
          f"{port}, {binary}, model {model}, endpoint {base_url}{', strict' if args.strict else ''}", flush=True)
    try:
        def start():
            trial.start()
            return f"trial running on 127.0.0.1:{port} with SF_OPENCODE set"

        def account_file():
            write_account(trial.state, provider, base_url, key, [bare])
            info = account.lstat()
            if stat.S_IMODE(info.st_mode) != 0o600 or info.st_nlink != 1:
                raise Fail("account.json has the wrong mode or link count")
            return f"wrote account.json (0600, dirs 0700) in the trial state only, models [{bare}]"

        def connections():
            status = trial.api("connections").get("opencode")
            if not status or status.get("status") != "configured":
                raise Abort(f"OpenCode is {status!r}; the daemon rejected the profile or executable. "
                            "Check SF_OPENCODE and account.json rules in docs/models.md.")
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
            prompt = "Fix add() so it adds. Make only that edit and finish; do not ask me anything."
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
            if before is not None and before != after:
                raise Fail(f"native session changed {before[:8]} -> {after[:8]} although resumed=True")
            return f"resumed=True, session {str(after)[:8] or 'n/a'} reused (ids read via psql on the trial socket)"

        def usage():
            rows = [r for r in trial.api("models")["recent"] if r["provider"] == "opencode" and r["usage"]]
            if not rows:
                raise Fail("no OpenCode usage row recorded")
            used = rows[0]["usage"]
            fields = {k: used.get(k) for k in ("input_tokens", "output_tokens", "cached_input_tokens", "total_tokens")
                      if k in used}
            note = ("[strict: cached_input_tokens must be present; total_tokens is checked only if the daemon "
                    "exposes it]")
            missing = [k for k in ("input_tokens", "output_tokens") if used.get(k) is None]
            if args.strict:
                if used.get("cached_input_tokens") is None:
                    missing.append("cached_input_tokens")
                if "total_tokens" in used and used["total_tokens"] is None:
                    missing.append("total_tokens")
            if missing:
                if args.strict:
                    raise Fail(f"usage fields missing: {missing}; saw {fields}")
                return f"tokens {fields} (missing {missing}: provider may not report them) {note}"
            return f"tokens {fields} {note}"

        def scan():
            def check():
                found = []
                for path in ("connections", "state", "models"):
                    if key in json.dumps(trial.api(path)):
                        found.append("/api/" + path)
                if key in json.dumps(trial.api("state?project=" + S["pid"])):
                    found.append("/api/state?project")
                found += [str(p) for p in leaks(key, [trial.state, S["repo"]], account)]
                if found:
                    raise Fail("the API key value appears outside account.json in: " + ", ".join(found[:8]))
                return "the key appears nowhere but account.json (state dir, worktrees, project checkout, API)"
            return check

        def bad_key():
            write_account(trial.state, provider, base_url, BAD_FAKE_KEY if args.fake else BAD_KEY, [bare])
            run = trial.run(S["pid"], "ask", "Say hi.", selection)
            if run["status"] == "complete":
                raise Fail(f"a rejected key still completed: {ls.short(run['answer'])!r}")
            message = ls.failure_message(run)
            if GENERIC in message:
                if args.strict:
                    raise Fail(f"user-visible failure is only the generic {message!r}")
                return f"status {run['status']}; user-visible message: {message!r} [generic; --strict would fail]"
            return f"status {run['status']}; user-visible message: {message!r}"

        rep.step("1 start trial", start)
        rep.step("2 write account.json", account_file)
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
        rep.step("8 usage recorded", usage)
        rep.step("9 key stays in account.json only", scan())
        rep.step("10 rejected key", bad_key)
        rep.step("11 key still only in account.json", scan())
    except Abort:
        pass
    finally:
        trial.close(rep)
    verdict = "FAILED" if rep.failed else "passed"
    print(f"{'✗' if rep.failed else '✓'} live OpenCode check {verdict} "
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
    parser.add_argument("--selftest", action="store_true", help="unit-check the account.json writer and exit")
    sys.exit(ls.run_script(main, parser.parse_args()))
