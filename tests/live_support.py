"""Shared helpers for the opt-in live provider checks (live_claude.py, live_opencode.py).

These scripts drive a real trial daemon with the operator's real provider CLIs.
Standard library only, Python 3.9+. Nothing here touches the ordinary installation:
the trial gets its own state directory, database and loopback port.
"""
import contextlib
import getpass
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import tempfile
import time
import urllib.error
import urllib.request

# The same throwaway fixture the integration suite uses.
CHECK = "python3 -B -c 'from calculator import add; assert add(2, 3) == 5'"
FIXED = re.compile(r"^\+\s+return a \+ b\s*$", re.M)


class Fail(Exception):
    """A step's expectation was not met."""


class Abort(Fail):
    """Later steps cannot run."""


class ApiError(Fail):
    def __init__(self, path, status, body):
        super().__init__(f"{path} returned HTTP {status}: {body[:300]!r}")
        self.status = status


class Report:
    def __init__(self, secrets=()):
        self.failed = 0
        self.secrets = [s for s in secrets if s]

    def redact(self, text):
        text = str(text)
        for secret in self.secrets:
            text = text.replace(secret, "[redacted]")
        return text

    def say(self, mark, text):
        print(f"{mark} {self.redact(text)}", flush=True)

    def ok(self, text):
        self.say("✓", text)

    def bad(self, text):
        self.failed += 1
        self.say("✗", text)

    def note(self, text):
        self.say("  ·", text)

    def step(self, name, function):
        """Run one step. A step returns its evidence string or raises Fail."""
        try:
            evidence = function()
        except Abort as err:
            self.bad(f"{name}: {err}")
            raise
        except Fail as err:
            self.bad(f"{name}: {err}")
        except Exception as err:  # An unexpected crash is still a failed step.
            self.bad(f"{name}: unexpected {type(err).__name__}: {err}")
        else:
            self.ok(f"{name}: {evidence}")


def free_port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def short_tempdir():
    """The trial's Unix socket path must stay under 88 characters."""
    base = tempfile.gettempdir()
    if len(base) > 40:
        base = "/tmp"
    return Path(tempfile.mkdtemp(prefix="sfl-", dir=base)).resolve()


