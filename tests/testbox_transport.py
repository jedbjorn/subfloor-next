#!/usr/bin/env python3
"""Stand-in for `tailscale` in the test box suites. Never opens a network
connection. Each test box is a directory acting as the box's root; commands
run inside it with SF_BOX_ROOT set and stub programs first on PATH."""
import json
import os
from pathlib import Path
import subprocess
import sys

HERE = Path(__file__).resolve().parent
FIXTURE_DEV = "@FIXTURE_DEV@"
args = sys.argv[1:]
# A VM-backed box is offline while its fake virsh domain is not running.
OFFLINE = HERE / "offline"
if args == ["status", "--json"]:
    status = json.loads((HERE / "status.json").read_text())
    for peer in status["Peer"].values():
        if (OFFLINE / peer["DNSName"].rstrip(".")).exists():
            peer["Online"] = False
    sys.stdout.write(json.dumps(status))
    sys.exit(0)
if args[:1] != ["ssh"]:
    os.execv(FIXTURE_DEV, [FIXTURE_DEV, *args])
assert len(args) == 3 and "@" in args[1] and not args[2].startswith("-"), args
user, host = args[1].split("@", 1)
root = HERE / "boxes" / host
if not root.is_dir() or (OFFLINE / host).exists():
    print("ssh: no route to " + host, file=sys.stderr)
    sys.exit(255)
with (HERE / "ssh.log").open("a") as log:
    log.write(json.dumps([user, host, args[2]]) + "\n")
home = root / "home" / user
env = {"HOME": str(home), "USER": user, "SF_BOX_ROOT": str(root), "LANG": "C.UTF-8",
       "PATH": f"{root}/fakebin:/usr/bin:/bin"}
drop = root / ".drop"
if drop.exists():
    # The connection dies while the command runs: it ran once, the host
    # never sees it finish.
    drop.unlink()
    proc = subprocess.run(["/bin/sh", "-c", args[2]], cwd=home, env=env, stdin=sys.stdin,
                          stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
    sys.stdout.buffer.write(proc.stdout[: len(proc.stdout) // 2])
    print("Connection to " + host + " closed by remote host.", file=sys.stderr)
    sys.exit(255)
os.chdir(home)
# A session of its own, as on a real box: ending the client only closes its input.
os.execve("/usr/bin/setsid", ["setsid", "--wait", "/bin/sh", "-c", args[2]], env)
