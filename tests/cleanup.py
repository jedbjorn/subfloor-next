"""A run that is stopped or killed leaves no process and no folder behind."""
import os
from pathlib import Path
import runpy
import signal
import subprocess
import sys
import time

import scratch

ROOT = Path(__file__).resolve().parents[1]


def runner_paths(tmp):
    # Start with exactly the directories a release inherits on a test box.
    script = ". src/runner/boxes/staging.sh\n. src/runner/boxes/scratch.sh\nenv -0"
    raw = subprocess.check_output(["sh", "-ec", script], cwd=ROOT, text=True,
                                  env={"HOME": str(tmp), "PATH": os.environ["PATH"]})
    guest = dict(pair.split("=", 1) for pair in raw.split("\0") if pair)
    prepare = runpy.run_path(str(ROOT / "scripts/release/run_side_by_side.py"))["suite_environment"]
    env = prepare(guest)
    assert env["TMPDIR"] == "/tmp" and env["XDG_CACHE_HOME"] == guest["XDG_CACHE_HOME"]
    assert env["SF_UPDATE_SCRATCH"] == "/var/tmp"
    assert prepare(dict(guest, SF_UPDATE_SCRATCH=str(tmp)))["SF_UPDATE_SCRATCH"] == str(tmp)


def run(tmp):
    """A real suite, up to its own server and database."""
    before = set(tmp.glob("subfloor-*"))
    with (tmp / "log").open("w") as log:  # No pipe: a killed suite's server would hold it open.
        suite = subprocess.Popen([sys.executable, "-B", "tests/integration.py", "--permissions"], cwd=ROOT,
                                 env={**os.environ, "TMPDIR": str(tmp)}, stdin=subprocess.DEVNULL,
                                 stdout=subprocess.DEVNULL, stderr=log)
    until = time.monotonic() + 60
    while time.monotonic() < until:
        for folder in set(tmp.glob("subfloor-*")) - before:
            names = [name(pid) for pid, _ in scratch._users(folder)]
            if {"postgres", "subfloord", "ssh-agent"} <= set(names):
                return suite, folder
        assert suite.poll() is None, (tmp / "log").read_text()
        time.sleep(.05)
    raise AssertionError("The suite did not start: " + (tmp / "log").read_text())


def name(pid):
    try:
        return Path(f"/proc/{pid}/comm").read_text().strip()
    except OSError:
        return ""


def stranger(tmp):
    """Another server's agent runs in a sandbox that names the folders it
    hides, this suite's too. A suite in a user namespace cannot read whose
    it is, and must leave it alone."""
    code = ("import sys; sys.path.insert(0, sys.argv[1]); import scratch\n"
            "with scratch.folder('subfloor-', sys.argv[2]) as d: print(d, flush=True); sys.stdin.readline()")
    suite = subprocess.Popen(
        ["unshare", "--map-root-user", "unshare", "--user", f"--map-user={os.getuid()}", f"--map-group={os.getgid()}",
         sys.executable, "-B", "-c", code, str(Path(__file__).parent), str(tmp)],
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
    folder = suite.stdout.readline().strip()
    agent = subprocess.Popen(["/usr/bin/bwrap", "--unshare-user", "--unshare-pid", "--die-with-parent", "--dev-bind",
                              "/", "/", "--tmpfs", folder, "sh", "-c", "echo ready; exec sleep 60"],
                             stdout=subprocess.PIPE, text=True, env={"PATH": "/usr/bin:/bin"})
    try:
        # Said from inside: a sandbox still being set up makes the folder again.
        assert agent.stdout.readline() == "ready\n"
        suite.communicate("\n", timeout=30)
        assert suite.returncode == 0 and not Path(folder).exists() and agent.poll() is None, (suite.returncode, agent.poll())
    finally:
        agent.kill()
        agent.wait()


def check():
    with scratch.folder("sfc-") as directory:
        tmp = Path(directory)
        runner_paths(tmp)
        for sign in (signal.SIGTERM, signal.SIGHUP, signal.SIGINT):
            suite, folder = run(tmp)
            suite.send_signal(sign)
            assert suite.wait(timeout=60) and not folder.exists() and not scratch._users(folder), (sign, folder)
        print("✓ A stopped suite takes its server, database, agent and folder with it", flush=True)

        suite, killed = run(tmp)
        suite.kill()
        suite.wait(timeout=20)
        assert killed.exists() and any(name(pid) == "postgres" for pid, _ in scratch._users(killed))
        other = tmp / "subfloor-unknown"  # Nothing says whose it is.
        other.mkdir()
        suite, busy = run(tmp)
        assert not killed.exists() and not scratch._users(killed)
        with scratch.folder("subfloor-", tmp):  # A third run, while the second works.
            assert busy.exists() and suite.poll() is None and other.exists()
            assert any(name(pid) == "subfloord" for pid, _ in scratch._users(busy))
        suite.terminate()
        suite.wait(timeout=60)
        said = (tmp / "log").read_text()
        assert f"Cleared {killed.name}" in said, said
        assert list(tmp.glob("subfloor-*")) == [other]
        print("✓ The next run clears a killed one, and leaves running suites and unknown folders alone", flush=True)

        stranger(tmp)
        print("✓ A suite leaves another server's agent alone, also from a user namespace", flush=True)
