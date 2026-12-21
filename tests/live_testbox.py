#!/usr/bin/env python3
"""Opt-in live check of a snapshot test box on this server's own libvirt.

It reverts, boots and powers off a real VM. Run it only on a VM you have set
aside for this, with the VM shut off and its tailnet device tagged
tag:sf-test with a Tailscale SSH rule for the box account:

    python3 tests/live_testbox.py --domain testbox1 --snapshot clean \\
        --box box1.example.ts.net --yes-this-reverts testbox1

It starts the disposable server from tests/integration.py with the real
virsh and tailscale, registers the device as a snapshot test box adopting
the snapshot, lets the fixture agent take it fresh, run `uname -s` and
release it, then checks that the VM is off, reverted to the server's Fresh
image and that the adopted snapshot is unchanged. The server's own
snapshot (sf-fresh-N) stays on the VM; the script prints how to remove it.
No model is called and no credential is read."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys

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
    api = h.request
    domain, snapshot = config["domain"], config["snapshot"]
    machine = api(f"projects/{project['id']}/environments", {"action": "register", "machine": {
        "name": "Live box", "kind": "tailscale", "address": config["box"], "platform": "linux"}})["id"]
    url = f"machines/{machine}/test-box"
    assert domain in [v["name"] for v in api(url + "/vms")["vms"]], "the domain is not listed"
    assert snapshot in [s["name"] for s in api(url + "/snapshots?vm=" + domain)["snapshots"]], \
        "the snapshot is not offline and internal"
    print("Adopting: revert, boot, health check, power off, save the Fresh image…", flush=True)
    api(url, {"revision": 1, "reset": "snapshots", "vm": domain, "snapshot": snapshot,
              "account": config["account"]})
    view = next(m for m in api("machines")["machines"] if m["id"] == machine)["box"]
    fresh = "sf-fresh-" + str(view["images"][0]["gen"])
    assert view["power"] == "off" and read("domstate", "--domain", domain).strip() == "shut off"
    print(f"✓ Adopted {snapshot} as {fresh}", flush=True)

    import testbox
    box = testbox.Box(h, machine, project["id"], project["id"])
    run = box.start("live")
    result = box.record("live", timeout=900)
    assert result["take"]["state"] == "held" and result["take"]["mode"] == "snapshots", result["take"]
    assert result["run"]["state"] == "exited" and result["run"]["output"]["stdout"].strip() == "Linux", result["run"]
    assert result["release"]["result"] == "reset", result["release"]
    box.finished(run)
    print("✓ Took it fresh, ran uname -s, released it", flush=True)

    assert read("domstate", "--domain", domain).strip() == "shut off", "the VM is not off"
    current = read("snapshot-current", "--domain", domain, "--name").strip()
    assert current == fresh, f"the VM is on {current}, not {fresh}"
    assert snapshot in read("snapshot-list", "--domain", domain, "--name").split(), "the adopted snapshot is gone"
    assert created(domain, snapshot) == config["created"], "the adopted snapshot changed"
    events = h.sql(f"SELECT string_agg(kind,' ' ORDER BY id) FROM box_events WHERE machine_id='{machine}'")
    print(f"✓ {domain} is off, reverted to {fresh}, and {snapshot} is untouched ({events})", flush=True)
    print(f"The server's image stays on the VM. Remove it with: virsh -c qemu:///system snapshot-delete "
          f"--domain {domain} --snapshotname {fresh}", flush=True)


if __name__ == "__main__":
    main()
