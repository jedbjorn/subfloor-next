#!/usr/bin/env python3
"""Stand-in for `ssh` in the --ssh-broker suite. Never opens a network
connection. Each alias is a folder acting as that machine's home; its command
runs in a session of its own, as on a real server: ending the client only
closes its input."""
import base64
import json
import os
import re
import shlex
from pathlib import Path
import sys
from threading import Thread
import time

HERE = Path(__file__).resolve().parent
args = sys.argv[1:]
if not args[0].startswith("-"):
    # The same inventory, setup and cleanup as the test-box fixture. For
    # broker operations use our command/desktop simulator and its trace.
    address = args[1].removeprefix("sf-test@") if args[0] == "ssh" else None
    aliases = json.loads((HERE / "aliases.json").read_text())
    alias = next((a for a, host in aliases.items() if host == address), None)
    if alias == "studio-ssh":
        sys.exit("Windows does not offer Tailscale SSH")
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
    # Stand in for the Windows command line. No sh parses these arguments.
    if command[0].startswith("powershell "):
        script = base64.b64decode(command[0].split()[-1]).decode("utf-16le")
        assert re.search(r"\$q\s*=\s*\$input", script) and "$q.MoveNext()" in script
        if "while ($q.MoveNext()) {}" in script:
            sys.stdin.read()
            sys.exit(0)
        mark = re.search(r"SF-[0-9a-f]{32}", script)[0]
        print(mark + " start", flush=True)
        incoming, outgoing = os.pipe()

        def deliver():
            with os.fdopen(outgoing, "w", encoding="ascii", buffering=1) as pipe:
                # The box's input arrives after its PowerShell has started reading.
                time.sleep(.35)
                for line in sys.stdin:
                    pipe.write(line)
                    if line.strip() == mark + " go":
                        break

        Thread(target=deliver, daemon=True).start()
        with os.fdopen(incoming, encoding="ascii") as pipe:
            wrapper = []
            for line in pipe:
                if line.strip() == mark + " run end":
                    break
                wrapper.append(line.strip())
            assert "$admin = $false" in base64.b64decode("".join(wrapper), validate=True).decode("utf-8")
            helper = []
            for line in pipe:
                if line.strip() == mark + " helper end":
                    break
                helper.append(line.strip())
            support = base64.b64decode("".join(helper), validate=True).decode("utf-8")
            assert "$definition.Principal.RunLevel = 0 # Limited" in support
            prepare = False
            chunks = []
            for line in pipe:
                if line.strip() == mark:
                    break
                if line.strip() == mark + " prepare":
                    prepare = True
                    continue
                if line.strip().startswith(mark + " work "):
                    continue
                chunks.append(line.strip())
            else:
                sys.exit(1)
            assert all(len(chunk) <= 1000 for chunk in chunks)
            data = base64.b64decode("".join(chunks), validate=True).decode("utf-8")
            answer = re.fullmatch(r"echo '(example [^']+)'; exit (\d+)", data.splitlines()[-1])
            assert answer, data
            print(mark + " read", flush=True)
            if pipe.readline().strip() != mark + " go":
                sys.exit(1)
        if prepare:
            print("\n" + mark + " prepared", flush=True)
        print(f"{answer[1]}\n\n{mark} {answer[2]}", flush=True)
        sys.exit(0)
    if not command[0].startswith("python -IS "):
        sys.exit("Windows cannot run this command")
    argv = shlex.split(command[0])
    os.execve(sys.executable, [sys.executable, *argv[1:]],
              {"HOME": str(home), "USERPROFILE": str(home), "PATH": "/usr/bin:/bin", "LANG": "C.UTF-8"})
os.execve("/usr/bin/setsid", ["setsid", "--wait", "/bin/sh", "-c", command[0]],
          {"HOME": str(home), "USER": "dev", "LANG": "C.UTF-8", "PATH": "/usr/bin:/bin"})
