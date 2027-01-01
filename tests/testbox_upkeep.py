"""Guest-only upkeep. Run solely with the isolated fake tailnet and commands."""
from concurrent.futures import ThreadPoolExecutor, wait
import json
from pathlib import Path
import shutil
import subprocess
import tempfile

import testbox
from waiting import until


def schedule(box, task, **options):
    api = box.h.request
    return api(f"machines/{box.machine}/test-box/upkeep",
               {"revision": box.owner()["box"]["revision"], "task": task}, **options)


def verified(box, action):
    sql = box.h.sql
    return sql(f"""SELECT count(*) FROM box_repairs WHERE machine_id='{box.machine}'
                   AND actor='server-devops' AND '{action}'=ANY(action) AND outcome='exited'
                   AND code=0 AND verified_at IS NOT NULL""") == "1"


def fwupd_stamps():
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        testbox.make_box(root)
        # Model root ownership without privileges. GNU find supplies the
        # actual type, permissions, link count, size and ctime.
        find = root / "fakebin/find"
        find.write_text(r"""#!/bin/sh
[ "$2" = -xdev ] || exec /usr/bin/find "$@"
dirs=$(printf %s "$4" | sed 's/%U:%G/0:0/')
files=$(printf %s "$4" | sed "s/%U:%G/$OWNER/")
exec /usr/bin/find "$1" -xdev -type d -printf "$dirs" -o -printf "$files"
""")
        find.chmod(0o755)
        home = root / "home/sf-test"

        def inventory(owner="0:0"):
            script = Path(__file__).resolve().parents[1] / "src/runner/boxes/fingerprint.sh"
            lines = subprocess.check_output(["/bin/sh", script], text=True, env={
                "HOME": str(home), "USER": "sf-test", "SF_BOX_ROOT": str(root),
                "PATH": f"{root}/fakebin:/usr/bin:/bin", "OWNER": owner}).splitlines()
            assert lines[-1] == "done\tok"
            return {line for line in lines if line.startswith(("path\t", "cred\t"))}

        timers = root / "var/lib/systemd/timers"
        firmware = timers / "stamp-fwupd-refresh.timer"
        shadow = timers / "stamp-shadow.timer"
        devices = root / "var/cache/fwupd/devices.json"
        stamps = [firmware, shadow, devices]
        for path in stamps:
            path.parent.mkdir(parents=True, exist_ok=True)
            path.parent.chmod(0o755)
            path.touch()
            path.chmod(0o644)
        timers.parent.chmod(0o755)
        before = inventory()
        shadow.touch()  # Arch's midnight shadow timer
        assert inventory() == before
        firmware.touch()
        replacement = devices.with_suffix(".new")
        replacement.touch()
        replacement.chmod(0o644)
        replacement.replace(devices)
        assert inventory() == before
        assert inventory("1000:0") != before and inventory("0:1000") != before
        for path in stamps:
            sibling = path.with_name("another")
            sibling.touch()
            assert inventory() != before
            sibling.unlink()
            path.parent.chmod(0o700)
            assert inventory() != before
            path.parent.chmod(0o755)
            path.chmod(0o600)
            assert inventory() != before
            path.chmod(0o644)
            path.write_bytes(b"x")
            assert inventory() != before
            path.write_bytes(b"")
            link = root / "outside"
            link.hardlink_to(path)
            assert inventory() != before
            path.unlink()
            assert inventory() != before
            path.symlink_to(link)
            assert inventory() != before
            link.replace(path)
            assert inventory() == before
        (home / ".netrc").write_text("private")
        assert "cred\t/home/sf-test/.netrc" in inventory()



