#!/usr/bin/env python3
"""Opt-in live check of a snapshot test box on this server's own libvirt.

It reverts, boots and powers off a real VM. Run it only on a VM you have set
aside for this, with the VM shut off and its tailnet device tagged
tag:sf-test with a Tailscale SSH rule for the box account:

    python3 tests/live_testbox.py --domain testbox1 --snapshot clean \\
        --box box1.example.ts.net --yes-this-reverts testbox1

Use an isolated inventory with only this tagged guest. The disposable server
from tests/integration.py uses the real virsh and tailscale, discovers the
device, adopts its snapshot, lets the fixture agent take it fresh, run commands, send its
checkout, save a Ready image, release it and take it again from Ready and from
Fresh. Then it checks that the VM is off, reverted to the server's Fresh
image and that the adopted snapshot is unchanged. The server's own snapshots
(sf-fresh-N, sf-ready-ID-N) stay on the VM; the script prints how to remove them.
When a local server is running, its CLI checks for active assignments before
the test. No model is called."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

VIRSH = "/usr/bin/virsh"
NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,63}$")


def read(*args):
    """Read-only virsh only."""
    return subprocess.run([VIRSH, "--readonly", "-c", "qemu:///system", *args], check=True,
                          capture_output=True, text=True, timeout=30).stdout


def created(domain, snapshot):
    xml = read("snapshot-dumpxml", "--domain", domain, "--snapshotname", snapshot)
    found = re.search(r"<creationTime>(\d+)</creationTime>", xml)
    return found and found.group(1)


def in_service(machines, peer, domain):
    """A name alone cannot tell us whether this is somebody's dev target."""
    dns = peer["DNSName"].lower().rstrip(".")
    addresses = {dns, dns.split(".")[0], peer["HostName"].lower(), *(peer.get("TailscaleIPs") or [])}
    for machine in machines:
        box = machine.get("box") or {}
        if box.get("vm") == domain:
            return True
        # This test requires exactly one tagged guest. Its previous address
        # may survive a rename on an older server or a private SSH alias.
        if machine.get("pooled") or box or (machine.get("address") or "").lower().rstrip(".") in addresses:
            if any(machine.get(k) for k in ("selected", "paused", "in_flight", "queued", "follow_ups")):
                return True
            if box.get("holder") or box.get("waiting") or box.get("upkeep") or box.get("state") == "needs_look":
                return True
    return False


def check_local_assignments(peer, domain):
    state = Path(os.environ.get("SF_STATE") or
                 Path(os.environ.get("XDG_STATE_HOME") or Path.home() / ".local/state") / "subfloor-next")
    if not (state / "subfloord.pid").exists():
        return
    cli = Path(__file__).resolve().parents[1] / "scripts/subfloor"
    inventory = json.loads(subprocess.check_output([cli, "cli", "machine", "list"], timeout=15))
    if in_service(inventory["machines"], peer, domain):
        sys.exit("Use a disposable guest. This VM is already managed, selected for dev or in use.")


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("--domain", required=True, help="the libvirt domain on this server")
    parser.add_argument("--snapshot", required=True, help="an offline snapshot of it to adopt")
    parser.add_argument("--box", required=True, help="the VM's Tailscale name, e.g. box1.example.ts.net")
    parser.add_argument("--account", default="sf-test", help="the box account (default sf-test)")
    parser.add_argument("--yes-this-reverts", dest="consent", metavar="DOMAIN",
                        help="repeat the domain name to allow reverting it")
    args = parser.parse_args()
    if args.consent != args.domain:
        sys.exit(f"This reverts {args.domain}. Run again with --yes-this-reverts {args.domain}.")
    args.box = args.box.rstrip(".")
    status = json.loads(subprocess.check_output(["/usr/bin/tailscale", "status", "--json"], timeout=30))
    tagged = [p for p in status["Peer"].values() if "tag:sf-test" in (p.get("Tags") or [])]
    if len(tagged) != 1 or tagged[0].get("DNSName", "").rstrip(".") != args.box:
        sys.exit("Use an isolated inventory with only the designated test VM tagged, and its exact Tailscale DNS name.")
    if tagged[0].get("Online") is not False:
        sys.exit("The named Tailscale guest must be offline before this reset test.")
    check_local_assignments(tagged[0], args.domain)
    for value in (args.domain, args.snapshot):
        if not NAME.match(value):
            sys.exit("Use the exact domain and snapshot names from virsh.")
    if read("domstate", "--domain", args.domain).strip() != "shut off":
        sys.exit(f"Shut {args.domain} down first.")
    if args.snapshot not in read("snapshot-list", "--domain", args.domain, "--name").split():
        sys.exit(f"{args.domain} has no snapshot named {args.snapshot}.")
    config = {"domain": args.domain, "snapshot": args.snapshot, "box": args.box, "account": args.account,
              "created": created(args.domain, args.snapshot)}
    env = {**os.environ, "SF_TESTBOX_LIVE": json.dumps(config)}
    root = Path(__file__).resolve().parents[1]
    sys.exit(subprocess.run([sys.executable, str(root / "tests/integration.py"), "--testbox"], env=env).returncode)


