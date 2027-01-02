"""Local fixtures for the release box proof, without a box connection."""
import contextlib
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
from unittest.mock import patch

root = Path(__file__).resolve().parents[1]
proof = runpy.run_path(root / "scripts/release/box-proof")
probe = runpy.run_path(root / "scripts/release/box-proof-processes.py")


def row(parent=0, start=10, name="example", args="example --serve", owned=True):
    return dict(parent=parent, start=start, name=name, args=args, owned=owned)


def exercise():
    attach, awake = proof["connection_lines"]("windows")
    win = {
        10: row(name="svchost.exe", owned=False, start=1),
        11: row(parent=10),
        12: row(args=rf'"C:\Example\{attach.split()[0]}.exe" attach'),
        13: row(parent=12),
        14: row(args=awake),
        15: row(parent=14),
        16: row(parent=99),
        17: row(parent=10, start=0),  # A newer svchost reused the parent's PID.
    }
    watch, cat = proof["connection_lines"]("macos")
    mac = {10: row(args=cat), 11: row(args=f"{watch} 10"), 12: row(parent=99),
           13: row(args="/System/Library/example"),
           14: dict(row(), executable="/usr/libexec/example")}
    user = os.getuid()
    linux = {10: row(), 11: row(parent=99), 12: row(), 20: row(args="sh -c example sf SF-example"),
             21: row(parent=20), 22: row(parent=20), 23: row(parent=99)}
    cgroups = {
        10: f"0::/user.slice/user-{user}.slice/user@{user}.service/app.slice/example.service\n",
        11: f"0::/user.slice/user-{user}.slice/session-16.scope\n",
        12: f"0::/user.slice/user-{user}.slice/user@{user}.service/app.slice/example.scope\n",
        21: f"0::/user.slice/user-{user}.slice/user@{user}.service/app.slice/example-ssh.service\n",
        23: f"0::/user.slice/user-{user}.slice/user@{user}.service/app.slice/example-ssh.service\n",
    }
    for platform, rows, inspector, marker, expected in [
        ("windows", win, set(), None, [16, 17]),
        ("macos", mac, set(), None, [12]),
        ("linux", linux, {21}, "example", [11, 12, 23]),
    ]:
        own = proof["connection_lines"](platform)
        find = lambda before: list(probe["remaining"](rows, before, platform, own, inspector,
                                                     marker, lambda pid: cgroups.get(pid, "")))
        assert find(set()) == [(pid, "example", "example --serve") for pid in expected]
        assert not find({(pid, rows[pid]["start"]) for pid in expected})

    # Read the configuration beside the copied script. No process command embeds it.
    target = "01234567-89ab-cdef-0123-456789abcdef"
    baseline, compare = proof["process_commands"]("windows", target)
    assert baseline.endswith("python box-proof-processes.py before") and compare.endswith(" after")
    assert proof["check_processes"]([baseline, compare], [
        dict(command="Send checkout", state="exited", exit_code=0),
        dict(command=baseline, state="exited", exit_code=0),
        dict(command=compare, state="exited", exit_code=0),
    ], {}) == []
    with tempfile.TemporaryDirectory() as temp:
        path = Path(temp) / "example.json"
        config = Path(temp) / proof["CONNECTIONS"]
        config.write_text(json.dumps(dict(platform="windows", baseline=path.name, connections=[attach, awake])))
        for mode, rows, status in [("before", {}, 0), ("after", win, 3)]:
            data = json.dumps([dict(item, pid=pid) for pid, item in rows.items()])
            with (patch.dict(probe["main"].__globals__, __file__=str(Path(temp) / "box-proof-processes.py")),
                  patch.object(probe["subprocess"], "check_output", return_value=data) as powershell,
                  patch.object(probe["tempfile"], "gettempdir", return_value=temp),
                  patch.object(probe["os"], "getpid", return_value=60000),
                  contextlib.redirect_stdout(io.StringIO()) as out):
                assert probe["main"](mode) == status
                assert powershell.call_args.args[0][:4] == ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command"]
            if mode == "before":
                assert not out.getvalue() and json.loads(path.read_text()) == []
            else:
                assert not path.exists()
                assert out.getvalue() == "Process 16 example\nexample --serve\nProcess 17 example\nexample --serve\n"

    def upload(path, data, method):
        assert method == "PUT" and path.startswith(f"projects/{target}/files?name=")
        remote[path.split("=")[-1]] = data
        return {"id": path}
    remote = {}
    with tempfile.TemporaryDirectory() as local:
        work = Path(local) / "work"
        repo = work / target.replace("-", "")[:12]
        repo.mkdir(parents=True)
        subprocess.run(["git", "-C", str(repo), "init", "-q", "--template="], check=True)
        project = {"id": target, "path": str(repo)}
        assert proof["process_files"](upload, project, str(work), "linux") == []
        assert not remote
        source = repo / "box-proof-processes.py"
        assert subprocess.check_output(["git", "-C", str(repo), "show", f"HEAD:{source.name}"]) == source.read_bytes()

        env = dict(os.environ, HOME=local, TMPDIR=local)
        command = lambda mode: subprocess.run(proof["process_commands"]("linux", target)[mode],
                                              shell=True, env=env, capture_output=True, timeout=5)
        assert command(0).returncode == 0
        clean = command(1)
        assert clean.returncode == 0 and not clean.stdout, clean
        assert command(0).returncode == 0
        with subprocess.Popen(["sleep", "20"]) as child:
            try:
                leaks = command(1)
                assert leaks.returncode == 3 and f"Process {child.pid} sleep".encode() in leaks.stdout, leaks
            finally:
                child.terminate()

        project["path"] = str(work / "example-remote")
        assert len(proof["process_files"](upload, project, str(work), "macos")) == 2
        assert remote[source.name] == source.read_bytes()
        assert json.loads(remote[proof["CONNECTIONS"]])["connections"] == [watch, cat]

    calls = []

    def existing_api(endpoint, body=None, *, method=None):
        calls.append(endpoint)
        if endpoint.endswith("/environments"):
            return {"boxes": [{"name": "example-box", "platform": "windows"}], "environments": []}
        if endpoint.endswith("/runs"):
            assert body["kind"] == "ask" and body["files"] == []
            assert "box-proof-processes.py" not in body["prompt"] and "SF_TEST_FILES" not in body["prompt"]
            return {"id": "example-run", "conversation_id": "example-chat"}
        if endpoint.startswith("state?"):
            return {"runs": [{"id": "example-run", "status": "complete", "answer": '{"commands": []}'}]}
        assert endpoint == "runs/example-run/machine-commands", endpoint
        return {"commands": []}

    cli = ["box-proof", "example-box", "--server", "https://example.com", "--project", target]
    with (patch.dict(os.environ, {"SF_BOX_PROOF_TOKEN": "exampletoken"}, clear=True),
          patch.dict(proof["main"].__globals__, api_client=lambda *_: existing_api),
          patch.object(proof["sys"], "argv", cli), contextlib.redirect_stdout(io.StringIO())):
        assert proof["main"]() == 1  # The fixture has no command receipts.
    assert calls[:2] == [f"projects/{target}/environments", f"projects/{target}/runs"] and len(calls) == 4


if __name__ == "__main__":
    # Only the test's own processes: others on this computer come and go.
    if os.environ.get("SF_PRIVATE_PIDS") != "1":
        os.execvpe("bwrap", ["bwrap", "--dev-bind", "/", "/", "--unshare-pid", "--proc", "/proc", "--die-with-parent",
                             sys.executable, "-B", os.path.abspath(__file__)], dict(os.environ, SF_PRIVATE_PIDS="1"))
    exercise()
