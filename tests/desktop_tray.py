"""Operate the packaged AppIndicator menu on the isolated X11 and D-Bus session."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from contextlib import chdir
import ctypes
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import threading
import time
import uuid
from urllib.request import build_opener, ProxyHandler
from xml.etree import ElementTree

import dbus
from Xlib import X, display, protocol

import launcher


def find_interface(bus, name, interface, path="/"):
    # libayatana and libappindicator export the same interfaces at different paths.
    node = bus.get_object(name, path, introspect=False)
    introspect = dbus.Interface(node, "org.freedesktop.DBus.Introspectable")
    spec = ElementTree.fromstring(introspect.Introspect(timeout=2))
    if spec.find(f"interface[@name='{interface}']") is not None:
        return dbus.Interface(node, interface)
    for child in spec.findall("node"):
        if found := find_interface(bus, name, interface, path.rstrip("/") + "/" + child.get("name")):
            return found


def icon_file(bus, items):
    # Read the same PNG a panel would use, only inside this disposable session.
    menu, _ = next(iter(items.values()))
    interface = "org.kde.StatusNotifierItem"
    indicator = find_interface(bus, menu.bus_name, interface)
    assert indicator
    props = dbus.Interface(indicator, "org.freedesktop.DBus.Properties")
    directory = Path(props.Get(interface, "IconThemePath"))
    icon = (directory / (props.Get(interface, "IconName") + ".png")).resolve()
    assert icon.is_relative_to(Path(os.environ["SF_TEST_DISPLAY"]).resolve())
    return icon


def tray_items(bus, daemon, client, items, status):
    for name in bus.list_names():
        if not name.startswith(":"):
            continue
        try:
            if daemon.GetConnectionUnixProcessID(name) != client.pid:
                continue
            menu = find_interface(bus, name, "com.canonical.dbusmenu")
        except dbus.DBusException as error:
            # GTK can join the bus before exporting its indicator.
            if error.get_dbus_name().rsplit(".", 1)[-1] in ("NameHasNoOwner", "UnknownMethod", "UnknownObject", "ServiceUnknown"):
                continue
            raise
        if menu:
            _, layout = menu.GetLayout(0, -1, dbus.Array([], signature="s"))
            items.clear()
            items.update({str(p["label"]): (menu, key) for key, p, _ in layout[2]})
            return status in items
    return False


def click(items, label):
    menu, key = items[label]
    try:
        menu.Event(key, "clicked", dbus.Int32(0, variant_level=1), dbus.UInt32(0))
    except dbus.DBusException as error:
        # Quit may end the app before it answers the click.
        if not label.startswith("Quit ") or error.get_dbus_name() != "org.freedesktop.DBus.Error.NoReply":
            raise


def check_menu(items, title, status):
    assert list(items) == [status, "Show " + title, "Check in", "Switch server…",
                           "Reload " + title, "Quit " + title]
    menu, key = items[status]
    assert not menu.GetProperty(key, "enabled")


def check_drawer(screen, window_id, prompt, wait_until, *, action="Answer in chat",
                 filename="desktop-trial-check-in.png"):
    # Read WebKit's actual modal selection via the isolated Xvfb clipboard.
    # No test hooks in the workspace or access to the user's display.
    clipboard = screen.intern_atom("CLIPBOARD")
    utf8 = screen.intern_atom("UTF8_STRING")
    reader = screen.screen().root.create_window(0, 0, 1, 1, 0, X.CopyFromParent)

    def keys(*names):
        subprocess.run(["xdotool", "windowfocus", "--sync", window_id, "key", *names],
                       check=True, timeout=3)

    def rendered():
        keys("ctrl+a", "ctrl+c")
        if not screen.get_selection_owner(clipboard):
            return False
        reader.delete_property(utf8)
        reader.convert_selection(clipboard, utf8, utf8, X.CurrentTime)
        screen.sync()
        wait_until(lambda: reader.get_full_property(utf8, utf8))
        text = reader.get_full_property(utf8, utf8).value.decode()
        return all(label in text for label in ("Questions for you", prompt, action))

    try:
        # Capture before selecting the text so the focus ring stays visible.
        if folder := os.environ.get("SF_SCREENSHOTS"):
            time.sleep(.75)
            subprocess.run(["import", "-window", window_id, str(Path(folder) / filename)],
                           check=True, timeout=4)
        wait_until(rendered)
        keys("Escape")
    finally:
        reader.destroy()


def capture(items, label, name):
    """Render the exported menu using a GTK tray reader on the virtual screen."""
    folder = os.environ.get("SF_SCREENSHOTS")
    if not folder:
        return
    # GTK keeps its sandboxed icon loader until the reader exits. Keep that
    # lifetime separate from the test that waits for both desktops to exit.
    menu, _ = items[label]
    subprocess.run([sys.executable, "-B", __file__, menu.bus_name, menu.object_path, str(len(items)),
                    str(Path(folder) / (name + ".png"))], check=True, timeout=6,
                   env={**os.environ, "GDK_SCALE": "2"})


def capture_in_reader(bus_name, path, count, filename):
    assert os.environ["SF_TEST_DISPLAY"] == os.environ["HOME"]
    import gi
    gi.require_version("Gtk", "3.0")
    gi.require_version("DbusmenuGtk3", "0.4")
    from gi.repository import DbusmenuGtk3, Gdk, Gtk

    def pump():
        while Gtk.events_pending():
            Gtk.main_iteration_do(False)
        time.sleep(.02)

    native = DbusmenuGtk3.Menu.new(bus_name, path)
    for _ in range(75):
        pump()
        if len(native.get_children()) == int(count):
            break
    native.show_all()
    native.popup(None, None, None, None, 0, Gtk.get_current_event_time())
    for _ in range(12):
        pump()
    assert len(native.get_children()) == int(count)
    popup = native.get_window()
    image = Gdk.pixbuf_get_from_window(popup, 0, 0, popup.get_width(), popup.get_height())
    image.savev(filename, "png", [], [])
    native.popdown()
    native.destroy()


def launch_entry(env):
    # Exercise the installed Applications entry, with a different working
    # directory and no access to the installer's shell variables.
    apps = Path(env["XDG_DATA_HOME"]) / "applications"
    assert apps.is_relative_to(Path(env["SF_TEST_DISPLAY"]))
    entry = apps / "dev.subfloor.next.local.desktop"
    # One install has one entry. The trial is a developer's scratch server.
    assert list(apps.glob("*.desktop")) == [entry]
    result = subprocess.run(["gtk-launch", entry.name], check=True, env=env, timeout=7,
                            stderr=subprocess.PIPE, text=True)
    assert not result.stderr, result.stderr


def install_tree(env, executable):
    root = Path(__file__).resolve().parents[1]
    if not (root / "bin/subfloord").exists():
        # A checkout uses the debug host even if SF_DESKTOP points to release.
        install = Path(env["HOME"]) / "Installed build"
        (install / "bin").mkdir(parents=True)
        shutil.copy2(root / "target/debug/subfloord", install / "bin/subfloord")
        shutil.copy2(executable, install / "bin/subfloor-desktop")
        if web := env.get("SF_TEST_WEB"):
            version = json.loads((root / "web/package.json").read_text())["version"]
            shutil.copytree(web, install / "web/dist" / version)
        else:
            (install / "web").symlink_to(root / "web")
        (install / "desktop").symlink_to(root / "desktop")
        shutil.copytree(root / "scripts", install / "scripts")
        root = install
    return root / "scripts/subfloor"


def hide_window(screen, target, wait_until):
    # No window manager runs under Xvfb. Send its close request to the app.
    delete = screen.intern_atom("WM_DELETE_WINDOW")
    target.send_event(protocol.event.ClientMessage(
        window=target, client_type=screen.intern_atom("WM_PROTOCOLS"),
        data=(32, [delete, X.CurrentTime, 0, 0, 0])))
    screen.sync()
    wait_until(lambda: target.get_attributes().map_state == X.IsUnmapped)


def launch_trial(env, script, bus, daemon, screen, window, wait_until, hide, main, regular_alert):
    # Use the same session and screen as the existing client. The trial must
    # have a separate single-instance name, server, tray and browser profile.
    port = launcher.port(env["SF_PORT"])
    state = Path(env["HOME"]) / "state"
    # Keep the launcher's arbitrary working directory. integration.py loads
    # its test tools relative to the extracted archive.
    with chdir(Path.cwd()):
        import pilot
    pilot.host.port = int(port)
    # The trial's own token: any other local request is refused.
    pilot.host.state = state / "subfloor-next-trial"
    home = Path(env["HOME"]) / "fixture-codex-home"
    home.mkdir(mode=0o700)
    trial_env = dict(env, SF_TRIAL_PORT=port, XDG_STATE_HOME=str(state),
                     SF_CODEX=str(Path(__file__).with_name("fixture-codex").resolve()),
                     CODEX_HOME=str(home), SF_TIMEOUT="90", SF_DEFAULT_LEADS="host", SF_CLAUDE="/bin/false")
    command = [script, "trial"]
    trial = subprocess.Popen([*command, "desktop"], env=trial_env)
    title = "^Subfloor Next Trial$"
    try:
        items = {}
        wait_until(lambda: tray_items(bus, daemon, trial, items, "Running 0 · Action needed 0"), timeout=15)
        idle = icon_file(bus, items).read_bytes()
        first = window(title)
        assert int(first) != main.id
        capture(items, "Show Subfloor Next Trial", "desktop-trial-tray")
        if folder := os.environ.get("SF_SCREENSHOTS"):
            time.sleep(.75)
            # Any key ends the opening animation.
            subprocess.run(["xdotool", "windowfocus", "--sync", first, "key", "shift"], check=True, timeout=3)
            time.sleep(.75)
            subprocess.run(["import", "-window", first, str(Path(folder) / "desktop-trial-welcome.png")],
                           check=True, timeout=4)
        target = screen.create_resource_object("window", int(first))
        assert main.get_attributes().map_state == X.IsUnmapped
        hide(target)
        # On an empty server, discover a stopped OPS question through the
        # actual tray before the owner can open any project or project chat.
        api = pilot.host.request
        assert api("state")["projects"] == []
        prompt = "Which dev machine should I check?"

        def settle(row):
            api("questions/submit", {"id": str(uuid.uuid4()), "answers": [{"id": q, "version": 1, "choice": 0} for q in row["ids"]]})

        ops = api("ops/runs", {"request_id": str(uuid.uuid4()),
                               "prompt": "Prepare a dev machine\nCHECK_IN_QUESTION " + prompt})
        wait_until(lambda: api("state")["questions"] == 1 and api("status")["running"] == 0)
        row, = api("check-in")["asked"]
        assert row["conversation_id"] == ops["conversation_id"] and row["role"] == "OPS" and row["questions"] == [prompt]
        wait_until(lambda: tray_items(bus, daemon, trial, items, "Running 0 · Action needed 1"), timeout=21)
        alert = icon_file(bus, items).read_bytes()
        assert alert != idle and alert != regular_alert
        assert not any(prompt in item for item in items)
        assert target.get_attributes().map_state == X.IsUnmapped
        click(items, "Check in")
        assert window(title) == first
        check_drawer(screen, first, prompt, wait_until,
                     filename="desktop-trial-ops.png")
        settle(row)
        # The answer wakes the chat a moment later.
        wait_until(lambda: api("status") == {"running": 0, "action_needed": 0}
                   and all(q.get("delivered") for q in api("questions?ops=true")["questions"]))
        assert "asked" not in api("check-in")
        hide(target)
        print("✓ Trial tray opened an open DevOps question on an empty server", flush=True)

        # A second client starts work while the window is hidden. Wait for
        # the real tray refresh on this server with no forced navigation.
        project = pilot.repository(home.parent / "Trial calculator")
        question = "How should the report open?"
        layout = "Choose a report layout\nCHECK_IN_QUESTION " + question
        turn = api(f"projects/{project['id']}/runs", {"kind": "ask", "prompt": layout})
        wait_until(lambda: "asked" in api("check-in") and api("status")["running"] == 0)
        batch, = api("check-in")["asked"]
        assert batch["conversation_id"] == turn["conversation_id"] and batch["questions"] == [question]
        wait_until(lambda: tray_items(bus, daemon, trial, items, "Running 0 · Action needed 1"), timeout=21)
        assert icon_file(bus, items).read_bytes() == alert
        assert target.get_attributes().map_state == X.IsUnmapped
        assert api("status") == {"running": 0, "action_needed": 1}
        check_menu(items, "Subfloor Next Trial", "Running 0 · Action needed 1")
        assert not any(question in item or layout in item for item in items)
        capture(items, "Show Subfloor Next Trial", "desktop-trial-question")
        click(items, "Check in")
        assert window(title) == first
        assert main.get_attributes().map_state == X.IsUnmapped
        check_drawer(screen, first, question, wait_until)
        assert api("check-in")["asked"] == [batch]
        hide(target)
        click(items, "Show Subfloor Next Trial")
        assert window(title) == first
        settle(batch)
        wait_until(lambda: api("status") == {"running": 0, "action_needed": 0})
        hide(target)
        wait_until(lambda: tray_items(bus, daemon, trial, items, "Running 0 · Action needed 0"), timeout=21)
        assert icon_file(bus, items).read_bytes() == idle
        assert target.get_attributes().map_state == X.IsUnmapped
        print("✓ Hidden trial tray opened the question in Check in, then cleared on another client's answer", flush=True)
        # A second launch hands over to the running client and leaves.
        subprocess.run([*command, "desktop"], env=trial_env, timeout=24, check=True)
        assert window(title) == first
        assert main.get_attributes().map_state == X.IsUnmapped
        click(items, "Quit Subfloor Next Trial")
        assert trial.wait(timeout=6) == 0
        # Closing the desktop must leave the trial host available to other clients.
        with build_opener(ProxyHandler({})).open(f"http://127.0.0.1:{port}/api/status", timeout=3) as reply:
            assert reply.status == 200
    finally:
        if trial.poll() is None:
            trial.terminate()
            trial.wait(timeout=5)
        subprocess.run([*command, "stop"], env=trial_env, timeout=24, check=True)
    return trial_env


def check_install_stops(env, trial_env, script, bus, daemon, screen, window, wait_until):
    # Two real hosts and hidden tray processes, with the same executable and
    # session bus. Install again and stop the trial: the other remains live.
    # This server claims its own state, never the computer.
    local_env = dict(env, SF_CODEX="/bin/false", SF_CLAUDE="/bin/false", SF_SCRATCH_SERVER="1",
                     SUBFLOOR_URL=f"http://127.0.0.1:{env['SF_PORT']}/")
    state = Path(local_env["HOME"]) / ".local/state/subfloor-next"
    trial_state = Path(trial_env["XDG_STATE_HOME"]) / "subfloor-next-trial"
    idle = "Running 0 · Action needed 0"
    clients = []

    def start(command, settings, title, directory, **kwargs):
        client = subprocess.Popen(command, env=settings, **kwargs)
        clients.append(client)
        items = {}
        wait_until(lambda: tray_items(bus, daemon, client, items, idle), timeout=15)
        target = screen.create_resource_object("window", int(window(f"^{title}$")))
        hide_window(screen, target, wait_until)
        pidfiles = [directory / "subfloord.pid", directory / "postgres/postmaster.pid"]
        pids = [path.read_text().splitlines()[0] for path in pidfiles]
        assert all(Path(f"/proc/{pid}/exe").exists() for pid in pids)
        return client, target, pidfiles, pids

    def tray_menu(client):
        items = {}
        assert tray_items(bus, daemon, client, items, idle)
        return items

    def assert_running(profile, port):
        client, target, pidfiles, pids = profile
        assert client.poll() is None
        assert target.get_attributes().map_state == X.IsUnmapped
        assert [path.read_text().splitlines()[0] for path in pidfiles] == pids
        assert all(Path(f"/proc/{pid}/exe").exists() for pid in pids)
        tray_menu(client)
        with build_opener(ProxyHandler({})).open(f"http://127.0.0.1:{port}/api/status", timeout=3) as reply:
            assert reply.status == 200

    def assert_stopped(profile):
        client, _, pidfiles, pids = profile
        client.wait(timeout=5)
        assert all(not path.exists() for path in pidfiles)
        assert all(not Path(f"/proc/{pid}/exe").exists() for pid in pids)

    local = [script]
    trial = [script, "trial"]
    try:
        # Emulate an earlier checkout launch whose desktop was subsequently
        # rebuilt or removed. The kernel still has the old executable open.
        old = Path(env["HOME"]) / "Old checkout"
        binary = old / "desktop/target/debug/subfloor-desktop"
        binary.parent.mkdir(parents=True)
        shutil.copy2(script.parents[1] / "bin/subfloor-desktop", binary)
        subprocess.run([*local, "start"], env=local_env, timeout=24, check=True)
        old_env = dict(local_env, SF_STATE=str(state))
        regular = start([binary], old_env, "Subfloor", state, cwd=old)
        binary.unlink()
        assert os.readlink(f"/proc/{regular[0].pid}/exe").endswith(" (deleted)")
        pilot = start([*trial, "desktop"], trial_env, "Subfloor Next Trial", trial_state)
        subprocess.run([*local, "install"], env=local_env, timeout=45, check=True)
        assert_stopped(regular)
        assert_running(pilot, trial_env["SF_TRIAL_PORT"])

        regular = start([*local, "desktop"], local_env, "Subfloor", state)
        subprocess.run([*local, "install"], env=local_env, timeout=45, check=True)
        assert_stopped(regular)
        assert_running(pilot, trial_env["SF_TRIAL_PORT"])

        regular = start([*local, "desktop"], local_env, "Subfloor", state)
        click(tray_menu(pilot[0]), "Quit Subfloor Next Trial")
        subprocess.run([*trial, "stop"], env=trial_env, timeout=45, check=True)
        assert_stopped(pilot)
        assert_running(regular, local_env["SF_PORT"])
        print("✓ Each install stopped the regular hidden tray (including a deleted checkout executable), host and PostgreSQL while the trial stayed running, and stopping the trial left the regular one running",
              flush=True)
    finally:
        for client in clients:
            if client.poll() is None:
                client.terminate()
                client.wait(timeout=5)
        for command, settings in [(trial, trial_env), (local, local_env)]:
            subprocess.run([*command, "stop"], env=settings, timeout=24, check=True)


def exercise(executable, window, wait_until):
    assert os.environ["SF_TEST_DISPLAY"] == os.environ["HOME"]
    assert ctypes.CDLL(None).prctl(36, 1, 0, 0, 0) == 0  # Reap detached trial processes.
    requests = []
    available = True

    class Status(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            requests.append(self.path)
            status = self.path == "/api/status"
            body = b'{"running":2,"action_needed":3}' if status else b""
            if self.path == "/":
                body = b'''<!doctype html>Workspace
                    <script>
                      window.addEventListener("subfloor:check-in", () => fetch("/opened"))
                      fetch("/ready")
                    </script>'''
            self.send_response(503 if status and not available else 200)
            self.send_header("Content-Type", "application/json" if status else "text/html")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    bus = dbus.SessionBus()
    daemon = dbus.Interface(bus.get_object("org.freedesktop.DBus", "/org/freedesktop/DBus"),
                            "org.freedesktop.DBus")
    screen = display.Display()
    with ThreadingHTTPServer(("127.0.0.1", int(launcher.port())), Status) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        env = {**os.environ, "SUBFLOOR_URL": f"http://127.0.0.1:{server.server_port}",
               "SF_PORT": launcher.port(str(server.server_port))}
        # The profiles installed here keep their state in this disposable home,
        # never beside the suite's own running server.
        env.pop("SF_STATE", None)
        script = install_tree(env, executable)
        subprocess.run([script, "install"], env=env, timeout=8, check=True)
        client = subprocess.Popen([executable], env=env)
        try:
            workspace = window("^Subfloor$")
            main = screen.create_resource_object("window", int(workspace))
            items = {}

            def hide(target=main):
                hide_window(screen, target, wait_until)
                assert client.poll() is None

            wait_until(lambda: "/ready" in requests and tray_items(bus, daemon, client, items, "Running 2 · Action needed 3"))
            check_menu(items, "Subfloor", "Running 2 · Action needed 3")
            icon = icon_file(bus, items)
            alert = icon.read_bytes()
            capture(items, "Show Subfloor", "desktop-tray")
            hide()
            trial_env = launch_trial(env, script, bus, daemon, screen, window, wait_until, hide, main, alert)
            # Repeated successful probes should leave the regular tray PNG in place.
            assert icon_file(bus, items) == icon
            click(items, "Show Subfloor")
            assert window("^Subfloor$") == workspace
            assert "/opened" not in requests
            hide()
            click(items, "Check in")
            assert window("^Subfloor$") == workspace
            wait_until(lambda: "/opened" in requests)
            assert requests.count("/") == 1
            hide()
            launch_entry(env)
            assert window("^Subfloor$") == workspace
            print("✓ GTK opened the Applications entry in its original window", flush=True)
            available = False
            click(items, "Reload Subfloor")
            wait_until(lambda: tray_items(bus, daemon, client, items, "Daemon unavailable"))
            assert icon_file(bus, items).read_bytes() != alert
            hide()
            click(items, "Check in")
            assert window("^Subfloor$") == workspace
            # The app hides the window after it has handled the click before.
            hide()
            available = True
            before = requests.count("/")
            click(items, "Reload Subfloor")
            assert window("^Subfloor$") == workspace
            wait_until(lambda: requests.count("/ready") > before)
            assert icon_file(bus, items).read_bytes() == alert
            click(items, "Switch server…")
            picker = window("Servers")
            assert picker != workspace
            click(items, "Check in")
            assert window("Servers") == picker
            click(items, "Quit Subfloor")
            assert client.wait(timeout=5) == 0
            assert requests.count("/opened") == 1, [path for path in requests if path != "/api/status"]
            check_install_stops(env, trial_env, script, bus, daemon, screen, window, wait_until)
        finally:
            if client.poll() is None:
                client.terminate()
                client.wait(timeout=5)
            screen.close()
            server.shutdown()
            worker.join(timeout=5)
            launcher.reap()


if __name__ == "__main__":
    capture_in_reader(*sys.argv[1:])