def drive(h, project, config):
    """Called by testbox.exercise inside the disposable server."""
    import testbox
    api = h.request
    domain, snapshot = config["domain"], config["snapshot"]
    machine = testbox.discovered(h, config["box"])
    listed = api(f"projects/{project['id']}/environments")["boxes"]
    assert [b["id"] for b in listed] == [machine], "the live test requires an isolated guest"
    url = f"machines/{machine}/test-box"
    assert domain in [v["name"] for v in api(url + "/vms")["vms"]], "the domain is not listed"
    assert snapshot in [s["name"] for s in api(url + "/snapshots?vm=" + domain)["snapshots"]], \
        "the snapshot is not offline and internal"
    box = testbox.Box(h, machine, project["id"], project["id"])
    adoption = {"revision": box.owner()["revision"], "reset": "snapshots", "vm": domain, "snapshot": snapshot}
    with testbox.broken_client(h):
        assert api(url, adoption, status=400, timeout=600)["error"] == testbox.NO_CLIENT
    print("✓ A client without a home folder is named as such", flush=True)
    assert api(url, {**adoption, "account": "nosuch"}, status=400, timeout=600)["error"] == \
        "The test box refused the connection. Check its Tailscale SSH rule and account."
    assert read("domstate", "--domain", domain).strip() == "shut off"
    print("✓ An account the tailnet policy does not allow is a refusal", flush=True)

    started = time.monotonic()
    print("Adopting: revert, boot, health check, power off, save the Fresh image…", flush=True)
    api(url, {**adoption, "account": config["account"]}, timeout=600)
    view = next(m for m in api("machines")["machines"] if m["id"] == machine)["box"]
    fresh = "sf-fresh-" + str(view["images"][0]["gen"])
    assert view["power"] == "off" and read("domstate", "--domain", domain).strip() == "shut off"
    print(f"✓ Adopted {snapshot} as {fresh} in {time.monotonic() - started:.0f} s", flush=True)

    run = box.start("live")
    result = box.record("live", timeout=1800)
    assert result["take"]["state"] == "held" and result["take"]["mode"] == "snapshots", result["take"]
    assert result["run"]["state"] == "exited" and result["run"]["output"]["stdout"].strip() == "Linux", result["run"]
    assert result["code"]["exit_code"] == 3, result["code"]
    assert (result["code"]["output"]["stdout"], result["code"]["output"]["stderr"]) == ("out\n", "err\n"), result["code"]
    assert result["git"]["output"]["stdout"].split() == [result["put"]["commit"], "checkout"], result["git"]
    saved = result["ready"]
    assert saved["state"] == "held" and saved["saved"]["image"] == "ready", saved
    ready = f"sf-ready-{project['id'][:8]}-{saved['saved']['gen']}"
    assert result["after"]["output"]["stdout"] == "dependencies\n", result["after"]
    assert result["again"]["image"] == "ready" and result["on ready"]["output"]["stdout"] == "dependencies\n", result
    assert result["fresh"]["image"] == "fresh" and result["on fresh"]["output"]["stdout"] == "clean\n", result
    assert [result[k]["result"] for k in ("release", "second", "third")] == ["reset"] * 3, result
    box.finished(run)
    print("✓ Took it fresh, ran commands, sent the checkout, saved Ready, took it again from each image", flush=True)

    through_tools(h, project, box)

    # A take the server cannot connect for, then the owner's Reset now.
    with testbox.broken_client(h):
        box.cancel_blocked(box.start("snapblocked"), timeout=300)
    view = box.owner()["box"]
    assert view["state"] == "needs_look" and view["look"]["reason"] == "no_client", view
    api(url + "/reset", {"revision": view["revision"]}, timeout=600)
    assert box.owner()["box"]["state"] == "idle"
    print("✓ A take the server cannot connect for waits for the owner; Reset now brings the box back", flush=True)

    assert read("domstate", "--domain", domain).strip() == "shut off", "the VM is not off"
    current = read("snapshot-current", "--domain", domain, "--name").strip()
    assert current == fresh, f"the VM is on {current}, not {fresh}"
    assert snapshot in read("snapshot-list", "--domain", domain, "--name").split(), "the adopted snapshot is gone"
    assert created(domain, snapshot) == config["created"], "the adopted snapshot changed"
    print(f"✓ {domain} is off, reverted to {fresh}, and {snapshot} is untouched", flush=True)
    print(h.sql(f"SELECT to_char(at,'HH24:MI:SS.MS')||' '||kind||' '||detail FROM box_events "
                f"WHERE machine_id='{machine}' ORDER BY id"), flush=True)
    print("The server's images stay on the VM. Go back to the adopted snapshot, then remove them:", flush=True)
    print(f"  virsh -c qemu:///system snapshot-revert --domain {domain} --snapshotname {snapshot}", flush=True)
    for name in (ready, fresh):
        print(f"  virsh -c qemu:///system snapshot-delete --domain {domain} --snapshotname {name}", flush=True)


