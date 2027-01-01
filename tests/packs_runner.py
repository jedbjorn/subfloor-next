"""One-shot setup protocol fixtures, standalone or via integration.py --packs."""
from contextlib import nullcontext, redirect_stdout
import fcntl
import io
import json
import os
from pathlib import Path
import runpy
import stat
import subprocess
import sys
import tempfile
import time
from unittest.mock import patch
import uuid
import xml.etree.ElementTree as xml

RUNNER = "scripts/subfloor-dev-runner"


def setup(status, pack, year=""):
    return dict(status, operation="test", run=str(uuid.uuid4()), pack=pack, version=2 if pack == "windows" else 1,
                revit_year=year)


def check_failure_cleanup(runner, root):
    """Leave a live PM2 daemon and child in the sandbox as if cleanup failed."""
    command, env = runner["linux_sandbox"](root)
    assert command[0] == "/usr/bin/bwrap" and "--unshare-all" in command
    assert "--die-with-parent" in command and "--bind" not in command
    command[1:1] = ["--json-status-fd", "1"]
    script = runner["LINUX_TESTS"]["pm2"].split("version=")[0]
    script = script.replace("String(6*7))", "String(6*7));setInterval(function(){},1000)")
    script += """
test -s "$PM2_HOME/pm2.pid"
trap - EXIT
exit 5
"""
    code, output = runner["execute"](command + ["/bin/sh", "-ec", script], root, env, timeout=16)
    assert code == 5, output
    started, finished = map(json.loads, output.splitlines())
    assert finished["exit-code"] == 5
    for namespace in ("pid", "net"):
        assert started[namespace + "-namespace"] != Path(f"/proc/self/ns/{namespace}").stat().st_ino
    # When namespace init exits the kernel terminates all its processes.
    init = Path(f"/proc/{started['child-pid']}/ns/pid")
    # Bubblewrap can report the command exit before /proc drops the private
    # namespace. Wait for that same process and namespace to disappear.
    deadline = time.monotonic() + 2
    while True:
        try:
            if init.stat().st_ino != started["pid-namespace"]:
                break
        except FileNotFoundError:
            break
        assert time.monotonic() < deadline, "PM2 test namespace stayed alive after its command exited"
        time.sleep(0.01)


def running(mark):
    count = 0
    for path in Path("/proc").glob("[0-9]*/cmdline"):
        try:
            count += mark.encode() in path.read_bytes().split(b"\0")
        except OSError:
            pass
    return count


def nothing_outlives_a_check(invoke, status, home, scratch):
    """What a check starts ends with it, or with the next request after a hard stop."""
    repo = home / "leftovers"
    git = ["git", "-C", str(repo)]
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    (repo / "file").write_text("text\n")
    subprocess.run(git + ["add", "file"], check=True)
    tree = subprocess.run(git + ["write-tree"], check=True, capture_output=True, text=True).stdout.strip()
    objects = subprocess.run(git + ["ls-files", "-s"], check=True, capture_output=True, text=True).stdout.split()[1]
    pack = subprocess.run(git + ["pack-objects", "--stdout", "-q"], input=f"{tree}\n{objects}\n".encode(),
                          check=True, capture_output=True).stdout
    # Test suites often derive their own database from the supplied URL.
    # An empty authority loses two slashes in urlunsplit. The template's
    # encoding must also support Unicode in databases created from it.
    database = """set -eu
createdb project_test
if command -v node >/dev/null; then
    node -e 'const u = new URL(process.env.DATABASE_URL);
        if (u.hostname !== "localhost" || u.searchParams.get("host") !== process.env.PGHOST) process.exit(1)'
fi
url=$(python3 -c 'import os, urllib.parse as u; print(u.urlunsplit(
    u.urlsplit(os.environ["DATABASE_URL"])._replace(path="/project_test")))')
test "$(psql -XAt "$url" -c 'show server_encoding')" = UTF8
test "$(psql -XAt "$url" -c 'select inet_server_addr() is null')" = t
test "$(psql -XAt "$url" -c 'select current_database()')" = project_test
"""
    verified = invoke(dict(status, operation="verify", run=str(uuid.uuid4()), project=str(uuid.uuid4()),
                           tree=tree, bytes=len(pack), script=database, packs=["postgres"]), extra=pack)
    assert verified["passed"], verified
    print("✓ Private UTF-8 Postgres supports a project-created database and URL round trip", flush=True)
    script = 'mkdir .cache; for n in 1 2 3 4 5 6; do touch ".cache/example-$n"; done'
    changed = invoke(dict(status, operation="verify", run=str(uuid.uuid4()), project=str(uuid.uuid4()),
                          tree=tree, bytes=len(pack), script=script, packs=[]), extra=pack)
    assert changed["code"] == 0 and not changed["passed"] and not changed["unchanged"], changed
    assert changed["changed_paths"] == [f".cache/example-{n}" for n in range(1, 6)], changed
    mark, bystander = (f"300.{uuid.uuid4().int}" for _ in range(2))
    script = (f"sleep {mark} & setsid sleep {mark} & (trap '' TERM; setsid sleep {mark} &)\n"
              f"until [ $(grep -lsz '^{mark}$' /proc/[0-9]*/cmdline | wc -l) = 3 ]; do sleep 0.05; done")
    other = subprocess.Popen(["sleep", bystander])
    try:
        result = invoke(dict(status, operation="verify", run=str(uuid.uuid4()), project=str(uuid.uuid4()), tree=tree,
                             bytes=len(pack), script=script, packs=[]), extra=pack)
        assert result["passed"], result
        assert running(mark) == 0
        abandoned = scratch / "candidate-abcdefgh"
        abandoned.mkdir(mode=0o700)
        left = subprocess.Popen(["setsid", "sleep", mark], env=dict(PATH="/usr/bin:/bin", HOME=str(abandoned / "home")))
        invoke(status)
        assert left.wait(timeout=5) and running(mark) == 0 and running(bystander) == 1
    finally:
        other.kill()
        other.wait()
    print("✓ Nothing a paired check started outlives it, also after a hard stop", flush=True)


