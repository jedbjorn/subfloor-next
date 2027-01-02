"""One-shot setup protocol fixtures, standalone or via integration.py --packs."""
from contextlib import nullcontext, redirect_stdout
import base64
import fcntl
import io
import json
import os
from pathlib import Path
import ctypes
import runpy
import select
import shutil
import subprocess
import sys
import tempfile
import time
from unittest.mock import patch
from types import SimpleNamespace
import uuid
import xml.etree.ElementTree as xml

RUNNER = "scripts/subfloor-dev-runner"


def stand_ins(runner, home):
    root = home / "example-probe"
    probes = {"usr/libexec/java_home": "", "usr/bin/xcode-select": 'test "$1" = -p && '}
    for name, prefix in probes.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(f'#!/bin/sh\n{prefix}test -f "$0.example-installed"\n')
        path.chmod(0o700)
    shell = """uname() { case "$1" in -s) echo Darwin;; -m) echo arm64;; esac; }
command() {
    case "$2" in java|git|gcc|python3) echo "/usr/bin/$2";; node) echo /opt/homebrew/bin/node;; *) return 1;; esac
}
"""
    script = shell + Path("src/runner/boxes/probe.sh").read_text()

    def probe():
        out = subprocess.run(["/bin/sh", "-s", "--", "example", "basic"], input=script, text=True,
                             env=dict(os.environ, SF_BOX_ROOT=str(root), HOME=str(root)),
                             check=True, capture_output=True).stdout
        return {line.removeprefix("os\ttool=") for line in out.splitlines() if line.startswith("os\ttool=")}

    assert probe() == {"node"}
    (root / "usr/libexec/java_home.example-installed").touch()
    assert probe() == {"java", "node"}
    (root / "usr/bin/xcode-select.example-installed").touch()
    assert probe() == {"java", "node", "git", "gcc", "python3"}
    executable = runner["executable"]
    with patch.dict(executable.__globals__, SYSTEM="windows"):
        with patch("shutil.which", return_value=r"C:\example\Microsoft\WINDOWSAPPS\python.exe"):
            assert executable("python") is None
        with patch("shutil.which", return_value=r"C:\example\Python\python.exe"):
            assert executable("python")


def wake_requests(runner):
    keep = runner["stay_awake"]
    namespace = keep.__wrapped__.__globals__
    flags = []
    def state(flag):
        flags.append(flag)
        return 1
    with patch.dict(namespace, SYSTEM="windows"), \
            patch.object(ctypes, "windll", SimpleNamespace(kernel32=SimpleNamespace(SetThreadExecutionState=state)), create=True):
        with keep():
            assert flags == [0x80000001]
        assert flags == [0x80000001, 0x80000000]
    with patch.dict(namespace, SYSTEM="macos"), patch("subprocess.Popen") as launch:
        with keep():
            assert launch.call_args.args[0] == ["/usr/bin/caffeinate", "-i", "-w", str(os.getpid())]
            launch.return_value.terminate.assert_not_called()
        launch.return_value.terminate.assert_called_once()
        launch.return_value.wait.assert_called_once()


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


def large_checkout(invoke, status, home):
    repo = home / "example-large"
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    path = "/".join(["example-" + "x" * 60] * 5 + ["example.bin"])
    sample = repo / path
    sample.parent.mkdir(parents=True)
    with sample.open("wb") as file:
        for _ in range(65):
            file.write(os.urandom(1024 * 1024))
    git = ["git", "-C", str(repo)]
    subprocess.run(git + ["add", "."], check=True)
    tree = subprocess.check_output(git + ["write-tree"], text=True).strip()
    pack = subprocess.check_output(git + ["pack-objects", "--stdout", "--revs", "--threads=1", "-q"],
                                   input=f"{tree}\n".encode())
    assert len(pack) > 64 * 1024 * 1024 and len(path) > 260
    result = invoke(dict(status, operation="verify", run=str(uuid.uuid4()), project=str(uuid.uuid4()),
                         tree=tree, bytes=len(pack), script=f"test -f '{path}'", packs=[]), extra=pack)
    assert result["passed"], result