def rolling_ubuntu_recheck(box, root):
    (root / "etc/os-release").write_text("ID=ubuntu\nVERSION_ID=24.04\n")
    (root / "fakebin/pacman").unlink()
    fake = {
        "dpkg-query": """case "$*" in *fwupd) echo installed ;; *) printf 'fwupd 1.9\ntailscale 1.80\n' ;; esac""",
        "id": """[ "$*" = "-u" ] && { echo 1000; exit 0; }; exec /usr/bin/id "$@" """,
        "find": r"""[ "$2" = -xdev ] || exec /usr/bin/find "$@"
format=$(printf %s "$4" | sed 's/%U:%G/0:0/')
man_format=$(printf %s "$4" | sed 's/%U:%G/6:12/')
exec /usr/bin/find "$1" -xdev \( -path "$SF_BOX_ROOT/var/cache/man" -o \
    -path "$SF_BOX_ROOT/var/cache/man/*" \) -printf "$man_format" -o -printf "$format"
""",
    }
    for name, script in fake.items():
        tool = root / "fakebin" / name
        tool.write_text("#!/bin/sh\n" + script + "\n")
        tool.chmod(0o755)
    systemctl = root / "fakebin/systemctl"
    systemctl.write_text(systemctl.read_text() + """
if [ "$1" = show ] && [ "$2" = fwupd.service ]; then
    printf '%s\n' 'FragmentPath=/usr/lib/systemd/system/fwupd.service' 'DropInPaths=' 'PrivateTmp=yes'
fi
""")

    boot = (root / "proc/sys/kernel/random/boot_id").read_text().strip().replace("-", "")
    running = root / "fake-state/units-running"
    stopped = running.read_text()
    running.write_text(stopped + "fwupd.service loaded active running\n")
    private = []
    for location in ("tmp", "var/tmp"):
        parent = root / location
        parent.mkdir(parents=True, exist_ok=True)
        parent.chmod(0o1777)
        folder = parent / f"systemd-private-{boot}-fwupd.service-aB9sD0"
        folder.mkdir(mode=0o700)
        (folder / "tmp").mkdir()
        (folder / "tmp").chmod(0o1777)
        private.append(folder)

    stamp = root / "var/lib/systemd/timers/stamp-apt-daily.timer"
    cache = root / "var/cache/apt/pkgcache.bin"
    for path in (stamp, cache):
        path.parent.mkdir(parents=True)
        path.touch()
        path.chmod(0o644)
    cache.write_text("before")
    fwupd_metadata = [
        root / "var/cache/fwupd/metadata.xmlb",
        root / "var/lib/fwupd/metadata/lvfs/firmware.xml.zst",
        root / "var/lib/fwupd/metadata/lvfs/firmware.xml.zst.jcat",
    ]
    existing_stamps = [
        stamp.with_name("stamp-shadow.timer"),
        stamp.with_name("stamp-fstrim.timer"),
        stamp.with_name("stamp-apt-daily-upgrade.timer"),
        stamp.with_name("stamp-man-db.timer"),
        stamp.with_name("stamp-e2scrub_all.timer"),
        stamp.with_name("stamp-update-notifier-motd.timer"),
        root / "var/lib/apt/periodic/upgrade-stamp",
        root / "var/lib/apt/periodic/unattended-upgrades-stamp",
    ]
    for path in fwupd_metadata:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("firmware metadata before refresh")
        path.chmod(0o644)
    for path in existing_stamps:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.touch()
        path.chmod(0o644)

    stock_tag = (
        b"Signature: 8a477f597d28d172789f06886806bc55\n"
        b"# This file is a cache directory tag created by man-db.\n"
        b"# For information about cache directory tags, see:\n"
        b"#\thttp://www.brynosaurus.com/cachedir/\n"
    )
    man = root / "var/cache/man"
    man_tags = [man / "CACHEDIR.TAG", man / "pt_BR/CACHEDIR.TAG"]
    for path in man_tags:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(stock_tag)
        path.chmod(0o644)
    (man / "en").mkdir()
    (man / "de").mkdir()

    # Procfs models the host check, its own SSH chain and other guest work.
    proc = root / "proc"
    def process(pid, ppid, uid, *, marker=b"", loginuid=4294967295):
        path = proc / str(pid)
        path.mkdir()
        (path / "status").write_text(f"PPid: {ppid}\nUid: {uid} {uid} {uid} {uid}\nState: S (sleeping)\n")
        (path / "loginuid").write_text(str(loginuid))
        (path / "environ").write_bytes(marker)
        return path

    process(1, 0, 0)
    kernel = process(2, 0, 0)
    with (kernel / "status").open("a") as entry:
        entry.write("Kthread: 1\n")
    (kernel / "environ").unlink()
    process(20, 1, 1000)
    process(30, 20, 0)
    (proc / "self").symlink_to("30")
    scope = "0::/user.slice/user-1000.slice/user@1000.service/init.scope\n"
    for pid, parent, name, executable in [(21, 1, "systemd", "systemd"),
                                           (22, 21, "(sd-pam)", "systemd-executor")]:
        manager = process(pid, parent, 1000)
        (manager / "comm").write_text(name + "\n")
        (manager / "cgroup").write_text(scope)
        (manager / "exe").symlink_to("/usr/lib/systemd/" + executable)

    sql = box.h.sql
    endpoint = f"machines/{box.machine}/test-box/recheck"
    accept = f"machines/{box.machine}/test-box/accept"

    def recheck(ok):
        revision = box.owner()["box"]["revision"]
        assert box.h.request(endpoint, {"revision": revision}, timeout=60) == {"ok": ok}

    sql(f"""UPDATE test_boxes SET state='needs_look',reference=NULL,revision=revision+1,
             look='{{"reason":"setup"}}' WHERE machine_id='{box.machine}'""")
    recheck(True)
    assert sql(f"SELECT reference->'ubuntu-proof' ? 'v2' FROM test_boxes WHERE machine_id='{box.machine}'") == "t"

    # Who asks while the host checks the same finding gets the result of that
    # check, also with the revision from before it. So does who accepts it.
    hold, held = root / "fake-state/hold-check", root / "fake-state/check-held"
    ports = root / "fakebin/ss"
    stock_ports = ports.read_text()
    ports.write_text(f"#!/bin/sh\n[ ! -e '{hold}' ] || touch '{held}'\n"
                     f"while [ -e '{hold}' ]; do sleep .05; done\n" + stock_ports)
    hold.touch()
    with ThreadPoolExecutor() as pool:
        try:
            sql(f"""UPDATE test_boxes SET state='needs_look',revision=revision+1,
                     look='{{"reason":"setup"}}' WHERE machine_id='{box.machine}'""")
            until(held.exists, "the host's own check")
            seen = {"revision": box.owner()["box"]["revision"]}
            asked = [pool.submit(box.h.request, to, seen, timeout=60) for to in (endpoint, accept)]
            assert not wait(asked, timeout=.5).done
        finally:
            hold.unlink()
        assert [a.result() for a in asked] == [{"ok": True}] * 2 and box.owner()["box"]["state"] == "idle"
        assert box.h.request(endpoint, seen) == {"ok": True}
        # Accepted is what was seen. When the check finds something else, the
        # accept is refused with the new finding; an unchanged one is accepted.
        blocker = root / "etc/sudoers"
        blocker.touch()
        sql(f"""UPDATE test_boxes SET state='needs_look',revision=revision+1,
                 look='{{"reason":"changes","residue":["path added: /etc/seen"]}}' WHERE machine_id='{box.machine}'""")
        for status in (409, 200):
            held.unlink()
            hold.touch()
            try:
                seen = {"revision": box.owner()["box"]["revision"]}
                checked = pool.submit(box.h.request, endpoint, seen, timeout=60)
                until(held.exists, "the recheck")
                accepted = pool.submit(box.h.request, accept, seen, status=status, timeout=60)
                assert not wait([accepted], timeout=.5).done
            finally:
                hold.unlink()
            assert checked.result() == {"ok": False}
            if status == 409:
                assert "/etc/sudoers" in accepted.result()["error"] and box.owner()["box"]["state"] == "needs_look"
            else:
                assert accepted.result() == {"ok": True} and box.owner()["box"]["cleanup"]["result"] == "accepted"
    blocker.unlink()
    ports.write_text(stock_ports)
    sql(f"UPDATE test_boxes SET state='needs_look',look='{{\"reason\":\"setup\"}}',reference=NULL,revision=revision+1 WHERE machine_id='{box.machine}'")
    recheck(True)

    # Report an interrupted return without a note, as when inventory was
    # unavailable. An apparently tidy filesystem cannot attest process exit.
    sql(f"""UPDATE test_boxes SET state='needs_look',revision=revision+1,
             look='{{"reason":"unreachable","ending":"run_ended"}}' WHERE machine_id='{box.machine}';
             INSERT INTO box_events(machine_id,kind,detail)
             VALUES ('{box.machine}','released','{{"result":"needs_look","uncertain":true}}')""")
    stamp.touch()
    for path in existing_stamps + man_tags:
        path.touch()
    cache.write_text("after refreshed Ubuntu package metadata")
    for folder in private:
        shutil.rmtree(folder)
    running.write_text(stopped)

    for uid, marker, loginuid in [(1000, b"", 4294967295), (0, b"SF_COMMAND=detached\0", 4294967295),
                                 (0, b"", 1000)]:
        active = process(40, 1, uid, marker=marker, loginuid=loginuid)
        recheck(False)
        assert box.owner()["box"]["state"] == "needs_look"
        shutil.rmtree(active)

    user_unit = process(40, 21, 1000)
    (user_unit / "cgroup").write_text(scope.replace("init.scope", "app.slice/other.service"))
    (user_unit / "comm").write_text("systemd\n")
    (user_unit / "exe").symlink_to("/usr/lib/systemd/systemd")
    recheck(False)
    assert box.owner()["box"]["state"] == "needs_look"
    shutil.rmtree(user_unit)

    # Keep one real blocker so each look compares with the same reference.
    blocker = root / "etc/sudoers"
    blocker.touch()

    def may_stay(line, *other_blockers):
        recheck(False)
        residue = box.owner()["box"]["look"]["residue"]
        assert sorted(residue) == sorted(["path added: /etc/sudoers", *other_blockers]), residue
        recorded = sql(f"""SELECT detail->'may_stay' FROM box_events WHERE machine_id='{box.machine}'
                           AND kind='rechecked' ORDER BY id DESC LIMIT 1""")
        assert line in json.loads(recorded), (line, recorded)

    extra = cache.with_name("unexplained")
    extra.touch()
    may_stay("path changed: /var/cache/apt")
    extra.unlink()
    token = root / "home/sf-test/.netrc"
    token.write_text("private")
    recheck(False)
    assert box.owner()["box"]["look"]["reason"] == "credentials"
    token.unlink()
    blocker.unlink()
    recheck(True)
    assert box.owner()["box"]["state"] == "idle"

    # The next check uses the newly recorded reference. System temporary
    # roots may stay even if a service has written files inside them.
    blocker.touch()
    for folder in private:
        folder.mkdir(mode=0o700)
        (folder / "tmp").mkdir()
        (folder / "tmp").chmod(0o1777)
    running.write_text(stopped + "fwupd.service loaded active running\n")
    cache.write_text("next refresh")
    for path in fwupd_metadata:
        path.write_text("firmware metadata after refresh")
    for path in existing_stamps + man_tags:
        path.touch()
    private_file = private[0] / "tmp" / "unknown"
    private_file.touch()
    sql(f"""UPDATE test_boxes SET state='needs_look',revision=revision+1,
             look='{{"reason":"changes","ending":"run_ended"}}' WHERE machine_id='{box.machine}'""")
    may_stay("path added: /tmp/" + private[0].name)
    private_file.unlink()

    extra_firmware = fwupd_metadata[1].with_name("unexplained")
    extra_firmware.write_text("private")
    may_stay("path changed: /var/lib/fwupd")
    extra_firmware.unlink()

    extra_stamp = existing_stamps[-1].with_name("unattended-upgrades-extra-stamp")
    extra_stamp.touch()
    may_stay("path changed: /var/lib/apt")
    extra_stamp.unlink()

    records = fwupd_metadata + existing_stamps + man_tags
    for path in records:
        scope = "/" + "/".join(path.relative_to(root).parts[:3])
        outside = root / "fake-state/saved-record"
        outside.hardlink_to(path)
        may_stay(f"path changed: {scope}")
        outside.unlink()
        path.rename(outside)
        may_stay(f"path changed: {scope}")
        outside.rename(path)
        if path in existing_stamps:
            path.write_text("not an empty stamp")
            may_stay(f"path changed: {scope}")
            path.write_text("")

    invalid_tag = man_tags[1]
    invalid_tag.write_bytes(b"X" + stock_tag[1:])
    may_stay("path changed: /var/cache/man")
    invalid_tag.write_bytes(stock_tag)
    invalid_tag.parent.chmod(0o777)
    may_stay("path changed: /var/cache/man")
    invalid_tag.parent.chmod(0o755)
    outside_tag = root / "fake-state/stock-tag"
    outside_tag.write_bytes(stock_tag)
    invalid_tag.unlink()
    invalid_tag.symlink_to(outside_tag)
    may_stay("path changed: /var/cache/man")
    invalid_tag.unlink()
    invalid_tag.write_bytes(stock_tag)
    for location in ("de/CACHEDIR.TAG", "en/CACHEDIR.TAG", "pt_BR/unexplained"):
        extra_tag = man / location
        extra_tag.write_bytes(stock_tag)
        may_stay("path changed: /var/cache/man")
        extra_tag.unlink()

    # A local override withholds for the service, not its metadata.
    stock_unit = systemctl.read_text()
    systemctl.write_text(stock_unit.replace("DropInPaths=", "DropInPaths=/etc/override.conf"))
    may_stay("path changed: /var/lib/fwupd", "unit added: fwupd.service running")
    systemctl.write_text(stock_unit)
    blocker.unlink()

    recheck(True)
    assert box.owner()["box"]["state"] == "idle"
    created = [fwupd_metadata[2], existing_stamps[-1]]
    for path in created:
        path.unlink()
    sql(f"""UPDATE test_boxes SET state='needs_look',reference=NULL,revision=revision+1,
             look='{{"reason":"setup"}}' WHERE machine_id='{box.machine}'""")
    recheck(True)
    sql(f"""UPDATE test_boxes SET state='needs_look',revision=revision+1,
             look='{{"reason":"changes","ending":"run_ended"}}' WHERE machine_id='{box.machine}'""")
    blocker.touch()
    for path, scope, contents in zip(created, ["/var/lib/fwupd", "/var/lib/apt"],
                                     ["new metadata record", ""]):
        path.write_text(contents)
        path.chmod(0o644)
        may_stay(f"path changed: {scope}")
        path.unlink()
    blocker.unlink()
    recheck(True)
    print("✓ Ubuntu recheck proves routine churn and waits for interrupted guest work to finish", flush=True)

