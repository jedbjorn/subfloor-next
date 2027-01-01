#!/usr/bin/python3 -I
"""Private virsh, Tailscale and SSH fixture shared by Rust and archive tests."""
import fcntl
import json
import os
from pathlib import Path
import shlex
import shutil
import signal
import sys
import time
import uuid

state = Path(__file__).parent
args = sys.argv[1:]
trace = state / "baseline-trace"
LIBVIRT = state / "libvirt"


def libvirt(args):
    """A fake qemu:///system: domains with power state and internal snapshots.

    State lives in libvirt/domains.json. A domain may name a folder ("root")
    that acts as its disk: a snapshot copies it and a revert restores it. A
    domain may also name a marker file ("offline") that exists while it is not
    running, so a fake tailnet can show the guest offline. libvirt/inject.json
    maps an operation to "refuse", "unknown" (done, then the connection
    drops), "kill" (done, then the client dies), "hang" or "ignore" (shutdown
    accepted, guest keeps running); each injection is used once, a list one by
    one. Every call is appended to libvirt/calls.log."""
    with (LIBVIRT / "lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        with (LIBVIRT / "calls.log").open("a") as log:
            log.write(json.dumps(args) + "\n")
        domains = json.loads((LIBVIRT / "domains.json").read_text())
        readonly = args[0] == "--readonly"
        if readonly:
            assert args[:3] == ["--readonly", "--connect", "qemu:///system"], args
            words = args[3:]
        else:
            assert args[:2] == ["-c", "qemu:///system"], args
            words = args[2:]
        verb, rest = words[0], words[1:]
        options = {}
        flags = []
        i = 0
        while i < len(rest):
            assert rest[i].startswith("--"), rest
            if rest[i] in ("--all", "--atomic") or (rest[i] == "--name" and verb != "snapshot-create-as"):
                flags.append(rest[i])
                i += 1
            else:
                assert not rest[i + 1].startswith("-"), rest
                options[rest[i]] = rest[i + 1]
                i += 2
        inject = {}
        injections = LIBVIRT / "inject.json"
        if injections.exists():
            inject = json.loads(injections.read_text())
        effect = inject.pop(verb, None)
        if isinstance(effect, list):
            effect, *later = effect
            if later:
                inject[verb] = later
        if effect:
            injections.write_text(json.dumps(inject))

        def fail(message):
            print("error: " + message, file=sys.stderr)
            sys.exit(1)

        def save():
            # In one step: the tests read it without the lock.
            (LIBVIRT / "domains.new").write_text(json.dumps(domains, indent=1))
            (LIBVIRT / "domains.new").replace(LIBVIRT / "domains.json")

        if verb == "list":
            assert flags == ["--all", "--name"] and not options
            print("\n".join(sorted(domains)) + "\n")
            return
        name = options.get("--domain")
        # As in virsh, a UUID stands for its domain.
        name = next((n for n, d in domains.items() if d.get("uuid") == name), name)
        dom = domains.get(name)
        if dom is None:
            if readonly and verb == "domstate":
                print("shut off")
                return
            fail(f"failed to get domain '{name}'")
        assert not readonly or verb == "domstate", args
        if effect == "refuse":
            fail("internal error: the fixture refused " + verb)
        if effect == "hang":
            lock.close()
            time.sleep(600)
        snaps = dom.setdefault("snapshots", {})
        store = LIBVIRT / "snapshots" / name

        def power(value):
            dom["state"] = value
            marker = dom.get("offline")
            if marker:
                if value == "running":
                    Path(marker).unlink(missing_ok=True)
                else:
                    Path(marker).parent.mkdir(parents=True, exist_ok=True)
                    Path(marker).touch()

        def snapshot(key):
            snap = snaps.get(options.get(key))
            if snap is None:
                fail(f"Domain snapshot not found: no domain snapshot with matching name '{options.get(key)}'")
            return options[key], snap

        if verb == "domstate":
            print(dom["state"])
        elif verb == "dumpxml":
            identity = dom.get("uuid") or uuid.uuid5(uuid.NAMESPACE_DNS, name)
            print(f"<domain type='kvm'>\n  <name>{name}</name>\n  <uuid>{identity}</uuid>\n"
                  f"  <memory unit='KiB'>{dom.get('memory_mb', 1024) * 1024}</memory>\n</domain>")
        elif verb == "start":
            if dom["state"] == "running":
                fail("Requested operation is not valid: domain is already running")
            power("running")
            # A disk that no longer boots: the VM runs, the guest never comes up.
            if dom.get("root") and (Path(dom["root"]) / ".no-boot").exists():
                Path(dom["offline"]).touch()
        elif verb == "shutdown":
            if dom["state"] != "running":
                fail("Requested operation is not valid: domain is not running")
            if effect != "ignore":
                power("shut off")
            print(f"Domain '{name}' is being shutdown")
        elif verb == "destroy":
            if dom["state"] != "running":
                fail("Requested operation is not valid: domain is not running")
            power("shut off")
        elif verb == "snapshot-list":
            assert flags == ["--name"]
            print("\n".join(sorted(snaps, key=lambda s: snaps[s]["created"])) + "\n")
        elif verb == "snapshot-dumpxml":
            key, snap = snapshot("--snapshotname")
            disk = "internal" if snap.get("location", "internal") == "internal" else "external"
            memory = "no" if snap["state"] == "shutoff" else "internal"
            print(f"<domainsnapshot>\n  <name>{key}</name>\n  <state>{snap['state']}</state>\n"
                  f"  <creationTime>{snap['created']}</creationTime>\n  <memory snapshot='{memory}'/>\n"
                  f"  <disks>\n    <disk name='vda' snapshot='{disk}'/>\n  </disks>\n"
                  f"  <domain type='kvm'><name>{name}</name><devices><disk type='file' device='disk'/>"
                  f"</devices></domain>\n</domainsnapshot>")
        elif verb == "snapshot-create-as":
            key = options["--name"]
            assert flags == ["--atomic"], flags
            if key in snaps:
                fail(f"operation failed: domain snapshot '{key}' already exists")
            if dom["state"] != "shut off":
                fail("Operation not supported: live snapshot is not supported with this CPU")
            if dom.get("root"):
                shutil.copytree(dom["root"], store / key, symlinks=True)
            snaps[key] = {"state": "shutoff", "created": int(time.time()), "location": "internal"}
        elif verb == "snapshot-revert":
            key, snap = snapshot("--snapshotname")
            if dom.get("root"):
                root = Path(dom["root"])
                # Replacing a VM disk doesn't depend on whether the guest
                # made an input directory read-only.
                for directory, _, _ in os.walk(root):
                    os.chmod(directory, 0o700, follow_symlinks=False)
                shutil.rmtree(root)
                shutil.copytree(store / key, root, symlinks=True)
            power("running" if snap["state"] == "running" else "shut off")
        elif verb == "snapshot-delete":
            key, _ = snapshot("--snapshotname")
            del snaps[key]
            shutil.rmtree(store / key, ignore_errors=True)
        else:
            fail("unknown command " + verb)
        save()
        if effect == "unknown":
            fail("Disconnected from qemu:///system due to end of file")
        if effect == "kill":
            sys.stdout.flush()
            os.kill(os.getpid(), signal.SIGKILL)


if (args[:2] == ["-c", "qemu:///system"] or args[:1] == ["--readonly"]) and LIBVIRT.is_dir():
    libvirt(args)
elif args[0] == "status":
    assert args == ["status", "--json"]
    # Removal between the availability probe and SSH.
    if (state / "remove").exists():
        (state / "dev_ssh_config").unlink(missing_ok=True)
    status = (state / "tailnet").read_text()
    # Only the two actual runner inspections count. Pool discovery also polls
    # status and the host now fingerprints the guest before lending it.
    arm = state / "baseline-arm"
    if arm.exists() and trace.read_text().split() == ["status", "status"]:
        (state / "baseline-gate").touch()
        until = time.monotonic() + 5
        while arm.exists() and time.monotonic() < until:
            time.sleep(.01)
        assert not arm.exists()
        if (state / "baseline-offline").exists():
            offline = json.loads(status)
            offline["Peer"]["builder"]["Online"] = False
            status = json.dumps(offline)
    print(status)
elif args[0] == "ssh":
    script = str(state / "box-ssh")
    os.execv(script, [script, *args])
elif args[0] == "-G":
    assert args[-2:] == ["--", "dev-builder"]
    print("hostname guest.example.ts.net")
else:
    (state / "contact").touch()
    gate = state / "hold-transport"
    if gate.exists():
        gate.write_text("held")
        while gate.exists():
            time.sleep(.05)
    assert args[-3:-1] == ["--", "dev-builder"]
    assert args[:1] == ["-F"]
    assert {"-T", "-oStrictHostKeyChecking=yes", "-oForwardAgent=no", "-oBatchMode=yes",
            "-oConnectTimeout=5", "-oServerAliveInterval=15", "-oServerAliveCountMax=4",
            "-oClearAllForwardings=yes"}.issubset(args)
    if args[1] == "none":
        assert {"-oUser=sfdev", "-oIdentitiesOnly=yes", "-oIdentityFile=~/.ssh/dev",
                "-oUpdateHostKeys=no", "-oPort=22", "-oPreferredAuthentications=publickey"}.issubset(args)
        assert "-oHostName=guest.example.ts.net" in args
    else:
        assert Path(args[1]) == state / "dev_ssh_config"
        assert args[-1] == "subfloor-dev-runner"
    home = (state / "guest").resolve()
    os.environ["HOME"] = str(home)
    os.environ["PATH"] = str(state / "bin") + ":/usr/bin:/bin"
    if args[-1] == "subfloor-dev-runner":
        runner = str(state / "bin" / args[-1])
        os.execv(runner, [runner])
    action = shlex.split(args[-1])
    assert action[:3] == ["/usr/bin/python3", "-IS", "-c"] and len(action[5]) == 64
    if action[4] == "upgrade":
        # Replacing an installed runner names the digests the server pinned.
        assert len(action) == 7 and all(len(pin) == 64 for pin in action[6].split(","))
    else:
        assert len(action) == 6 and action[4] in ("install", "run")
    if trace.exists() and action[4] == "run":
        import subprocess
        request = sys.stdin.buffer.read()
        operation = json.loads(request.split(b"\n", 1)[0])["operation"]
        result = subprocess.run(action, input=request)
        with trace.open("a") as out:
            print(operation, file=out)
        sys.exit(result.returncode)
    os.execv(action[0], action)
