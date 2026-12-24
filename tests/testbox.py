"""Only run via integration.py --testbox (or --testbox-ui), with its disposable
host and database. A fake Tailscale runs box commands inside a temp folder
acting as the box root. No real device, VM or network is touched."""
import contextlib
import json
import os
from pathlib import Path
import shutil
import time

BOX = "box1.example.ts.net"
PROD = "prodbox.example.ts.net"
# A VM on the server's fake libvirt, reached over the fake tailnet.
VMBOX = "box2.example.ts.net"
DOMAIN = "testbox1"
STUBS = {
    "sudo": '[ "$1" = -n ] && shift\nexec "$@"',
    "pacman": '[ "$1" = -Q ] && exec cat "$SF_BOX_ROOT/var/lib/fake/packages"\nexit 1',
    "systemctl": 'case "$1" in\n list-unit-files) exec cat "$SF_BOX_ROOT/var/lib/fake/units-enabled" ;;\n'
                 ' list-units) exec cat "$SF_BOX_ROOT/var/lib/fake/units-running" ;;\nesac',
    "ss": 'exec cat "$SF_BOX_ROOT/var/lib/fake/ports"',
    "crontab": '[ -f "$SF_BOX_ROOT/var/lib/fake/crontab" ] && exec cat "$SF_BOX_ROOT/var/lib/fake/crontab"\n'
               'echo "no crontab" >&2\nexit 1',
    "tailscale": 'cat "$SF_BOX_ROOT/var/lib/fake/serve.json" 2>/dev/null || echo "{}"',
    "df": 'echo "Filesystem 1024-blocks Used Available Capacity Mounted on"\n'
          'echo "/dev/vda2 20000000 5000000 15000000 25% /"',
    "docker": "exit 0",
    "podman": "exit 0",
}


def make_box(root, account="sf-test"):
    for path in ("etc", "opt", "usr/local/bin", "srv", "var/lib/fake", "fakebin", "home/" + account):
        (root / path).mkdir(parents=True, exist_ok=True)
    (root / "etc/os-release").write_text("ID=arch\nVERSION_ID=rolling\n")
    (root / "etc/passwd").write_text(f"root:x:0:0::/root:/bin/sh\n{account}:x:1000:1000::/home/{account}:/bin/sh\n")
    (root / "etc/group").write_text(f"root:x:0:\nwheel:x:10:{account}\n")
    (root / "var/lib/fake/packages").write_text("bash 5.2.37-1\ncoreutils 9.5-1\ntailscale 1.80.0-1\n")
    (root / "var/lib/fake/units-enabled").write_text("sshd.service enabled\ntailscaled.service enabled\n")
    (root / "var/lib/fake/units-running").write_text("sshd.service loaded active running\n")
    (root / "var/lib/fake/ports").write_text(
        'LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:(("sshd",pid=1,fd=3))\n')
    for name, body in STUBS.items():
        stub = root / "fakebin" / name
        stub.write_text("#!/bin/sh\n" + body + "\n")
        stub.chmod(0o755)


# tests/live_testbox.py sets this to drive a real VM instead of the fakes.
LIVE = os.environ.get("SF_TESTBOX_LIVE")


def install(h):
    """Before the daemon starts: the fake tailnet and one clean box."""
    folder = h.state.parent / "testbox"
    folder.mkdir(parents=True)
    script = folder / "tailscale"
    if LIVE:
        # The real programs. `broken_client` takes the home folder away.
        script.write_text(f"#!/bin/sh\n[ -e '{folder}/no-ssh' ] && unset HOME XDG_CONFIG_HOME\n"
                          "exec /usr/bin/tailscale \"$@\"\n")
        script.chmod(0o700)
        h.env.update(SF_VIRSH="/usr/bin/virsh", SF_TAILSCALE=str(script))
        return
    script.write_text((h.ROOT / "tests/testbox_transport.py").read_text()
                      .replace("@FIXTURE_DEV@", str(h.ROOT / "tests/fixture-dev")))
    script.chmod(0o700)
    peer = lambda host, tags: {"HostName": host.split(".")[0], "DNSName": host + ".", "OS": "linux",
                               "Tags": tags, "Online": True}
    (folder / "status.json").write_text(json.dumps({"BackendState": "Running",
        "Self": {"UserID": 42, "DNSName": "subfloor.example.ts.net."},
        "User": {"42": {"LoginName": "admin@example.test"}},
        "Peer": {"retired": peer("devbox.example.ts.net", ["tag:sf-dev"]),
                 "release": peer("release.example.ts.net", ["tag:sf-prod"]),
                 "box": peer(BOX, ["tag:sf-test"]),
                 "vmbox": peer(VMBOX, ["tag:sf-test"]),
                 "prod": peer(PROD, ["tag:sf-test", "tag:prod"])}}))
    make_box(folder / "boxes" / BOX)
    make_box(folder / "boxes" / PROD)
    h.env["SF_TAILSCALE"] = str(script)
    install_libvirt(h, folder)


