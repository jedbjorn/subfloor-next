"""Only run via integration.py --testbox (or --testbox-ui), with its disposable
host and database. A fake Tailscale runs box commands inside a temp folder
acting as the box root. No real device, VM or network is touched."""
import contextlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import time

BOX = "box1.example.ts.net"
PROD = "prodbox.example.ts.net"
# A VM on the server's fake libvirt, reached over the fake tailnet.
VMBOX = "box2.example.ts.net"
DOMAIN = "testbox1"
STUBS = {
    "sudo": '[ "$*" = "-kn /usr/bin/id -u" ] && { echo 0; exit 0; }\n[ "$1" = -n ] && shift\nexec "$@"',
    "pacman": '''set -e
db="$SF_BOX_ROOT/fake-state/packages"
file="$SF_BOX_ROOT/opt/system"
[ "$1" = -Q ] && exec cat "$db"
if [ "$*" = "-S probe" ]; then
    echo "probe 1" >> "$db"
    tool="$SF_BOX_ROOT/usr/local/bin/probe"
    printf '#!/bin/sh\necho installed\n' > "$tool"
    chmod +x "$tool"
    exit
fi
[ "$2" = system ] || exit 1
version=$(awk '$1 == "system" { print $2 }' "$db")
case "$1" in
    -S)
        local="$SF_BOX_ROOT/var/lib/pacman/local"
        if [ -n "$version" ]; then rm "$local/system-$version/desc"; rmdir "$local/system-$version"; fi
        version=$((version + 1))
        mkdir "$local/system-$version"
        echo "$version" > "$local/system-$version/desc"
        sed -i '/^system /d' "$db"
        echo "system $version" >> "$db"
        echo "updated $version" > "$file" ;;
    -Qlq) test -n "$version"; echo /opt/system ;;
    -Qkk) test -n "$version"; test ! -L "$file"; echo "updated $version" | cmp -s - "$file" ;;
    *) exit 1 ;;
esac''',
    "systemctl": 'case "$1" in\n list-unit-files) exec cat "$SF_BOX_ROOT/fake-state/units-enabled" ;;\n'
                 ' list-units) exec cat "$SF_BOX_ROOT/fake-state/units-running" ;;\n'
                 ' --user) exec cat "$SF_BOX_ROOT/fake-state/user-units" ;;\nesac',
    "loginctl": """[ -f "$SF_BOX_ROOT/fake-state/desktop" ] || exit 1
case "$1" in
 show-user) echo c2 ;;
 show-session) printf 'Active=yes\nType=x11\nService=gdm-autologin\n' ;;
esac""",
    "ss": 'exec cat "$SF_BOX_ROOT/fake-state/ports"',
    "crontab": '[ -f "$SF_BOX_ROOT/fake-state/crontab" ] && exec cat "$SF_BOX_ROOT/fake-state/crontab"\n'
               'echo "no crontab" >&2\nexit 1',
    "tailscale": 'cat "$SF_BOX_ROOT/fake-state/serve.json" 2>/dev/null || echo "{}"',
    "df": 'echo "Filesystem 1024-blocks Used Available Capacity Mounted on"\n'
          'echo "/dev/vda2 20000000 5000000 15000000 25% /"',
    "docker": """db="$SF_BOX_ROOT/fake-state/containers"
case "$1" in
 ps) cat "$db" ;;
 rm) sed -i "/^$3 /d" "$db" ;;
esac""",
    "stop-work": """set -e
cd "$SF_BOX_ROOT/fake-state"
: > user-units
echo stopped >> stops
echo stopped""",
    "podman": "exit 0",
}