def through_tools(h, project, box):
    """The machine tools: a command, one that is stopped, and one the box cuts off."""
    out = h.state.parent / "steps"
    out.mkdir()
    tool = lambda name, **args: {"tool": name, "args": args}
    name = box.owner()["name"]
    run = lambda command, **args: tool("run_on_machine", machine=name, command=command, **args)
    steps = [tool("test_box", action="take", machine=name, why="machine tools"), run("id -un; echo err >&2; exit 4"),
             run("sleep 300", wait_seconds=1), tool("machine_output", id="$last", stop=True),
             run("sleep 3; pgrep -xf 'sleep 300' || echo none left"), run("sudo systemctl poweroff; sleep 60", wait_seconds=60),
             tool("test_box", action="release")]
    turn = h.request(f"projects/{project['id']}/runs", {"kind": "build", "prompt":
        "Correct addition MACHINES " + json.dumps({"steps": steps, "out": str(out)}) + " END"})
    seen = []
    until = time.monotonic() + 600
    while len(seen) < len(steps) and time.monotonic() < until:
        time.sleep(1)
        try:
            seen = json.loads((out / "steps.json").read_text())
        except (OSError, ValueError):
            pass
    said = [text for _, text in seen]
    assert len(said) == len(steps) and "exit code 4" in said[1] and said[1].endswith("err\n"), said
    assert "still running" in said[2] and "was stopped" in said[3] and "none left" in said[4], said
    assert "ended before command" in said[5], said
    assert json.loads(said[6]) == {"state": "released", "result": "reset"}, said
    box.finished(turn)
    print("✓ The machine tools run and stop commands there, and a box that goes away is an unknown outcome", flush=True)


if __name__ == "__main__":
    main()