def synthetic_targets(runner, home, status):
    """Only Windows and Mac process launch and OS locking are simulated."""
    pair = home / ".config/subfloor-next/dev-machine"
    old = pair.with_name("drive-workspaces")
    scratch = home / ".sf"
    old.mkdir(mode=0o700, exist_ok=True)
    scratch.mkdir(mode=0o700)
    abandoned = old / "candidate-example1"
    abandoned.mkdir(mode=0o700, parents=True)
    (abandoned / "workspace").mkdir()
    keep = old / "example"
    keep.touch()
    (scratch / "c-example1").mkdir(mode=0o700, parents=True)
    programs = home / "Program Files"
    for year in ("2024", "2026", "2027 Trial", "20XX"):
        path = programs / "Autodesk" / ("Revit " + year) / "Revit.exe"
        path.parent.mkdir(parents=True)
        path.touch()
    main = runner["main"]
    real_verify = main.__globals__["verify"]
    seen = []

    def invoke(request, refuse=False):
        data = io.TextIOWrapper(io.BytesIO((json.dumps(request) + "\n").encode()))
        with patch.object(sys, "stdin", data), redirect_stdout(io.StringIO()) as output:
            try:
                main()
            except ValueError:
                assert refuse
                return
            assert not refuse and not list(scratch.iterdir())
            return json.loads(output.getvalue())

    def command(argv, cwd, env, *, limit, timeout):
        assert cwd.parent == scratch and env["HOME"] == str(home)
        assert env["EXAMPLE"] == "example" and env["TMPDIR"] == str(cwd)
        assert limit <= 4096 and timeout <= 20 and "PM2_HOME" not in env
        assert "PGHOST" not in env and "DATABASE_URL" not in env
        if argv[0] == "pwsh":
            assert argv[1:4] == ["-NoProfile", "-NonInteractive", "-Command"]
            if "REVIT_EXE" in env:
                assert "GetVersionInfo" in argv[-1] and "dotnet --version" in argv[-1]
                assert "Start-Process" not in argv[-1] and env["DOTNET_CLI_TELEMETRY_OPTOUT"] == "1"
                seen.append(Path(env["REVIT_EXE"]).parent.name)
                addin = xml.parse(cwd / "Sample.addin").find("./AddIn[@Type='Command']")
                assert uuid.UUID(addin.findtext("AddInId"))
                assert Path(addin.findtext("Assembly")).parent == cwd
                return 0, "24.1.0.5\r\n8.0.100\r\n"
            assert "git --version" in argv[-1] and "$PSVersionTable" in argv[-1]
            return 0, "7.4.0\r\ngit version 2.50.0.windows.1\r\n"
        assert "xcode-select -p" in argv[-1] and "xcrun clang --version" in argv[-1]
        return 0, "Apple clang version 16.0.0 (clang-123)\nInstalledDir: /private/fixture\n"

    def verify(request, revit, root):
        assert root.parent == scratch and scratch == home / ".sf"
        assert len(str(root / "workspace")) <= len(str(home)) + 25
        seen.append(revit.parent.name)
        return {"unchanged": True}

    fake = dict(PAIR=pair, SYSTEM="windows", SHELL="pwsh", GIT="git", execute=command,
                runner_slot=lambda: nullcontext(True),
                private_directory=lambda info: stat.S_ISDIR(info.st_mode) and stat.S_IMODE(info.st_mode) == 0o700,
                windows_drive_job=lambda: None, verify=verify)
    with patch.dict(main.__globals__, fake), patch.object(sys, "argv", [RUNNER]), \
            patch.dict(os.environ, {"ProgramFiles": str(programs), "USERPROFILE": str(home),
                                    "HOME": str(home), "EXAMPLE": "example"}, clear=True), \
            patch("shutil.which", side_effect=lambda name: name):
        info = invoke(status)
        assert not abandoned.exists() and keep.exists()
        keep.unlink()
        invoke(status)
        assert not old.exists()
        assert info["tools"] == ["windows", "revit"] and info["test_packs"] == ["windows", "revit", "browser"]
        assert info["revit_years"] == ["2024", "2026"]
        with patch("shutil.which", return_value=None):
            missing = invoke(status)
            assert missing["tools"] == ["windows"] and missing["revit_years"] == info["revit_years"]
            invoke(setup(status, "revit"), refuse=True)
        assert invoke(setup(status, "windows"))["observed"] == "PowerShell 7.4.0 / Git 2.50.0.windows.1"
        invoke(setup(status, "windows", "2024"), refuse=True)
        invoke(setup(status, "revit", "2025"), refuse=True)
        pinned = invoke(setup(status, "revit", "2024"))
        assert pinned["observed"] == "Revit 2024 (24.1.0.5) / .NET SDK 8.0.100"
        assert pinned["revit_year"] == "2024"
        assert invoke(setup(status, "revit"))["observed"].startswith("Revit 2026 ")
        for action in ("verify", "drive"):
            header = dict(status, operation=action, packs=["windows", "revit"], revit_year="2024",
                          tree="1"*40, run=str(uuid.uuid4()), project=str(uuid.uuid4()), round=1)
            assert invoke(header)["revit_year"] == "2024"
            invoke(dict(header, revit_year="2025"), refuse=True)
        assert seen == ["Revit 2024", "Revit 2026", "Revit 2024", "Revit 2024"]
        assert not list(programs.rglob("*.addin"))

        def verify_log(argv, cwd, env, request):
            assert argv[1:-1] == ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"]
            assert request["script"] in Path(argv[-1]).read_text(encoding="utf-8-sig")
            assert env["HOME"] == str(home) and env["EXAMPLE"] == "example"
            assert env["GIT_CONFIG_GLOBAL"] == "example" and env["GIT_CONFIG_NOSYSTEM"] == "0"
            return 0, "example"

        tree = "1" * 40
        header = dict(status, operation="verify", tree=tree, run=str(uuid.uuid4()),
                      project=str(uuid.uuid4()), packs=["windows"], script="Write-Output 'example'", bytes=1)
        with tempfile.TemporaryDirectory(dir=scratch) as root, \
                patch.object(sys, "stdin", io.TextIOWrapper(io.BytesIO(b"x"))), \
                patch.object(subprocess, "run") as git, \
                patch.dict(os.environ, {"GIT_CONFIG_GLOBAL": "example", "GIT_CONFIG_NOSYSTEM": "0"}), \
                patch.dict(main.__globals__, {"check_log": verify_log, "end_leftovers": lambda _: None}):
            git.return_value.stdout = tree.encode()
            checked = real_verify(header, None, Path(root))
            assert checked["passed"] and "example" in checked["log"]
            assert all(call.kwargs["env"]["GIT_CONFIG_GLOBAL"] == os.devnull
                       and call.kwargs["env"]["GIT_CONFIG_NOSYSTEM"] == "1" for call in git.call_args_list)

        scratch = old
        main.__globals__.update(SYSTEM="macos", SHELL="/bin/sh")
        info = invoke(status)
        assert info["test_packs"] == ["macos", "browser"] and "postgres" in info["tools"]
        invoke(setup(status, "pm2"), refuse=True)
        invoke(setup(status, "postgres"), refuse=True)
        assert invoke(setup(status, "macos"))["observed"] == "Xcode tools / Apple clang 16.0.0"
        for code, output in [(1, "Apple clang version 1.0"), (0, "private"), (0, "x"*9000)]:
            main.__globals__["execute"] = lambda *a, **k: (code, output)
            failed = invoke(setup(status, "macos"))
            assert not failed["passed"] and failed["observed"] == ""