def make_box(root, account="sf-test"):
    for path in ("etc", "opt", "usr/local/bin", "srv", "var/lib/pacman/local", "fake-state", "fakebin", "home/" + account):
        (root / path).mkdir(parents=True, exist_ok=True)
    (root / "etc/os-release").write_text("ID=arch\nVERSION_ID=rolling\n")
    (root / "etc/passwd").write_text(f"root:x:0:0::/root:/bin/sh\n{account}:x:1000:1000::/home/{account}:/bin/sh\n")
    (root / "etc/group").write_text(f"root:x:0:\nwheel:x:10:{account}\n")
    (root / "fake-state/free").write_text(str(15 << 30))
    (root / "fake-state/containers").touch()
    (root / "fake-state/user-units").touch()
    (root / "fake-state/packages").write_text("bash 5.2.37-1\ncoreutils 9.5-1\ntailscale 1.80.0-1\n")
    (root / "fake-state/units-enabled").write_text("sshd.service enabled\ntailscaled.service enabled\n")
    (root / "fake-state/units-running").write_text("sshd.service loaded active running\n")
    (root / "fake-state/ports").write_text(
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
        # This server sees every machine in the pool, also those the installed
        # one lends out. It never shuts an idle one down.
        h.env.update(SF_VIRSH="/usr/bin/virsh", SF_TAILSCALE=str(script), SF_BOX_IDLE_SECONDS="31536000")
        return
    script.write_text((h.ROOT / "tests/testbox_transport.py").read_text()
                      .replace("@FIXTURE_DEV@", str(h.ROOT / "tests/fixture-dev")))
    script.chmod(0o700)
    peer = lambda host, tags: {"ID": "node-" + host.split(".")[0],
                               "HostName": host.split(".")[0], "DNSName": host + ".", "OS": "linux",
                               "Tags": tags, "Online": True}
    (folder / "status.json").write_text(json.dumps({"BackendState": "Running",
        "Self": {"ID": "node-server", "UserID": 42, "DNSName": "subfloor.example.ts.net."},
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


def designate(h, name, platform=None, *, new=False):
    """Reveal a stable peer. New guests use their full Tailscale name."""
    dns = name + ".example.ts.net"
    if platform:
        # The browser suite uses the full test-box transport alongside its dev runners.
        root = h.state.parent / "testbox"
        make_box(root / "boxes" / dns)
        status = root / "status.json"
        listed = json.loads(status.read_text())
        listed["Peer"][name] = {"ID": "node-" + name, "HostName": name, "DNSName": dns + ".",
                                "OS": platform, "Tags": ["tag:sf-test"], "Online": True}
        tmp = status.with_suffix(".tmp")
        tmp.write_text(json.dumps(listed))
        tmp.replace(status)
    else:
        root = h.state / "fixture-boxes"
        root.mkdir(exist_ok=True)
        client = root / "tailscale"
        if not client.exists():
            shutil.copy(h.ROOT / "tests/testbox_transport.py", client)
            client.chmod(0o700)
        make_box(root / "boxes" / dns)
    return discovered(h, dns if new else name)


def discovered(h, address):
    """Wait for the host's automatic inventory. No enrollment or assignment."""
    until = time.monotonic() + 30
    while time.monotonic() < until:
        by_address = h.sql("SELECT json_object_agg(m.address,m.id) FROM dev_machines m "
                           "JOIN test_boxes b ON b.machine_id=m.id WHERE b.live")
        machine = json.loads(by_address or "{}").get(address)
        if machine:
            return machine
        time.sleep(.2)
    raise AssertionError(f"Not discovered: {address}")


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
        found = self.h.request(f"projects/{project or self.pid}/environments")["boxes"]
        return next(e for e in found if e["id"] == self.machine)["box"]

    def handed(self):
        """A finding the host couldn't settle is visible to the owner."""
        self.until(lambda: self.owner()["box"]["state"] == "needs_look" and not self.owner()["box"].get("devops"),
                   "the host to leave a finding for the owner")
        assert self.h.sql(f"SELECT count(*) FROM ops_requests WHERE started_by='box' AND machine_id='{self.machine}'") == "0"
        return self.owner()["box"]

    def lease(self):
        return self.h.sql(f"SELECT phase FROM box_leases WHERE machine_id='{self.machine}'")

    def cancel_blocked(self, run, timeout=60):
        state = lambda: self.h.sql(f"SELECT status FROM box_queue WHERE run_id='{run['id']}'")
        self.until(lambda: state() == "blocked" and not self.lease(), "fault with a durable request", timeout)
        self.h.request(f"runs/{run['id']}/cancel", {})
        self.h.wait_for(run, "cancelled")
        self.until(lambda: state() == "cancelled", "cancellation of the request")

    def until(self, condition, what, timeout=30, progress=lambda: None):
        """`timeout` seconds in which `progress` stays the same."""
        end, before = time.monotonic() + timeout, progress()
        while time.monotonic() < end:
            if condition():
                return
            time.sleep(0.2)
            if (now := progress()) != before:
                end, before = time.monotonic() + timeout, now
        raise AssertionError("Timed out waiting for " + what)

    def start(self, scenario, project=None):
        shutil.rmtree(self.signals, ignore_errors=True)
        self.signals.mkdir()
        (self.signals / "root").write_text(str(self.root))
        if LIVE:
            (self.signals / "machine").write_text(self.owner()["name"])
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

    def record(self, name, timeout=40, run=None, progress=lambda: None):
        path = self.signals / (name + ".json")
        try:
            self.until(path.exists, name, timeout, progress)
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


NEEDS_LOOK = "This test box needs attention. The host keeps waiting requests until it can verify a clean handoff."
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
    import live_testbox
    if LIVE:
        return live_testbox.drive(h, project, json.loads(LIVE))
    # The destructive opt-in test must recognize existing work even if
    # this VM has an unrelated host name, address or domain name.
    peer = {"HostName": "guest", "DNSName": BOX + ".", "TailscaleIPs": ["100.64.1.1"]}

    def protected(**machine):
        return live_testbox.in_service([machine], peer, DOMAIN)

    for address in ("guest", "box1", BOX, BOX.upper() + ".", "100.64.1.1"):
        assert protected(address=address, selected=1)
    assert protected(address=BOX, box={"waiting": 1})
    assert protected(address=BOX, box={"state": "needs_look"})
    assert protected(address=VMBOX, box={"vm": DOMAIN})
    assert protected(address="former.example.ts.net", box={"live": True}, selected=1)
    assert protected(address="old-alias", pooled=True, in_flight=1)
    assert not protected(address=VMBOX, selected=1)
    assert not protected(address=BOX, selected=0)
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
    machine = discovered(h, BOX)
    box = Box(h, machine, pid, other)
    before = sql(f"SELECT machine_id,dev,verify,environment_revision FROM projects WHERE id='{other}'")
    assert [e["kind"] for e in api(f"projects/{other}/environments")["environments"]] == ["local"]
    assert {e["name"] for e in api(endpoint)["boxes"]} == {"box1", "box2"}
    api(f"projects/{other}/environments", {"action": "attach", "id": machine}, status=409)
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
    assert box.owner()["box"]["state"] == "idle" and box.owner()["box"]["mode"] == "rolling"
    assert "box" not in next(m for m in api("machines")["machines"] if m["id"] == prod)
    print("✓ The test tag alone puts the box in the pool; production, tag:sf-dev and libvirt-kind requests refused",
          flush=True)

    if "--testbox" in __import__("sys").argv:
        import testbox_repair
        import testbox_upkeep
        install_in_loan(box)
        testbox_upkeep.before_first_use(box)
        testbox_repair.exercise(h, box)
        with renamed_peer(box):
            project_checks(box)

    # Two projects contend. Calculator's DEV run holds the box; a waiting run
    # from the other project queues behind it and sees only "another project".
    held = box.start("hold")
    first = box.record("hold-1")
    keys = h.state / "tailscale-home/.config/tailscale/ssh_known_hosts"
    assert keys.is_file() and keys.parent.stat().st_mode & 0o077 == 0, "Tailscale's client has its own home"
    assert first["run"]["exit_code"] == 3 and first["run"]["output"]["stdout"] == "hello\n"
    assert first["run"]["output"]["stderr"] == "oops\n", first["run"]
    assert first["put"]["path"].startswith("~/work/") and first["made"]["output"]["stdout"] == "ok\n"
    assert [b["name"] for b in first["list"]["boxes"] if b["mine"]] == ["box1"]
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
    assert counts["in_flight"] >= 1 and counts["queued"] == 0, "a waiter does not reserve the machine"
    (box.signals / "go").touch()
    second = box.record("hold-2")
    assert second["extend"]["exit"] == 1 and "wait" in second["extend"]["error"].lower(), second
    assert second["next"]["output"]["stdout"] == "second test\n"
    assert second["first"]["state"] == "cleanup", second["first"]
    assert "path added: /home/sf-test/made-by-agent" not in second["first"]["changes"], second["first"]
    assert "path added: /etc/run-setting" not in second["first"]["changes"]
    assert "unit added: temporary.service enabled" in second["first"]["changes"]
    assert "undo" in second["first"]["guidance"].lower() or "remove" in second["first"]["guidance"].lower()
    assert (second["second"]["state"], second["second"]["result"]) == ("released", "clean"), second["second"]
    box.finished(held)
    assert not (box.home / "work").exists() and not (box.home / "made-by-agent").exists()
    assert not (box.root / "etc/run-setting").exists()
    assert "temporary.service" not in (box.root / "fake-state/units-enabled").read_text()
    box.until(lambda: box.lease() == "held", "the waiter to get the box")
    assert sql(f"SELECT run_id FROM box_leases WHERE machine_id='{machine}'") == waiter
    assert not sql(f"SELECT 1 FROM project_environments WHERE project_id='{other}' AND machine_id='{machine}'")
    assert before == sql(f"SELECT machine_id,dev,verify,environment_revision FROM projects WHERE id='{other}'")
    print("✓ Two tests finish without an extension, then the Local-only waiter gets a clean box and keeps its settings",
          flush=True)

    # Restart while the other project's run holds the box: the host ends the
    # lease with that run and checks the box without anyone asking.
    sql(f"UPDATE box_leases SET heartbeat_until=now()+interval '1 hour' WHERE machine_id='{machine}'")
    if "--testbox" in __import__("sys").argv:
        testbox_upkeep.while_held(box)
    # Private copies left by a send interrupted before the guest was cleaned.
    for staging in (".cache/subfloor/test-files/old", ".sf-tests/01234567"):
        target = box.home / staging
        target.mkdir(parents=True)
        (target / "partial").write_bytes(b"partial transfer")
    h.stop()
    h.launch()
    box.until(lambda: not box.lease(), "release after restart")
    if "--testbox" in __import__("sys").argv:
        testbox_upkeep.after_return(box)
    assert box.events().endswith("released:clean:run_ended"), box.events()
    assert box.owner()["box"]["state"] == "idle"
    assert not (box.home / ".cache/subfloor/test-files").exists() and not (box.home / ".sf-tests/01234567").exists()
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
    # With a desktop session the engine must not stop the account.
    running = box.root / "fake-state/units-running"
    previous = running.read_text()
    running.write_text(previous + "gdm.service loaded active running\n")
    (box.root / "fake-state/desktop").touch()
    for expected, name in enumerate(("uncertain", "uncertain_check"), 1):
        before = len((box.folder / "ssh.log").read_text().splitlines())
        lost = box.start(name)
        shaky = box.record(name, timeout=110)
        assert shaky["run"]["state"] == "uncertain", shaky["run"]
        assert shaky["run"]["message"] == "The connection ended before the command finished. Its effect is unknown."
        log = (box.folder / "ssh.log").read_text().splitlines()[before:]
        assert sum("echo once" in line for line in log) == 1, log
        assert any("did not report back" in line for line in shaky["first"]["changes"])
        assert not (box.home / "count").exists()
        assert shaky["second"]["result"] == "needs_look"
        box.finished(lost)
        accept(box, box.handed())
        assert sql("SELECT count(*) FROM box_events WHERE kind='uncertain'") == str(expected)
    running.write_text(previous)
    (box.root / "fake-state/desktop").unlink()
    print("✓ A command whose outcome is unknown is reported uncertain and never retried", flush=True)

    # A dirty release: back to the agent once, then Needs a look, then Accept.
    dirty = box.start("dirty")
    result = box.record("dirty", timeout=110)
    assert "package added: nginx 1.24" not in result["first"]["changes"]
    assert "listening port added: tcp 0.0.0.0:8080 nginx" in result["first"]["changes"]
    assert result["second"]["result"] == "needs_look"
    box.finished(dirty)
    look = box.handed()
    assert look["state"] == "needs_look" and look["look"]["reason"] == "changes"
    assert "package added: nginx 1.24" not in look["look"]["residue"]
    assert "listening port added: tcp 0.0.0.0:8080 nginx" in look["look"]["residue"]
    assert look["look"]["note"] == "nginx was installed before this run"
    assert box.view(other)["look"] == {"reason": "changes"}, "members see why, not what"
    items = [(i["area"], i["source"], i["level"]) for i in api("attention")["items"]]
    assert items.count(("server", "test-box-changes", "red")) == 1, items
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
    import testbox_power
    testbox_power.exercise(box)
    withdraw(box)


@contextlib.contextmanager
def renamed_peer(box):
    """Keep the original node ID and guest, but remove every old live name."""
    path = box.folder / "status.json"
    original = path.read_text()
    status = json.loads(original)
    name = "renamed.example.ts.net"
    status["Peer"]["box"].update(HostName="renamed", DNSName=name + ".")
    home = box.home
    route = box.root.rename(box.root.with_name(name))
    box.home = route / home.relative_to(box.root)
    log = box.folder / "ssh.log"
    start = log.stat().st_size
    temp = path.with_suffix(".new")
    temp.write_text(json.dumps(status))
    temp.replace(path)
    try:
        box.h.request(f"machines/{box.machine}/test-box", {"revision": box.owner()["revision"]})
        yield
        hosts = {json.loads(line)[1] for line in log.read_bytes()[start:].splitlines()}
        assert hosts == {name}, hosts
    finally:
        temp.write_text(original)
        temp.replace(path)
        route.rename(box.root)
        box.home = home
    print("✓ Account configuration, dev setup and saved checks followed the renamed tagged peer", flush=True)


def request_box(box, login, cancelled=False):
    """Like the installer waiter: a running fixture turn, this time with its actual grant."""
    return box.h.sql(f"""WITH c AS (
        INSERT INTO conversations(project_id,owner_login,title,role)
            VALUES ('{box.pid}','{login}','Loan','DEV') RETURNING id
        ), r AS (
        INSERT INTO runs(conversation_id,kind,prompt,status,started_at,dev,verify,cancel_requested)
            SELECT id,'ask','Loan','running',now(),'Local','',{cancelled} FROM c RETURNING id
        ) INSERT INTO box_queue(machine_id,lane,holder_kind,run_id,project_id,login,role,minutes,
                                 request_key,seen_until,grant_id,environment_revision)
            SELECT '{box.machine}',2,'run',r.id,p.id,m.login,'DEV',30,gen_random_uuid(),
                   now()+interval '1 hour',m.grant_id,p.environment_revision
            FROM r,projects p JOIN members m ON m.project_id=p.id
            WHERE p.id='{box.pid}' AND m.login='{login}' RETURNING run_id""").splitlines()[0]


def swept(box):
    # Wait for the driver to observe a later cancellation, not a guessed delay.
    run = request_box(box, "local", cancelled=True)
    box.until(lambda: box.h.sql(f"SELECT status FROM box_queue WHERE run_id='{run}'") == "cancelled",
              "the next queue sweep")
    box.h.sql(f"UPDATE runs SET status='cancelled',finished_at=now() WHERE id='{run}'")


def own_grant(box, settings):
    h, pid, machine = box.h, box.pid, box.machine
    held = request_box(box, h.USER)
    box.until(lambda: box.lease() == "held", "the member's loan")
    waiting = request_box(box, h.USER)
    revision = f"SELECT environment_revision FROM projects WHERE id='{pid}'"
    before = h.sql(revision)
    h.request(f"projects/{pid}/environments", {"action": "configure", "id": machine,
              "revision": settings["settings_revision"], "verify": settings["verify"], "packs": ["linux"],
              "named_checks": [{"label": "Another check", "script": "echo OK"}], "activate": True})
    assert h.sql(revision) != before
    for name in ("Renamed", "box1"):
        h.cli("machine", "edit", machine, "--revision", str(settings["revision"]), "--name", name)
    swept(box)
    assert h.sql(f"SELECT run_id FROM box_leases WHERE machine_id='{machine}' AND phase='held'") == held
    assert h.sql(f"SELECT status FROM box_queue WHERE run_id='{waiting}'") == "waiting"

    members = f"projects/{pid}/members"
    h.request(members, {"login": h.USER, "role": "remove"})
    box.until(lambda: not box.lease(), "the revoked loan to end")
    turns = f"run_id IN ('{held}','{waiting}')"
    assert h.sql(f"SELECT count(*) FROM box_queue WHERE {turns} AND status='cancelled' "
                 "AND end_reason='Access was taken away'") == "2"
    assert h.sql(f"SELECT detail->>'end_reason' FROM box_events WHERE run_id='{held}' "
                 "AND kind='released'") == "Access was taken away"
    h.sql(f"UPDATE runs SET status='cancelled',finished_at=now() WHERE id IN ('{held}','{waiting}')")
    h.request(members, {"login": h.USER, "role": "user"})
    invitation = h.request("state", remote=h.USER)["invitations"][0]
    h.request("invitations/" + invitation["id"], {"action": "join"}, remote=h.USER)
    print("✓ A save and rename leave the loan and waiter intact; removing the member ends both with proof", flush=True)


def project_checks(box):
    """Keep dev settings separate from pool membership and exercise the real runner."""
    h, pid, machine = box.h, box.pid, box.machine
    api = h.request
    url = f"projects/{pid}/environments"
    prior = api(url)["environments"]
    other = f"projects/{box.other}/environments"
    before = h.sql("SELECT count(*) FROM ops_requests")

    def settings(endpoint=url):
        return next(e for e in api(endpoint)["environments"] if e["id"] == machine)

    api(url, {"action": "prepare_dev", "id": machine}, remote=h.USER, status=403)
    assert h.cli("env", "prepare-dev", pid, machine)["id"] == machine
    e = settings()
    assert not e["active"] and not e["verify"] and not e["has_runner"]
    probe = h.cli("env", "check", pid, machine)["observation"]
    assert probe.get("can_prepare") and not probe["runner"] and "Test setup" in probe["detail"], probe
    verify = "python3 -c 'print(42)'"
    api(url, {"action": "configure", "id": machine, "revision": e["settings_revision"],
              "verify": verify, "packs": ["linux"], "activate": False})
    e = settings()
    api(f"{url}/{machine}/test", {"revision": e["settings_revision"], "machine_revision": e["revision"],
                                  "pack": "linux"})
    paired = settings()
    assert paired["has_runner"] and paired["readiness"]["linux"]["state"] == "passed", paired
    assert not paired["observation"].get("can_prepare")
    marker = box.home / ".config/subfloor-next/dev-machine"
    assert marker.read_text().strip() == machine
    installed = marker.stat().st_ino
    api(other, {"action": "prepare_dev", "id": machine})
    assert not settings(other)["verify"] and not settings(other)["packs"]
    api(url, {"action": "prepare_dev", "id": machine})
    assert settings()["verify"] == verify and not settings()["active"]
    previous = next(env for env in prior if env["active"])
    h.cli("env", "use", pid, machine, "--revision", str(settings()["settings_revision"]))
    run = h.wait_for(api(f"projects/{pid}/runs", {"kind": "build", "prompt": "Correct the arithmetic"}),
                     "verified", timeout=60)
    assert run["machine_id"] == machine and "Remote dev check" in run["verification"]
    assert "42" in run["verification"].splitlines(), run["verification"]
    own_grant(box, settings())
    h.cli("env", "use", pid, previous["id"], "--revision", str(previous["settings_revision"]))
    assert marker.stat().st_ino == installed
    assert h.sql("SELECT count(*) FROM ops_requests") == before
    for endpoint in (other, url):
        api(endpoint, {"action": "detach", "id": machine, "revision": settings(endpoint)["settings_revision"]})
        assert machine in {m["id"] for m in api(endpoint)["boxes"]}
    assert prior == api(url)["environments"]
    print("✓ Shared dev setup paired the runner without a relay and kept the project on Local until selected", flush=True)


def withdraw(box):
    """Keep the former address online and the grant cached, but remove the tag."""
    run = box.start("withdraw")
    box.record("started")
    if "--testbox" in __import__("sys").argv:
        import testbox_upkeep
        testbox_upkeep.schedule(box, "update")
    path = box.folder / "status.json"
    status = json.loads(path.read_text())
    status["Peer"]["box"]["Tags"] = []
    before = (box.folder / "ssh.log").stat().st_size
    temp = path.with_suffix(".new")
    temp.write_text(json.dumps(status))
    temp.replace(path)
    (box.signals / "go").touch()
    assert box.record("withdraw")["error"]
    box.finished(run)
    box.until(lambda: not box.lease(), "the revoked lease to end")
    assert not (box.home / "forbidden").exists()
    assert (box.folder / "ssh.log").stat().st_size == before, "no command, even for cleanup"
    box.until(lambda: box.machine not in {e["id"] for e in box.h.request(
        f"projects/{box.pid}/environments")["boxes"]}, "revoked guest to leave the shared list")
    box.h.request(f"projects/{box.pid}/environments", {"action": "prepare_dev", "id": box.machine}, status=409)
    assert "upkeep" not in box.owner()["box"]
    print("✓ Live tag withdrawal stops the next command and prevents even cleanup dispatch", flush=True)


def accept(box, look):
    api = box.h.request
    api(f"machines/{box.machine}/test-box/accept", {"revision": look["revision"] + 5}, status=409)
    api(f"machines/{box.machine}/test-box/accept", {"revision": look["revision"]}, remote=box.h.USER, status=403)
    api(f"machines/{box.machine}/test-box/accept", {"revision": look["revision"]})
    assert box.owner()["box"]["state"] == "idle" and box.owner()["box"]["cleanup"]["result"] == "accepted"
    assert not [i for i in api("attention")["items"] if i["area"] == "server"]


def install_in_loan(box):
    old = box.root / "tmp/old"
    old.mkdir(parents=True)
    tool = box.root / "usr/local/bin/probe"
    for install in (True, False):
        run = request_box(box, "local")
        box.until(lambda: box.lease() == "held", "the install loan")
        if install:
            subprocess.run([box.root / "fakebin/pacman", "-S", "probe"], check=True,
                           env={"SF_BOX_ROOT": str(box.root), "PATH": "/usr/bin:/bin"})
            old.rmdir()
        else:
            assert subprocess.check_output([tool]) == b"installed\n"
        box.h.request(f"machines/{box.machine}/test-box/release", {})
        box.until(lambda: not box.lease(), "the install return")
        assert box.events().endswith("released:clean:owner"), box.events()
        box.h.sql(f"UPDATE runs SET status='cancelled',finished_at=now() WHERE id='{run}'")
    assert box.h.sql(f"SELECT count(*) FROM box_drift WHERE machine_id='{box.machine}' "
                     "AND line IN ('package added: probe 1','path removed: /tmp/old')") == "2"
    print("✓ A package install returns clean and the next loan runs the installed tool", flush=True)


def temporary(box, browser=None):
    """New removals clear on return. A pre-upgrade review can still be open."""
    api = box.h.request
    url = f"machines/{box.machine}/test-box"
    roots = [box.root / "tmp" / name for name in ("tmp1z5e8e_r", "tmp.3h4z5A7b9C")]
    for root in roots:
        root.mkdir(mode=0o700, parents=True)
        (root / "artifact").write_bytes(b"old temporary file")
    run = request_box(box, "local")
    box.until(lambda: box.lease() == "held", "the temporary-directory loan")
    paths = box.h.sql(f"SELECT quote_literal(before->'path') FROM box_leases WHERE run_id='{run}'")
    shutil.rmtree(roots[0])
    api(url + "/release", {})
    box.until(lambda: not box.lease(), "the temporary-directory return")
    assert box.events().endswith("released:clean:owner"), box.events()
    box.h.sql(f"UPDATE runs SET status='cancelled',finished_at=now() WHERE id='{run}'")
    initial = box.owner()["box"]["revision"]

    def reject(revision):
        api(url + "/accept", {"revision": revision}, status=409)
        assert box.owner()["box"]["state"] == "needs_look"

    # Only an older host could have recorded these removal-only reviews.
    # Replay its saved lists against the original paths for the stale-click test.
    def legacy_review():
        removed = sorted("path removed: /tmp/" + root.name for root in roots if not root.exists())
        look = {"reason": "changes", "ending": "released", "residue": removed, "more": 0,
                "temporary_removals": True, "credentials": []}
        box.h.sql(f"""UPDATE test_boxes SET state='needs_look',revision=revision+1,
            reference=jsonb_set(reference,'{{path}}',{paths}::jsonb),look='{json.dumps(look)}'
            WHERE machine_id='{box.machine}'""")
        return box.handed()

    first = legacy_review()
    revision = first["revision"]
    assert revision != initial and first["look"]["residue"] == ["path removed: /tmp/" + roots[0].name]
    reject(initial)
    credential = box.home / ".netrc"
    credential.write_text("fixture")
    reject(revision)
    credential.unlink()
    shutil.rmtree(roots[1])
    latest = legacy_review()
    assert latest["revision"] != revision and len(latest["look"]["residue"]) == 2
    reject(revision)
    if browser:
        browser("temporary", first=first, latest=latest, machine=box.machine)
    else:
        accept(box, latest)
    assert box.owner()["box"]["cleanup"]["result"] == "accepted"
    receipt = json.loads(box.h.sql(f"""SELECT detail FROM box_events WHERE machine_id='{box.machine}'
                                      AND kind='accepted' ORDER BY id DESC LIMIT 1"""))
    assert receipt["reviewed_revision"] == latest["revision"]
    assert receipt["lines"] == latest["look"]["residue"]
    assert "cleanup" not in box.view(box.other)
    assert not any(root.name in json.dumps(box.view()) for root in roots)
    print("✓ A stale removal review is refused and acceptance records the current list", flush=True)


def credentials(box):
    api = box.h.request
    hosts = box.home / ".config/gh/hosts.yml"
    hosts.parent.mkdir(parents=True)
    hosts.write_text("github.com:\n    oauth_token: test-dummy-value\n")
    box.cancel_blocked(box.start("blocked"))
    look = box.owner()["box"]
    assert look["state"] == "needs_look" and look["look"]["credentials"] == ["/home/sf-test/.config/gh/hosts.yml"]
    assert "test-dummy-value" not in json.dumps(look) and "test-dummy-value" not in box.h.sql("SELECT string_agg(detail::text,'') FROM box_events")
    items = [(i["area"], i["source"]) for i in api("attention")["items"]]
    assert ("server", "test-box-credentials") in items
    url = f"machines/{box.machine}/test-box"
    refusal = api(url + "/accept", {"revision": look["revision"]}, status=409)["error"]
    assert "owner" in refusal and look["look"]["credentials"][0] in refusal
    hosts.unlink()
    api(url + "/accept", {"revision": look["revision"]}, status=409)
    assert api(url + "/recheck", {"revision": look["revision"]})["ok"]
    assert box.owner()["box"]["state"] == "idle"
    print("✓ A planted credential file blocks reuse until it is gone; its value is never read", flush=True)


def paused(box):
    # Keep a command alive across the pause and the broker's two-second poll.
    command = ('cd "$SF_BOX_ROOT/fake-state" && touch started; '
               'while ! test -f paused; do sleep .1; done; sleep 3; echo survived')
    steps = [
        {"tool": "test_box", "args": {"action": "take", "machine": "box1", "why": "pause check"}},
        {"tool": "run_on_machine", "args": {"machine": "box1", "command": command, "wait_seconds": 60}},
        {"tool": "run_on_machine", "args": {"machine": "box1", "command": "echo after"}},
        {"tool": "test_box", "args": {"action": "extend", "minutes": 60}},
        {"tool": "test_box", "args": {"action": "release"}},
    ]
    turn = box.h.request(f"projects/{box.pid}/runs", {"kind": "build",
        "selection": {"provider": "codex", "workload": "medium"},
        "prompt": 'Correct addition MACHINES ' + json.dumps({"steps": steps}) + ' END'})
    state = box.root / "fake-state"
    try:
        box.until((state / "started").exists, "a command before the pause")
        box.h.sql(f"UPDATE machine_maintenance SET paused=true WHERE machine_id='{box.machine}'")
        swept(box)
        assert box.lease() == "held"
    finally:
        (state / "paused").touch()
    answers = json.loads(box.finished(turn)["answer"].split(" Machines ", 1)[1].rstrip("."))
    assert all(ok for ok, _ in answers), answers
    assert answers[1][1].endswith("survived\n") and answers[2][1].endswith("after\n"), answers
    assert json.loads(answers[3][1])["minutes_left"] >= 59, answers
    assert json.loads(answers[4][1]) == {"state": "released", "result": "clean"}, answers
    assert box.h.sql(f"SELECT end_reason FROM box_queue WHERE run_id='{turn['id']}'") == \
        "Its own result: returned what it held"
    assert box.owner()["box"]["state"] == "paused"
    blocked = box.start("blocked")
    assert box.record("blocked")["take"]["error"] == "This test box is paused."
    box.finished(blocked)
    box.h.sql(f"UPDATE machine_maintenance SET paused=false WHERE machine_id='{box.machine}'")
    api = box.h.request
    url = f"machines/{box.machine}/test-box"
    assert api(url, {"revision": 1, "account": "nosuch"}, status=400)["error"] == \
        "The test box refused the connection. Check its Tailscale SSH rule and account."
    with broken_client(box.h):
        assert api(url, {"revision": 1}, status=400)["error"] == NO_CLIENT
        box.cancel_blocked(box.start("blocked"))
    log = (box.h.state.parent / "daemon.log").read_text()
    assert "could not start: no system 'ssh' command found" in log
    assert "was refused: tailscale: tailnet policy does not permit" in log
    assert NO_CLIENT in box.h.sql(f"SELECT detail FROM box_events WHERE machine_id='{box.machine}' AND kind='refused'")
    accept(box, box.handed())
    print("✓ Pause stops new takes; a failed connection retains the request until cancellation", flush=True)