def before_first_use(box):
    fwupd_stamps()
    h = box.h
    status = box.folder / "status.json"
    initial = status.read_text()
    machine = testbox.designate(h, "newguest", "linux", new=True)
    fresh = testbox.Box(h, machine, box.pid, box.other)
    root = box.folder / "boxes/newguest.example.ts.net"
    units = root / "fake-state/units-enabled"
    units.write_text("sshd.service enabled\n")
    ctl = root / "fakebin/systemctl"
    ctl.write_text(ctl.read_text() + """
if [ "$*" = "enable tailscaled.service" ]; then
    echo 'tailscaled.service enabled' >> "$SF_BOX_ROOT/fake-state/units-enabled"
fi
""")
    turns = h.sql("SELECT count(*) FROM runs")
    schedule(fresh, "prepare", remote=h.USER, status=403)
    schedule(fresh, "prepare")
    until(lambda: verified(fresh, "startup"), "unattended startup before the first loan")
    assert units.read_text().count("tailscaled.service enabled") == 1
    assert fresh.owner()["box"]["state"] == "idle"
    assert not h.sql(f"SELECT 1 FROM box_events WHERE machine_id='{machine}' AND kind='taken'")
    assert not h.sql(f"SELECT 1 FROM project_environments WHERE machine_id='{machine}'")
    boot = root / "proc/sys/kernel/random/boot_id"
    boot.parent.mkdir(parents=True)
    boot.write_text("8bea947c-f221-4742-85de-832bdd6d86b1\n")
    stub = root / "fakebin/systemd-run"
    stub.write_text("""#!/bin/sh
[ "$*" = "--on-active=3s systemctl reboot" ] || exit 3
echo a3a3fb1f-6243-4186-8cd2-6d63de715b36 > "$SF_BOX_ROOT/proc/sys/kernel/random/boot_id"
""")
    stub.chmod(0o755)
    schedule(fresh, "reboot")
    until(lambda: verified(fresh, "reboot"), "a different boot ID, access and guest readiness")
    assert boot.read_text().startswith("a3a3fb1f")
    assert h.sql("SELECT count(*) FROM runs") == turns
    rolling_ubuntu_recheck(fresh, root)
    temp = status.with_suffix(".tmp")
    temp.write_text(initial)
    temp.replace(status)
    until(lambda: not fresh.owner()["box"]["live"], "removed guest to leave the shared pool")
    print("✓ Unassigned guest prepared before first use and verified after a guest reboot without a model turn", flush=True)


