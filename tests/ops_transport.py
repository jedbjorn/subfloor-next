#!/usr/bin/python3 -I
"""Private virsh, Tailscale and SSH fixture shared by Rust and archive tests."""
import os
from pathlib import Path
import shlex
import sys

state = Path(__file__).parent
args = sys.argv[1:]
if args[0] == "--readonly":
    assert args == ["--readonly", "--connect", "qemu:///system", "domstate", "--domain", "builder-01"]
    if (state / "remove").exists():
        (state / "dev_ssh_config").unlink()
    print((state / "vm").read_text())
elif args[0] == "status":
    assert args == ["status", "--json"]
    print((state / "tailnet").read_text())
else:
    (state / "contact").touch()
    assert args[-3:-1] == ["--", "dev-builder"]
    assert args[:1] == ["-F"]
    assert {"-T", "-oStrictHostKeyChecking=yes", "-oForwardAgent=no", "-oBatchMode=yes",
            "-oConnectTimeout=5", "-oClearAllForwardings=yes"}.issubset(args)
    if args[1] == "none":
        assert {"-oUser=sfdev", "-oIdentitiesOnly=yes", "-oIdentityFile=~/.ssh/dev",
                "-oUpdateHostKeys=no", "-oPort=22", "-oPreferredAuthentications=publickey"}.issubset(args)
        assert not {"-oHostName=192.168.122.44", "-oHostName=guest.example.ts.net"}.isdisjoint(args)
    else:
        assert Path(args[1]) == state / "dev_ssh_config"
        assert args[-1] == "subfloor-dev-runner"
    home = state / "guest"
    os.environ["HOME"] = str(home)
    os.environ["PATH"] = str(state / "bin") + ":/usr/bin:/bin"
    if args[-1] == "subfloor-dev-runner":
        runner = str(state / "bin" / args[-1])
        os.execv(runner, [runner])
    action = shlex.split(args[-1])
    assert len(action) == 6 and action[:3] == ["/usr/bin/python3", "-IS", "-c"]
    assert action[4] in ("install", "run") and len(action[5]) == 64
    os.execv(action[0], action)