def install_libvirt(h, folder):
    """The fake qemu:///system: testbox1 is the VM behind box2, shut off,
    with an offline snapshot to adopt, one holding a saved credential and one
    taken while running. other-vm runs and has no box."""
    virsh = folder / "virsh"
    virsh.write_text((h.ROOT / "tests/ops_transport.py").read_text())
    virsh.chmod(0o700)
    libvirt = folder / "libvirt"
    store = libvirt / "snapshots" / DOMAIN
    store.mkdir(parents=True)
    root = folder / "boxes" / VMBOX
    make_box(root)
    shutil.copytree(root, store / "clean", symlinks=True)
    shutil.copytree(root, store / "live-state", symlinks=True)
    creds = store / "with-creds" / "home/sf-test/.config/gh"
    shutil.copytree(root, store / "with-creds", symlinks=True)
    creds.mkdir(parents=True)
    (creds / "hosts.yml").write_text("github.com:\n    oauth_token: test-dummy-value\n")
    (folder / "offline").mkdir()
    (folder / "offline" / VMBOX).touch()
    made = int(time.time()) - 3 * 3600
    (libvirt / "domains.json").write_text(json.dumps({
        DOMAIN: {"state": "shut off", "root": str(root), "offline": str(folder / "offline" / VMBOX),
                 "snapshots": {"clean": {"state": "shutoff", "created": made},
                               "with-creds": {"state": "shutoff", "created": made + 60},
                               "live-state": {"state": "running", "created": made + 120}}},
        "other-vm": {"state": "running"}}))
    h.env.update(SF_VIRSH=str(virsh), SF_BOX_BOOT_SECONDS="15")


class Box:
    def __init__(self, h, machine, pid, other):
        self.h, self.machine, self.pid, self.other = h, machine, pid, other
        self.folder = h.state.parent / "testbox"
        self.root = self.folder / "boxes" / BOX
        self.home = self.root / "home/sf-test"
        self.signals = h.state.parent / "testbox-signals"

    def owner(self):
        return next(m for m in self.h.request("machines")["machines"] if m["id"] == self.machine)

    def view(self, project=None):
        found = self.h.request(f"projects/{project or self.pid}/environments")["environments"]
        return next(e for e in found if e["id"] == self.machine)["box"]

    def handed(self):
        """DevOps looks at a box first. Here it only answers, so the box then waits for the owner."""
        self.until(lambda: self.owner()["box"]["state"] == "needs_look" and not self.owner()["box"].get("devops"),
                   "DevOps's turn to end")
        return self.owner()["box"]

    def lease(self):
        return self.h.sql(f"SELECT phase FROM box_leases WHERE machine_id='{self.machine}'")

    def until(self, condition, what, timeout=30):
        end = time.monotonic() + timeout
        while time.monotonic() < end:
            if condition():
                return
            time.sleep(0.2)
        raise AssertionError("Timed out waiting for " + what)

    def start(self, scenario, project=None):
        shutil.rmtree(self.signals, ignore_errors=True)
        self.signals.mkdir()
        (self.signals / "root").write_text(str(self.root))
        prompt = f"Exercise the test box. TESTBOX {scenario} {self.signals}"
        return self.h.request(f"projects/{project or self.pid}/runs", {"kind": "build", "prompt": prompt})

    def finished(self, run):
        until = time.monotonic() + 60
        while time.monotonic() < until:
            for item in self.h.request("state?conversation=" + run["conversation_id"])["runs"]:
                if item["id"] == run["id"] and item["status"] not in ("queued", "running"):
                    assert item["status"] in ("verified", "complete"), item
                    return item
            time.sleep(0.2)
        raise AssertionError("run did not finish")

    def record(self, name, timeout=40, run=None):
        path = self.signals / (name + ".json")
        try:
            self.until(path.exists, name, timeout)
        except AssertionError:
            error = self.signals / "error.txt"
            if error.exists():
                raise AssertionError(error.read_text())
            raise AssertionError(self.h.sql("SELECT string_agg(status||' '||progress,' | ') FROM runs "
                                            "WHERE created_at>now()-interval '2 minutes'"))
        return json.loads(path.read_text())

    def events(self):
        return self.h.sql(f"SELECT string_agg(kind||':'||coalesce(detail->>'result','')||':'||coalesce(detail->>'ending',''),' ' "
                          f"ORDER BY id) FROM box_events WHERE machine_id='{self.machine}'")