def while_held(box):
    # A real borrower holds the guest when the owner schedules maintenance.
    stub = box.root / "fakebin/pacman"
    stub.write_text("""#!/bin/sh
state="$SF_BOX_ROOT/fake-state"
case "$*" in
    "-Syu --noconfirm")
        echo updated >> "$state/update"
        echo 'sample 2' >> "$state/packages"
        exit 0 ;;
    "-Dk")
        echo proved >> "$state/update"
        exit 0 ;;
esac
""" + stub.read_text())
    schedule(box, "reboot")
    assert box.owner()["box"]["upkeep"] == "reboot"
    schedule(box, "update", status=409)
    schedule(box, "cancel")
    schedule(box, "update")
    assert box.owner()["box"]["upkeep"] == "update"
    assert "upkeep" not in box.view()
    assert box.lease() == "held" and not (box.root / "fake-state/update").exists()


def after_return(box):
    until(lambda: verified(box, "update"), "idle upkeep after the borrower left and the host restarted")
    assert not verified(box, "reboot")
    assert (box.root / "fake-state/update").read_text().splitlines() == ["updated", "proved"]
    assert "sample 2" in (box.root / "fake-state/packages").read_text()
    assert "upkeep" not in box.owner()["box"]
    print("✓ Idle update ran once after release, survived host restart and passed a separate package check", flush=True)
