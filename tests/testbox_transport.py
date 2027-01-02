#!/usr/bin/env python3
"""Stand-in for `tailscale` in the test box suites. Never opens a network
connection. Each test box is a directory acting as the box's root; commands
run inside it with SF_BOX_ROOT set and stub programs first on PATH."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent
FIXTURE_DEV = "@FIXTURE_DEV@"
args = sys.argv[1:]
# A VM-backed box is offline while its fake virsh domain is not running.
OFFLINE = HERE / "offline"
if args == ["status", "--json"]:
    gate = HERE / "hold-status"
    if gate.exists():
        gate.write_text("held")
        while gate.exists():
            time.sleep(.05)
    status = json.loads((HERE / "status.json").read_text())
    for peer in status["Peer"].values():
        if (OFFLINE / peer["DNSName"].rstrip(".")).exists():
            peer["Online"] = False
    sys.stdout.write(json.dumps(status))
    sys.exit(0)
if args[:1] != ["ssh"]:
    os.execv(FIXTURE_DEV, [FIXTURE_DEV, *args])
# As the real client: it keeps the tailnet's host keys in the home folder and
# does not start without one. The server's own folder, never the person's.
config = os.environ.get("XDG_CONFIG_HOME") or (os.environ.get("HOME") and os.environ["HOME"] + "/.config")
if not config:
    sys.exit("neither $XDG_CONFIG_HOME nor $HOME are defined")
assert Path(config).parent.name == "tailscale-home", config
keys = Path(config) / "tailscale/ssh_known_hosts"
keys.parent.mkdir(mode=0o700, parents=True, exist_ok=True)
keys.write_text("")
if (HERE / "no-ssh").exists():
    sys.exit("no system 'ssh' command found: exec: \"ssh\": executable file not found in $PATH")
# What follows the name goes to OpenSSH: none of the person's settings or keys.
options, command = args[2:-1], args[-1]
assert options == ["-F", "none", "-T", "-oBatchMode=yes", "-oIdentityFile=none",
                   "-oServerAliveInterval=15", "-oServerAliveCountMax=4"], args
assert "@" in args[1] and not command.startswith("-"), args
user, host = args[1].split("@", 1)
status = HERE / "status.json"
peers = json.loads(status.read_text())["Peer"] if status.exists() else {}
platform = next((p["OS"].lower() for p in peers.values() if p["DNSName"].rstrip(".") == host), "linux")
if platform == "windows":
    sys.exit("Windows does not offer Tailscale SSH")
root = HERE / "boxes" / host
if not root.is_dir() or (OFFLINE / host).exists():
    print("ssh: no route to " + host, file=sys.stderr)
    sys.exit(255)
home = root / "home" / user
if not home.is_dir():
    print(f'tailscale: tailnet policy does not permit you to SSH as user "{user}"\n'
          "Connection closed by UNKNOWN port 65535", file=sys.stderr)
    sys.exit(255)
times = root / "connection-times"
if times.exists():
    with times.open("a") as log:
        log.write(str(time.monotonic_ns()) + "\n")
with (HERE / "ssh.log").open("a") as log:
    log.write(json.dumps([user, host, command]) + "\n")
env = {"HOME": str(home), "USER": user, "SF_BOX_ROOT": str(root), "LANG": "C.UTF-8",
       "PATH": f"{root}/fakebin:/usr/bin:/bin"}
if (root / "test-path").is_dir():
    env["PATH"] = f"{root}/fakebin:{root}/test-path"
if platform in ("macos", "darwin"):
    tools = root / "bsd-bin"
    assert tools.is_dir(), "Mac fixture needs BSD tools on PATH"
    env["PATH"] = f"{tools}:" + env["PATH"]
malformed = root / ".bad-probe"
if "sh -s -- box-probe" in command and (root / ".silent-probe").exists():
    sys.stdin.buffer.read()
    sys.exit(255)
if "sh -s -- box-probe" in command and malformed.exists():
    sys.stdin.buffer.read()
    # Keep failing long enough to show the waiting run its real error.
    # This resembles an old guest whose login script prints before the probe.
    mark = command.split()[1]
    print("example unreadable receipt from the guest")
    print(f"{mark} start", file=sys.stderr)
    print(malformed.read_text(), file=sys.stderr)
    print(f"{mark} 0", file=sys.stderr)
    sys.exit(0)
missing = root / ".missing-sandbox"
if missing.exists() and command.endswith(" tagged"):
    # One real status response with the capabilities the Linux runner loses
    # when /usr/bin/bwrap is absent. Leave the host's own tools untouched.
    result = subprocess.run(["/bin/sh", "-c", command], cwd=home, env=env, stdin=sys.stdin,
                            check=True, stdout=subprocess.PIPE)
    probe = json.loads(result.stdout)
    assert probe["ready"] and probe["setup_test"] and probe["platform"] == "linux"
    missing.unlink()
    print(json.dumps(dict(probe, live_drive=0, setup_test=False, test_packs=[])))
    sys.exit(0)
drop = root / (".drop-check" if "echo once" in command else ".drop")
if drop.exists():
    # The connection dies while the command runs: it ran once, the host
    # never sees it finish.
    drop.unlink()
    broker = "exec /bin/sh -c " in command and " sf SF-" in command
    if broker:
        import select
        import threading
        mark = command.rsplit(" sf ", 1)[1].split()[0].encode()
        proc = subprocess.Popen(["/bin/sh", "-c", command], cwd=home, env=env,
                                stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        def feed():
            fd = sys.stdin.fileno()
            while proc.poll() is None:
                ready, _, _ = select.select([fd], [], [], 0.05)
                if not ready:
                    continue
                chunk = os.read(fd, 65536)
                if not chunk:
                    break
                try:
                    proc.stdin.write(chunk)
                    proc.stdin.flush()
                except (BrokenPipeError, OSError):
                    break
            try:
                proc.stdin.close()
            except OSError:
                pass
        thread = threading.Thread(target=feed)
        thread.start()
        while line := proc.stdout.readline():
            if line.startswith(mark + b" ") and not line.startswith(mark + b" start"):
                break
            sys.stdout.buffer.write(line)
            sys.stdout.buffer.flush()
        proc.wait()
        thread.join(timeout=1)
    else:
        proc = subprocess.run(["/bin/sh", "-c", command], cwd=home, env=env, stdin=sys.stdin,
                              stdout=subprocess.PIPE, stderr=subprocess.DEVNULL)
        sys.stdout.buffer.write(proc.stdout[: len(proc.stdout) // 2])
    print("Connection to " + host + " closed by remote host.", file=sys.stderr)
    sys.exit(255)
slow = HERE / "slow-send"
if slow.exists() and "head -c" in command:
    # A large first send: its bytes arrive with time between them.
    slow.unlink()
    data = sys.stdin.buffer.read()
    proc = subprocess.Popen(["/bin/sh", "-c", command], cwd=home, env=env, stdin=subprocess.PIPE)
    at = data.index(b"\n") + 2
    proc.stdin.write(data[:at])
    proc.stdin.flush()
    time.sleep(3)
    proc.stdin.write(data[at:])
    proc.stdin.close()
    sys.exit(proc.wait())
os.chdir(home)
# A session of its own, as on a real box: ending the client only closes its input.
os.execve("/usr/bin/setsid", ["setsid", "--wait", "/bin/sh", "-c", command], env)