NEEDS_LOOK = "This test box needs a clean-up first. DevOps is on it; try again later or take another."
NO_CLIENT = "The server could not start its connection to the test box. The server log has the reason."


@contextlib.contextmanager
def broken_client(h):
    """The server's own Tailscale client fails: it cannot find `ssh`, and the
    real one has no home folder."""
    marker = h.state.parent / "testbox/no-ssh"
    marker.touch()
    try:
        yield
    finally:
        marker.unlink()


def exercise(h, project, fresh):
    if LIVE:
        import live_testbox
        return live_testbox.drive(h, project, json.loads(LIVE))
    api, sql = h.request, h.sql
    pid, other = project["id"], fresh["id"]
    endpoint = f"projects/{pid}/environments"

    # tag:sf-test devices are offered; production is listed as such; the
    # retired tag:sf-dev is not offered at all.
    devices = {d["address"]: d["role"] for d in api("connections/devices")["devices"]}
    assert devices == {BOX: "test", VMBOX: "test", PROD: "prod", "release.example.ts.net": "prod"}, devices

    def register(name, address):
        return api(endpoint, {"action": "register", "machine": {"name": name, "kind": "tailscale",
                                                                "address": address, "platform": "linux"}})["id"]
    machine = register("Test box", BOX)
    api(f"projects/{other}/environments", {"action": "attach", "id": machine})
    prod = register("Release box", PROD)
    assert api(endpoint, {"action": "register", "machine": {"name": "Plain VM", "kind": "vm",
               "address": "linux-dev", "platform": "linux"}}, status=400)["error"] == \
        "Choose a Tailscale device and its operating system."
    retired = register("Retired dev", "devbox.example.ts.net")
    release = register("Release", "release.example.ts.net")
    api(f"machines/{machine}/test-box", {"revision": 1}, remote=h.USER, status=403)
    assert api(f"machines/{prod}/test-box", {"revision": 1}, status=400)["error"] == \
        "Production devices cannot be test boxes."
    assert api(f"machines/{release}/test-box", {"revision": 1}, status=400)["error"] == \
        "Production devices cannot be test boxes."
    assert api(f"machines/{retired}/test-box", {"revision": 1}, status=400)["error"] == \
        "The device must carry tag:sf-test."
    assert api(f"machines/{machine}/test-box", {"revision": 1, "reset": "snapshots"}, status=400)["error"] == \
        "Pick a snapshot from the list."
    # A connection that fails here or is refused there is not a box that did
    # not answer. The reason is in the server log only.
    with broken_client(h):
        assert api(f"machines/{machine}/test-box", {"revision": 1}, status=400)["error"] == NO_CLIENT
    assert api(f"machines/{machine}/test-box", {"revision": 1, "account": "nosuch"}, status=400)["error"] == \
        "The test box refused the connection. Check its Tailscale SSH rule and account."
    log = (h.state.parent / "daemon.log").read_text()
    assert "could not start: no system 'ssh' command found" in log, log[-2000:]
    assert "was refused: tailscale: tailnet policy does not permit" in log, log[-2000:]
    api(f"machines/{machine}/test-box", {"revision": 1})
    box = Box(h, machine, pid, other)
    keys = h.state / "tailscale-home/.config/tailscale/ssh_known_hosts"
    assert keys.is_file() and keys.parent.stat().st_mode & 0o077 == 0, "Tailscale's client has its own home"
    assert box.owner()["box"]["state"] == "idle" and box.owner()["box"]["mode"] == "rolling"
    assert "box" not in next(m for m in api("machines")["machines"] if m["id"] == prod)
    print("✓ Owner marks a tag:sf-test device as a rolling test box; production, tag:sf-dev and libvirt-kind requests refused",
          flush=True)

    # Two projects contend. Calculator's DEV run holds the box; a waiting run
    # from the other project queues behind it and sees only "another project".
    held = box.start("hold")
    first = box.record("hold-1")
    assert first["run"]["exit_code"] == 3 and first["run"]["output"]["stdout"] == "hello\n"
    assert first["run"]["output"]["stderr"] == "oops\n", first["run"]
    assert first["put"]["path"].startswith("~/work/") and first["made"]["output"]["stdout"] == "ok\n"
    assert first["list"]["boxes"][0]["mine"] and first["list"]["boxes"][0]["name"] == "Test box"
    assert not any("address" in b or "account" in b for b in first["list"]["boxes"])
    assert not any(BOX in json.dumps(first[k]) for k in first), "the agent never sees the address"
    mine = box.owner()["box"]
    assert mine["state"] == "in_use" and mine["holder"]["role"] == "DEV" and mine["holder"]["login"] == "local"
    assert mine["holder"]["why"] == "install test on a clean box" and 25 <= mine["holder"]["minutes_left"] <= 30
    assert not {"title", "login"} & set(box.view()["holder"])
    waiter = sql(f"""WITH c AS (INSERT INTO conversations(project_id,owner_login,title,role)
                       VALUES ('{other}','local','Installer check','DEV') RETURNING id)
                     INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify)
                       SELECT id,'build','Installer check','running',now(),'Local','' FROM c RETURNING id""").splitlines()[0]
    sql(f"""INSERT INTO box_queue(machine_id,lane,holder_kind,run_id,project_id,login,role,why,minutes,request_key,seen_until)
            VALUES ('{machine}',2,'run','{waiter}','{other}','local','DEV','installer check',30,gen_random_uuid(),
                    now()+interval '1 hour')""")
    theirs = box.view(other)
    assert theirs["state"] == "in_use" and theirs["holder"] == {"other": True,
                                                                "minutes_left": mine["holder"]["minutes_left"]}
    assert theirs["waiting"] == 1 and box.owner()["box"]["waiting"] == 1
    counts = box.owner()
    assert counts["in_flight"] >= 1 and counts["queued"] == 1, counts
    (box.signals / "go").touch()
    second = box.record("hold-2")
    assert second["first"]["state"] == "cleanup", second["first"]
    assert "path added: /home/sf-test/made-by-agent" in second["first"]["changes"], second["first"]
    assert "undo" in second["first"]["guidance"].lower() or "remove" in second["first"]["guidance"].lower()
    assert (second["second"]["state"], second["second"]["result"]) == ("released", "clean"), second["second"]
    box.finished(held)
    assert not (box.home / "work").exists() and not (box.home / "made-by-agent").exists()
    box.until(lambda: box.lease() == "held", "the waiter to get the box")
    assert sql(f"SELECT run_id FROM box_leases WHERE machine_id='{machine}'") == waiter
    print("✓ Two projects queue for one box; the holder's leftovers go back once, then the next waiter gets it",
          flush=True)

    # Restart while the other project's run holds the box: the host ends the
    # lease with that run and checks the box without anyone asking.
    sql(f"UPDATE box_leases SET heartbeat_until=now()+interval '1 hour' WHERE machine_id='{machine}'")
    h.stop()
    h.launch()
    box.until(lambda: not box.lease(), "release after restart")
    assert box.events().endswith("released:clean:run_ended"), box.events()
    assert box.owner()["box"]["state"] == "idle"
    print("✓ Restart releases a held box with its cleanup check", flush=True)

    # A holder that dies mid-lease: its turn ends without a release. The host
    # removes what it put there, checks the box and frees it.
    gone = box.start("die")
    assert box.record("die")["put"]["state"] == "put"
    box.finished(gone)
    box.until(lambda: not box.lease(), "release of a dead holder")
    assert box.events().endswith("released:clean:run_ended") or box.events().endswith("released:clean:heartbeat")
    assert not (box.home / "work").exists()
    print("✓ A holder that dies is released and cleaned without anyone asking", flush=True)

    # The transport drops mid-command: uncertain, never retried.
    before = len((box.folder / "ssh.log").read_text().splitlines())
    lost = box.start("uncertain")
    shaky = box.record("uncertain")
    assert shaky["run"]["state"] == "uncertain", shaky["run"]
    assert shaky["run"]["message"] == "The connection ended before the command finished. Its effect is unknown."
    log = (box.folder / "ssh.log").read_text().splitlines()[before:]
    assert sum("echo once" in line for line in log) == 1, log
    assert "path added: /home/sf-test/count" in shaky["first"]["changes"]
    assert shaky["second"]["result"] == "clean"
    box.finished(lost)
    assert sql("SELECT count(*) FROM box_events WHERE kind='uncertain'") == "1"
    print("✓ A command whose outcome is unknown is reported uncertain and never retried", flush=True)

    # A dirty release: back to the agent once, then Needs a look, then Accept.
    dirty = box.start("dirty")
    result = box.record("dirty")
    assert "package added: nginx 1.24" in result["first"]["changes"]
    assert "listening port added: tcp 0.0.0.0:8080 nginx" in result["first"]["changes"]
    assert result["second"]["result"] == "needs_look"
    box.finished(dirty)
    look = box.handed()
    assert look["state"] == "needs_look" and look["look"]["reason"] == "changes"
    assert "package added: nginx 1.24" in look["look"]["residue"]
    assert look["look"]["note"] == "nginx was installed before this run"
    assert box.view(other)["look"] == {"reason": "changes"}, "members see why, not what"
    items = [(i["area"], i["source"], i["level"]) for i in api("attention")["items"]]
    assert ("server", "test-box-changes", "red") in items, items
    assert not [i for i in api("attention", remote=h.USER)["items"] if i["area"] == "server"]
    blocked = box.start("blocked")
    assert box.record("blocked")["take"]["error"] == NEEDS_LOOK
    box.finished(blocked)
    if "--testbox-ui" in __import__("sys").argv:
        return box
    accept(box, look)
    print("✓ A dirty release goes back to the agent once, then Needs a look with one red item, then Accept",
          flush=True)
    credentials(box)
    paused(box)
    import testbox_snapshots
    testbox_snapshots.exercise(h, project, fresh)


