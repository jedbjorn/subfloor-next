#!/usr/bin/env python3
"""Stand-in for `ssh` in the --ssh-broker suite. Never opens a network
connection. Each alias is a folder acting as that machine's home; its command
runs in a session of its own, as on a real server: ending the client only
closes its input."""
import base64
import json
import os
from pathlib import Path
import re
import sys
import time

HERE = Path(__file__).resolve().parent
args = sys.argv[1:]
options = []
if not args[0].startswith("-"):
    # The same inventory, setup and cleanup as the test-box fixture. For
    # broker operations use our command/desktop simulator and its trace.
    address = args[1].removeprefix("sf-test@") if args[0] == "ssh" else None
    aliases = json.loads((HERE / "aliases.json").read_text())
    alias = next((a for a, host in aliases.items() if host == address), None)
    if not alias or args[-1].startswith("echo SFEXIT-"):
        transport = str(HERE.parent / "testbox/tailscale")
        os.execv(transport, [transport, *args])
    assert args[1] == "sf-test@" + address and "-oIdentityFile=none" in args
    command = [args[-1]]
else:
    at = args.index("--")
    options, alias, command = args[:at], args[at + 1], args[at + 2:]
    assert options[options.index("-F") + 1].endswith("/dev_ssh_config") or options[:2] == ["-F", "none"], options
    assert {"-oBatchMode=yes", "-oStrictHostKeyChecking=yes", "-oServerAliveInterval=15",
            "-oServerAliveCountMax=4"} <= set(options), options
    if "-G" in options:
        assert not command, args
        print("user dev\nhostname " + json.loads((HERE / "aliases.json").read_text())[alias] + "\nport 22")
        sys.exit(0)
home = HERE / alias
if alias == "studio-ssh":
    assert options[:2] == ["-F", "none"] and "-oUser=example" in options, options
with (HERE / "ssh.log").open("a") as log:
    log.write(json.dumps([alias, command]) + "\n")
if (home / ".unknown").exists():
    print("No ED25519 host key is known for " + alias + " and you have requested strict checking.\n"
          "Host key verification failed.", file=sys.stderr)
    sys.exit(255)
if (home / ".silent").exists():
    sys.exit(255)
assert len(command) == 1, command
os.chdir(home)
if command == ["dos-win-mcp attach"]:
    os.execve(sys.executable, [sys.executable, "-I", "-B", str(HERE / "desktop.py")],
              {"PATH": "/usr/bin:/bin", "LANG": "C.UTF-8"})
if alias == "studio-ssh":
    if command == ["subfloor-dev-runner"]:
        if Path("example-hang-clear").exists():
            header = json.loads(sys.stdin.buffer.readline())
            assert header["operation"] == "files"
            body = json.loads(sys.stdin.buffer.read(header["bytes"]))
            assert body == {"files": [], "send": [], "checking": True}
            Path("example-cleanup-pid").write_text(str(os.getpid()))
            time.sleep(180)
            sys.exit(1)
        os.execv(sys.executable, [sys.executable, "-I", "-B", str(HERE / "windows-runner.py"),
                                str(HERE / "subfloor-dev-runner"), str(home), str(home / "runner.log")])
    encoded = command[0].removeprefix("powershell -NoProfile -NonInteractive -EncodedCommand ")
    bootstrap = base64.b64decode(encoded).decode("utf-16le")
    assert "-ExecutionPolicy Bypass -File" in bootstrap and "$i.UseShellExecute = $false" in bootstrap
    assert "$i.Environment" not in bootstrap
    mark = re.search(r"^\$m = '(SF-[0-9a-f]+)'", bootstrap).group(1)
    print(f"{mark} start", flush=True)
    line = sys.stdin.readline().rstrip()
    if line.startswith("$env:SF_TEST_FILES = "):
        folder = Path(line.split(" = ", 1)[1].strip("'"))
        assert (folder / "example.txt").read_bytes() == b"example"
        line = sys.stdin.readline().rstrip()
    assert line in ("Write-Output $env:EXAMPLE", "Write-Output 'example hold'")
    assert sys.stdin.readline().rstrip() == mark
    if line.endswith("'example hold'"):
        deadline = time.monotonic() + 25
        while not Path("example-release").exists():
            assert time.monotonic() < deadline
            time.sleep(.025)
    print(f"example\n\n{mark} 0", flush=True)
    sys.exit(0)
os.execve("/usr/bin/setsid", ["setsid", "--wait", "/bin/sh", "-c", command[0]],
          {"HOME": str(home), "USER": "dev", "LANG": "C.UTF-8", "PATH": "/usr/bin:/bin"})