def git_repo(path, files, message="Start"):
    path.mkdir()
    for name, text in files.items():
        (path / name).write_text(text)
    env = dict(os.environ, GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1")
    for args in (["init", "-q"], ["add", "."],
                 ["-c", "user.name=Live", "-c", "user.email=live@example.test", "commit", "-qm", message]):
        subprocess.run(["git", *args], cwd=path, check=True, env=env, timeout=20,
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)


CALCULATOR = "def add(a, b):\n    return a - b\n"


class Trial:
    """One disposable `scripts/subfloor trial` server. Stops only what it started."""

    def __init__(self, root, port, directory, extra_env=None, keep=False, timeout=240):
        self.root = Path(root).resolve()
        self.port = port
        self.dir = directory
        self.keep = keep
        self.timeout = timeout
        self.started = False
        env = {k: v for k, v in os.environ.items()
               if k not in ("SF_STATE", "SF_PORT", "SF_DATABASE_URL", "SF_TRIAL_CLI", "SF_OPENCODE")
               and not k.startswith(("PG", "SF_LIVE_"))}
        env.update(XDG_STATE_HOME=str(directory), SF_TRIAL_PORT=str(port), **(extra_env or {}))
        self.env = env
        self.state = directory / "subfloor-next-trial"
        self.launcher = self.root / "scripts" / "subfloor"
        self.base = f"http://127.0.0.1:{port}/api/"
        self.opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

    # -- lifecycle ------------------------------------------------------------------
    def command(self, *args, timeout=180):
        return subprocess.run([str(self.launcher), "trial", *args], cwd=self.root, env=self.env,
                              stdin=subprocess.DEVNULL, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                              text=True, timeout=timeout)

    def start(self):
        if not self.launcher.is_file():
            raise Abort(f"{self.launcher} not found. Pass --root with a built Subfloor checkout.")
        self.started = True  # Even a half-started trial has our private state to stop.
        result = self.command("start", timeout=240)
        if result.returncode:
            raise Abort("trial start failed:\n" + result.stdout[-800:])
        deadline = time.monotonic() + 30
        while time.monotonic() < deadline:
            with contextlib.suppress(Exception):
                if self.api("status"):
                    return
            time.sleep(0.3)
        raise Abort("the trial server never answered /api/status")

    def stop_command(self):
        return (f"XDG_STATE_HOME={self.dir} SF_TRIAL_PORT={self.port} "
                f"{self.launcher} trial stop   # then: rm -rf {self.dir}")

    def close(self, rep):
        if self.keep:
            rep.note(f"--keep: trial left running at http://127.0.0.1:{self.port}")
            rep.note("stop it with: " + self.stop_command())
            return
        if self.started:
            try:
                result = self.command("stop", timeout=240)
                if result.returncode:
                    rep.note("trial stop reported: " + result.stdout.strip()[-300:])
            except Exception as err:
                rep.note(f"trial stop failed ({err}); remove with: " + self.stop_command())
                return
        if self.dir.name.startswith("sfl-"):
            shutil.rmtree(self.dir, ignore_errors=True)

    # -- HTTP -----------------------------------------------------------------------
    def request(self, path, data=None, raw=False, timeout=20, method=None):
        body = None if data is None else json.dumps(data).encode()
        headers = {"content-type": "application/json"}
        with contextlib.suppress(OSError):
            headers["authorization"] = "Bearer " + (self.state / "owner/token").read_text().strip()
        req = urllib.request.Request(self.base + path, data=body, headers=headers,
                                     method=method)
        try:
            with self.opener.open(req, timeout=timeout) as res:
                payload = res.read()
        except urllib.error.HTTPError as err:
            raise ApiError(path, err.code, err.read().decode("utf-8", "replace")) from None
        return payload.decode("utf-8", "replace") if raw else json.loads(payload)

    api = request

    def submit(self, pid, kind, prompt, selection, conversation=None):
        data = {"kind": kind, "prompt": prompt, "selection": selection}
        if conversation:
            data["conversation_id"] = conversation
        return self.request(f"projects/{pid}/runs", data)

    def wait(self, pid, receipt, timeout=None):
        """Return the finished run record. Raises Fail on timeout."""
        timeout = timeout or self.timeout
        deadline = time.monotonic() + timeout
        begun = time.monotonic()
        while time.monotonic() < deadline:
            state = self.request(f"state?project={pid}&conversation={receipt['conversation_id']}")
            for run in state["runs"]:
                if run["id"] == receipt["id"] and run["status"] not in ("queued", "running"):
                    run["_seconds"] = round(time.monotonic() - begun, 1)
                    return run
            time.sleep(0.5)
        with contextlib.suppress(Exception):
            self.request(f"runs/{receipt['id']}/cancel", {})
        raise Fail(f"run {receipt['id'][:8]} did not finish within {timeout}s")

    def run(self, pid, kind, prompt, selection, conversation=None):
        receipt = self.submit(pid, kind, prompt, selection, conversation)
        run = self.wait(pid, receipt)
        run["_conversation"] = receipt["conversation_id"]
        return run

    # -- database -------------------------------------------------------------------
    def sql(self, statement):
        """Read-only helper over the trial's private PostgreSQL socket. None if psql is missing."""
        psql = shutil.which("psql")
        if not psql:
            return None
        env = {k: v for k, v in os.environ.items() if not k.startswith("PG")}
        result = subprocess.run([psql, "-h", str(self.state / "pg"), "-U", getpass.getuser(), "-d", "postgres",
                                 "-Atq", "-c", statement], env=env, text=True, capture_output=True, timeout=20)
        if result.returncode:
            raise Fail("psql failed: " + result.stderr.strip()[:200])
        return result.stdout.strip()

    def session(self, run_id):
        value = self.sql(f"SELECT coalesce(session_id::text,'') FROM runs WHERE id='{run_id}'")
        return value


def short(text, limit=160):
    text = " ".join(str(text).split())
    return text if len(text) <= limit else text[:limit - 1] + "…"


def patch_of(trial, run):
    patch = trial.request(f"runs/{run['id']}/patch", raw=True)
    if not FIXED.search(patch):
        raise Fail(f"patch lacks '+    return a + b': {short(patch, 300)!r}")
    return patch


def failure_message(run):
    """What the operator sees on a failed run: the progress line, else the answer."""
    return (run.get("progress") or run.get("answer") or "").strip()


def run_script(main, args):
    """Common wrapper: exit status 1 on any failed step, 2 on a crash."""
    try:
        failed = main(args)
    except KeyboardInterrupt:
        print("interrupted", flush=True)
        return 130
    return 1 if failed else 0