def accept(box, look):
    api = box.h.request
    api(f"machines/{box.machine}/test-box/accept", {"revision": look["revision"] + 5}, status=409)
    api(f"machines/{box.machine}/test-box/accept", {"revision": look["revision"]}, remote=box.h.USER, status=403)
    api(f"machines/{box.machine}/test-box/accept", {"revision": look["revision"]})
    assert box.owner()["box"]["state"] == "idle" and box.owner()["box"]["cleanup"]["result"] == "accepted"
    assert not [i for i in api("attention")["items"] if i["area"] == "server"]


def credentials(box):
    api = box.h.request
    hosts = box.home / ".config/gh/hosts.yml"
    hosts.parent.mkdir(parents=True)
    hosts.write_text("github.com:\n    oauth_token: test-dummy-value\n")
    blocked = box.start("blocked")
    assert box.record("blocked")["take"]["error"] == NEEDS_LOOK
    box.finished(blocked)
    look = box.owner()["box"]
    assert look["state"] == "needs_look" and look["look"]["credentials"] == ["/home/sf-test/.config/gh/hosts.yml"]
    assert "test-dummy-value" not in json.dumps(look) and "test-dummy-value" not in box.h.sql("SELECT string_agg(detail::text,'') FROM box_events")
    items = [(i["area"], i["source"]) for i in api("attention")["items"]]
    assert ("server", "test-box-credentials") in items
    assert api(f"machines/{box.machine}/test-box/accept", {"revision": look["revision"]},
               status=409)["error"] == "Remove the saved credentials first."
    hosts.unlink()
    accept(box, box.owner()["box"])
    print("✓ A planted credential file blocks reuse until it is gone; its value is never read", flush=True)


def paused(box):
    box.h.sql(f"UPDATE machine_maintenance SET paused=true WHERE machine_id='{box.machine}'")
    assert box.owner()["box"]["state"] == "paused"
    blocked = box.start("blocked")
    assert box.record("blocked")["take"]["error"] == "This test box is paused."
    box.finished(blocked)
    box.h.sql(f"UPDATE machine_maintenance SET paused=false WHERE machine_id='{box.machine}'")
    with broken_client(box.h):
        blocked = box.start("blocked")
        assert box.record("blocked")["take"]["error"] == NO_CLIENT
        box.finished(blocked)
    assert box.owner()["box"]["state"] == "idle"
    print("✓ Pause stops new takes; a take the server cannot connect for says so", flush=True)