def nothing_outlives_a_check(invoke, status, home, scratch):
    """What a check starts ends with it, or with the next request after a hard stop."""
    repo = home / "leftovers"
    git = ["git", "-C", str(repo)]
    subprocess.run(["git", "init", "-q", str(repo)], check=True)
    (repo / "file").write_text("text\n")
    (repo / ".gitignore").write_text("bin/\nobj/\nnode_modules/\n")
    subprocess.run(git + ["add", "file", ".gitignore"], check=True)
    tree = subprocess.run(git + ["write-tree"], check=True, capture_output=True, text=True).stdout.strip()
    pack = subprocess.run(git + ["pack-objects", "--stdout", "--revs", "-q"], input=f"{tree}\n".encode(),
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
    header = dict(status, operation="verify", project=str(uuid.uuid4()), tree=tree, bytes=len(pack), packs=[])
    ignored = "mkdir -p bin obj node_modules; touch bin/example obj/example node_modules/example"
    assert invoke(dict(header, run=str(uuid.uuid4()), script=ignored), extra=pack)["passed"]
    generated = invoke(dict(header, run=str(uuid.uuid4()), script="touch example-generated"), extra=pack)
    assert generated["passed"] and generated["untracked_paths"] == ["example-generated"], generated
    removed = invoke(dict(header, run=str(uuid.uuid4()), script="rm file"), extra=pack)
    assert not removed["passed"] and removed["changed_paths"] == ["file"], removed
    edited = invoke(dict(header, run=str(uuid.uuid4()), script=ignored + "; echo example >> file"), extra=pack)
    assert not edited["passed"] and edited["changed_paths"] == ["file"], edited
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
    scratch = pair.with_name("drive-workspaces")
    programs = home / "Program Files"
    for year in ("2024", "2026", "2027 Trial", "20XX"):
        path = programs / "Autodesk" / ("Revit " + year) / "Revit.exe"
        path.parent.mkdir(parents=True)
        path.touch()
    main = runner["main"]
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

    def command(argv, cwd, env, *, limit, timeout, end):
        assert cwd.parent == scratch and Path(env["HOME"]) == home
        assert end and limit <= 4096 and timeout <= 20 and "PM2_HOME" not in env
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

    def verify(request, revit, root, sdk):
        seen.append(revit.parent.name)
        assert sdk
        return {"unchanged": True}

    def desktop_check(header, request):
        assert json.loads(header) == request and request["bytes"] == 1
        data = io.TextIOWrapper(io.BytesIO(header + b"x"))
        with patch.object(sys, "stdin", data):
            main(desktop=True)
        return True

    def sdks(argv, **kwargs):
        if "-Command" in argv:
            assert argv[:3] == ["pwsh", "-NoProfile", "-NonInteractive"]
            assert "Win32_VideoController" in argv[-1]
            return subprocess.CompletedProcess(argv, 0, stdout=json.dumps({
                "os":"example Windows", "memory_bytes":16 * 2**30,
                "graphics":[{"name":"example GeForce", "dedicated":None}],
            }).encode())

        if argv == ["/usr/sbin/sysctl", "-n", "hw.memsize"]:
            return subprocess.CompletedProcess(argv, 0, stdout=b"8589934592\n")
        if argv == ["/usr/sbin/system_profiler", "SPDisplaysDataType", "-json"]:
            return subprocess.CompletedProcess(argv, 0, stdout=json.dumps({
                "SPDisplaysDataType":[{"sppci_model":"example GPU","spdisplays_vram_shared":"example"}],
            }).encode())
        assert argv[1:] == ["--list-sdks"] and kwargs["timeout"] == 5
        return subprocess.CompletedProcess(argv, 0, b"8.0.100 [example]\r\n")

    fake = dict(PAIR=pair, SYSTEM="windows", SHELL="pwsh", GIT="git", execute=command,
                runner_slot=lambda: nullcontext(True), recover_workspaces=lambda: scratch,
                windows_drive_job=lambda: None, verify=verify, stay_awake=nullcontext,
                desktop_check=desktop_check)
    with patch.dict(main.__globals__, fake), patch.object(sys, "argv", [RUNNER]), \
            patch.dict(os.environ, {"ProgramFiles": str(home / "example (x86)"), "ProgramW6432": str(programs),
                                    "HOME": str(home), "USERPROFILE": str(home), "TEMP": str(scratch)}), \
            patch("shutil.which", side_effect=lambda name: name), patch("subprocess.run", side_effect=sdks):
        info = invoke(status)
        assert info["tools"] == ["windows", "revit"] and info["test_packs"] == ["windows", "revit", "browser"]
        assert info["hardware"]["memory_bytes"] == 16 * 2**30
        assert info["hardware"]["graphics"] == [{"name":"example GeForce", "dedicated":True}]
        assert info["dotnet_sdk"] and info["revit_years"] == ["2024", "2026"]
        with patch("subprocess.run", return_value=subprocess.CompletedProcess([], 0, b"")):
            runtimes = invoke(status)
            assert not runtimes["dotnet_sdk"] and runtimes["tools"] == ["windows"]
            invoke(setup(status, "revit"), refuse=True)
        personal = home / ".dotnet" / "dotnet.exe"
        personal.parent.mkdir()
        personal.touch()
        def personal_sdk(argv, **kwargs):
            if argv[0] == str(personal):
                return sdks(argv, **kwargs)
            return subprocess.CompletedProcess(argv, 0, b"")
        with patch("subprocess.run", side_effect=personal_sdk):
            assert invoke(status)["dotnet_sdk"]
            env = {"PATH": "example"}
            runner["use_sdk"](env, main.__globals__["dotnet_sdk"]())
            assert env["PATH"].split(os.pathsep)[0] == str(personal.parent)
            assert env["DOTNET_ROOT"] == str(personal.parent)
        personal.unlink()
        with patch("shutil.which", return_value=None):
            missing = invoke(status)
            assert not missing["dotnet_sdk"] and missing["tools"] == ["windows"]
            assert missing["revit_years"] == info["revit_years"]
            invoke(setup(status, "revit"), refuse=True)
        assert invoke(setup(status, "windows"))["observed"] == "PowerShell 7.4.0 / Git 2.50.0.windows.1"
        invoke(setup(status, "windows", "2024"), refuse=True)
        invoke(setup(status, "revit", "2025"), refuse=True)
        pinned = invoke(setup(status, "revit", "2024"))
        assert pinned["observed"] == "Revit 2024 (24.1.0.5) / .NET SDK 8.0.100"
        assert pinned["revit_year"] == "2024"
        assert invoke(setup(status, "revit"))["observed"].startswith("Revit 2026 ")
        for action in ("verify", "drive"):
            header = dict(status, operation=action, packs=["windows", "revit"], revit_year="2024", bytes=1,
                          tree="1"*40, run=str(uuid.uuid4()), project=str(uuid.uuid4()), round=1)
            assert invoke(header)["revit_year"] == "2024"
            invoke(dict(header, revit_year="2025"), refuse=True)
        assert seen == ["Revit 2024", "Revit 2026", "Revit 2024", "Revit 2024"]
        assert not list(programs.rglob("*.addin"))
        main.__globals__.update(SYSTEM="macos", SHELL="/bin/sh")
        info = invoke(status)
        assert info["test_packs"] == ["macos", "browser"] and "postgres" in info["tools"]
        assert info["hardware"]["memory_bytes"] == 8 * 2**30
        assert info["hardware"]["graphics"] == [{"name":"example GPU", "dedicated":False}]
        invoke(setup(status, "pm2"), refuse=True)
        invoke(setup(status, "postgres"), refuse=True)
        assert invoke(setup(status, "macos"))["observed"] == "Xcode tools / Apple clang 16.0.0"
        for code, output in [(1, "Apple clang version 1.0"), (0, "private"), (0, "x"*9000)]:
            main.__globals__["execute"] = lambda *a, **k: (code, output)
            failed = invoke(setup(status, "macos"))
            assert not failed["passed"] and failed["observed"] == "" and failed["log"] == output


def powershell_command_scope():
    shell = shutil.which("pwsh") or shutil.which("powershell")
    if not shell:
        return
    helper = Path("scripts/windows-command.ps1").read_text()
    lines = helper.split("$launch = @(\n", 1)[1].split("\n        ) -join ' '", 1)[0].splitlines()
    launch = " ".join(line.strip()[1:-1].replace("''", "'") for line in lines)
    shell = [shell, "-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass"]
    env = dict(os.environ, SF_TASK_MARK="SF-example")
    with subprocess.Popen([*shell, "-Command", launch], env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        try:
            readable, _, _ = select.select([child.stdout], [], [], 5)
            assert readable
            ready, pid, stamp = child.stdout.readline().split()
            assert ready == b"ready" and int(pid) == child.pid and int(stamp) > 0
            _, error = child.communicate(base64.b64encode(b"exit 7") + b"\n", timeout=10)
            assert child.returncode == 7 and not error
        finally:
            if child.poll() is None:
                child.kill()

    with tempfile.TemporaryDirectory(prefix="packs-powershell-") as directory:
        path = Path(directory) / "example.ps1"
        for command, code, output, denied in [
            ("$failed=0; function Check($b){ if(!$b){ $script:failed++ } }; Check $false; if ($failed) { exit 1 }",
             1, b"", False),
            ("Invoke-ExampleUnknown; 'next'", 0, b"next", False),
            ("[int]::Parse('x'); 'next'", 0, b"next", False),
            ("1/$z; 'next'", 0, b"next", False),
            ("Get-Item -ExampleUnknown; 'next'", 0, b"next", False),
            ("throw [UnauthorizedAccessException]::new('example denied')", 1, b"", True),
            ("exit 7", 7, b"", False),
            ("if ($false) {} else {", 1, b"", False),
        ]:
            script = command + "\nif ($LASTEXITCODE) { exit $LASTEXITCODE }"
            path.write_text(script)
            on_disk = subprocess.run([*shell, "-File", str(path)], env=env, capture_output=True, timeout=15)
            in_memory = subprocess.run([*shell, "-Command", launch], env=env, capture_output=True, timeout=15,
                                       input=base64.b64encode(script.encode()) + b"\n")
            marker = b"SF-example permission"
            ready, _, actual = in_memory.stdout.replace(b"\r\n", b"\n").partition(b"\n")
            frame = ready.split()
            assert len(frame) == 3 and frame[0] == b"ready" and all(word.isdigit() for word in frame[1:]), (command, in_memory)
            assert on_disk.returncode == in_memory.returncode == code, (command, in_memory)
            assert on_disk.stdout.strip() == actual.replace(marker, b"").strip() == output, (command, actual)
            assert bool(on_disk.stderr) == bool(in_memory.stderr), (command, in_memory)
            # The flag is advisory. Windows PowerShell may omit it on exit.
            if denied and Path(shell[0]).stem == "pwsh":
                assert marker in actual, (command, actual)

    subprocess.run([*shell, "-File", "tests/windows-command-tree.ps1"], check=True, timeout=15)


def exercise():
    powershell_command_scope()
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
        assert info["ready"] and info["runner_version"] == runner["RUNNER_VERSION"] == "1.7.13" and info["setup_test"]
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
        large_checkout(invoke, status, home)
        synthetic_targets(runner, home, status)
        stand_ins(runner, home)
        wake_requests(runner)
        print("✓ Paired test protocol and simulated PowerShell, Revit and Xcode tools", flush=True)


if __name__ == "__main__":
    exercise()