def exercise():
    runner = runpy.run_path(RUNNER)
    with tempfile.TemporaryDirectory(prefix="pg-tools-") as directory:
        root = Path(directory)
        path = str(root / "custom")
        find = runner["postgres_path"]
        assert find(path, root) == path
        for version in ("9", "16", "17"):
            folder = root / version / "bin"
            folder.mkdir(parents=True)
            for name in runner["PG_TOOLS"]:
                if version == "17" and name == "initdb":
                    continue
                (folder / name).touch(mode=0o755)
        assert find(path, root) == str(root / "16/bin") + os.pathsep + path
        assert find(str(root / "9/bin"), root) == str(root / "9/bin")

    with tempfile.TemporaryDirectory(prefix="packs-runner-") as directory:
        home = Path(directory)
        env = dict(HOME=directory, PATH="/usr/local/bin:/usr/bin:/bin", PM2_HOME=str(home / "unrelated"),
                   PGHOST=str(home / "absent"), DATABASE_URL="fixture-only")
        status = dict(protocol=1, operation="status", machine=str(uuid.uuid4()))
        subprocess.run([RUNNER, "--pair", status["machine"]], check=True, env=env, capture_output=True)
        scratch = home / ".config/subfloor-next/drive-workspaces"

        def invoke(request, *, refuse=False, extra=b""):
            data = (json.dumps(request) + "\n").encode() + extra
            answer = subprocess.run([RUNNER], input=data, capture_output=True, timeout=23, env=env)
            if refuse:
                assert answer.returncode and not answer.stdout
                return
            assert answer.returncode == 0 and not answer.stderr, answer.stderr
            assert not list(scratch.iterdir()) and not Path(env["PM2_HOME"]).exists()
            assert len(answer.stdout) < 2048 and directory.encode() not in answer.stdout
            return json.loads(answer.stdout)

        info = invoke(status)
        assert info["ready"] and info["runner_version"] == "1.7.6" and info["setup_test"]
        assert info["pack_versions"] == {"linux": 1, "postgres": 1, "pm2": 1, "browser": 1}
        assert set(info["test_packs"]) == set(info["pack_versions"])
        request = setup(status, "linux")
        for invalid in [dict(machine=str(uuid.uuid4())), dict(run="bad"), dict(pack="macos"),
                        dict(version=2), dict(version=True), dict(script="false"), dict(revit_year="2025")]:
            invoke(dict(request, **invalid), refuse=True)
        invoke(request, refuse=True, extra=b"unexpected")
        # A check may not stage private files while handoff owns the slot.
        empty = json.dumps(dict(files=[], send=[], checking=True)).encode()
        files = dict(status, operation="files", project=str(uuid.uuid4()), bytes=len(empty))
        with scratch.with_name("runner.lock").open("a+b") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            busy = invoke(request)
            assert busy["busy"] and not busy["ready"] and "passed" not in busy
            invoke(files, refuse=True, extra=empty)
        # Even a request to discard everything stays inside runner staging.
        elsewhere = home / "other" / files["project"][:8]
        elsewhere.mkdir(parents=True)
        (elsewhere / "keep").touch()
        (home / ".sf-tests").symlink_to(elsewhere.parent)
        invoke(files, refuse=True, extra=empty)
        assert (elsewhere / "keep").is_file()
        (home / ".sf-tests").unlink()
        assert invoke(files, extra=empty)["files"]["ready"]
        runner = runpy.run_path(RUNNER)
        for pack, label in (("linux", "git version "), ("postgres", "PostgreSQL "), ("pm2", "PM2 ")):
            if pack == "pm2" and pack not in info["tools"]:
                continue
            request = setup(status, pack)
            result = invoke(request)
            for key in ("run", "machine", "protocol", "pack", "version", "revit_year"):
                assert result[key] == request[key]
            assert result["ready"] and result["passed"] and "log" not in result, result
            assert result["observed"].startswith(label) and len(result["observed"]) <= 160
            print("✓ Private paired setup", result["observed"], flush=True)
            if pack == "pm2":
                check_failure_cleanup(runner, home)
        nothing_outlives_a_check(invoke, status, home, scratch)
        synthetic_targets(runner, home, status)
        print("✓ Paired test protocol and simulated PowerShell, Revit and Xcode tools", flush=True)


if __name__ == "__main__":
    exercise()
