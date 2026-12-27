"""Linux WebKit smoke test under a disposable X server and session bus."""
from pathlib import Path
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import hashlib
import json
import os
import random
import subprocess
import sys
import tempfile
import threading
import time

from screen_reader import ScreenReader


def exercise(port, project, request, wait_for, await_input):
    request("projects", {"name": "Inventory", "path": str(Path(project["path"]).parent / "inventory"), "create": True})
    turn = request(f"projects/{project['id']}/runs", {
        "kind": "ask", "prompt": "Long running investigation of the calculator totals",
    })
    await_input(turn, lambda row: row["input_open"] and row["live_message"])
    display(port)
    row = wait_for(turn, "complete", timeout=5)
    assert [(i["status"], i["body"]) for i in row["inputs"]] == [("accepted", CORRECTION)], row
    history = request("state?conversation="+turn["conversation_id"])["runs"]
    assert len(history) == 1
    print("✓ Desktop WebKit sent steering, closed the navigation with Escape, switched projects, opened Status and Help, and handled denied access and a native server switcher", flush=True)
    path = f"projects/{project['id']}"
    request(path + "/docs", {"kind": "doc", "title": "Field notes", "body": "# Field notes"})
    job = wait_for(request(path + "/runs", {"kind": "build", "prompt": "Calculate totals."}), "verified")
    files = {item["name"]: hashlib.sha256(request("outputs/" + item["id"], raw=True)[1]).hexdigest()
             for item in job["outputs"]}
    display(port, "--workspace-downloads", job["id"], json.dumps(files))
    print("✓ Desktop deck navigation, video playback, exact output bytes, document and private timing CSV downloads", flush=True)
    prices = b"item,euros\nroof,12\n"
    (Path(project["path"]) / "price list.csv").write_bytes(prices)
    sent = request(path + "/files/path", {"path": "price list.csv"})
    # Keep a question open so automatic close cannot retire the file before the download.
    checked = wait_for(request(path + "/runs", {"kind": "ask", "prompt": "CHECK_IN_QUESTION Check these prices.",
                                               "files": [sent["id"]]}), "complete")
    assert checked["files"][0]["id"] == sent["id"] and not checked["files"][0].get("deleted")
    display(port, "--sent-file", sent["name"], hashlib.sha256(prices).hexdigest())
    print("✓ Desktop saved a file sent with a message from its chat", flush=True)
    display(port, "--tray")
    print("✓ Linux regular and trial trays on one bus, counts, hide, restore, second launch, reload, server picker, quit and install again", flush=True)


def display(port, *args):
    with tempfile.TemporaryDirectory(prefix="subfloor-screen-") as directory:
        home = Path(directory)
        default = Path("bin/subfloor-desktop")
        if not default.exists():
            default = Path("desktop/target/release/subfloor-desktop")
        desktop = Path(os.environ.get("SF_DESKTOP", default)).absolute()
        env = {k: os.environ[k] for k in ("PATH", "LANG", "SF_SCREENSHOTS", "SF_TEST_WEB") if k in os.environ}
        env.update(HOME=directory, XDG_RUNTIME_DIR=directory, XDG_CONFIG_HOME=str(home/"config"),
                   XDG_DATA_HOME=str(home/"data"), XDG_CACHE_HOME=str(home/"cache"),
                   SUBFLOOR_URL=f"http://127.0.0.1:{port}", GDK_BACKEND="x11",
                   WEBKIT_DISABLE_DMABUF_RENDERER="1", NO_AT_BRIDGE="1", GSETTINGS_BACKEND="memory",
                   LIBGL_ALWAYS_SOFTWARE="1", SF_TEST_DISPLAY=directory)
        if str(port) == os.environ.get("SF_TEST_PORT"):
            # This computer's own server: the client signs in with its token.
            env.update(SF_PORT=str(port), SF_STATE=str(Path(os.environ["SF_TEST_TOKEN"]).parents[1]))
        # Record the system-browser handoff without launching a real browser.
        opener = home / "xdg-open"
        opener.write_text('#!/bin/sh\nprintf "%s\\n" "$@" >> "$HOME/opened-urls"\n')
        opener.chmod(0o700)
        env["PATH"] = directory + os.pathsep + env["PATH"]
        mesa = Path("/usr/share/glvnd/egl_vendor.d/50_mesa.json")
        if mesa.exists():
            env["__EGL_VENDOR_LIBRARY_FILENAMES"] = str(mesa)
        # No service directories or interaction with the user's desktop.
        bus = home / "session.conf"
        bus.write_text("""<busconfig>
          <type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>
          <policy context="default">
            <allow send_destination="*"/><allow receive_sender="*"/><allow own="*"/>
          </policy>
        </busconfig>""")
        launch = home / "working directory"
        launch.mkdir()
        # With xvfb-run -a, two suites that start together can end up on one display.
        number = str(random.randrange(100, 50000))
        subprocess.run(["xvfb-run", "-n", number, "-s", "-screen 0 1366x850x24 -extension GLX",
                        "dbus-run-session", "--config-file="+str(bus), "--", sys.executable,
                        str(Path(__file__).absolute()), str(desktop), *args], check=True, env=env,
                       cwd=launch, timeout=150 if "--tray" in args else 90)


CORRECTION = "Confirm the total in euros and finish now"
DOCS_URL = (Path(__file__).absolute().parents[1] / "docs/site-url.txt").read_text().strip()


def docs_url(path):
    if "/blob/main/" in DOCS_URL:
        if path == "guide/index.html":
            path = "docs/README.md"
        else:
            path = path.replace("help/", "docs/", 1).replace(".html", ".md", 1)
    return DOCS_URL + path


def interact(executable):
    if (os.environ.get("SF_TEST_DISPLAY") != os.environ["HOME"]
            or not os.environ["DISPLAY"].startswith(":") or int(os.environ["DISPLAY"][1:]) < 99):
        sys.exit("This test must launch its own virtual display.")

    def x11(*args):
        return subprocess.run(["xdotool", *map(str, args)], check=True, text=True,
                              capture_output=True, timeout=7).stdout.strip()

    def window(name):
        return x11("search", "--sync", "--onlyvisible", "--name", name).splitlines()[-1]

    def click(target, x, y):
        x11("windowfocus", "--sync", target, "mousemove", "--window", target, x, y, "click", "1")
        time.sleep(.25)

    def press(name, role=""):
        click(workspace, *reader.find(name, role))

    def shot(name, target):
        if folder := os.environ.get("SF_SCREENSHOTS"):
            time.sleep(.15)
            subprocess.run(["import", "-window", target, str(Path(folder)/f"desktop-{name}.png")],
                           check=True, timeout=4)

    def wait_until(condition, timeout=7):
        until = time.monotonic() + timeout
        while time.monotonic() < until:
            if condition():
                return
            time.sleep(.05)
        raise AssertionError("Desktop condition timed out")

    def selected_text(target):
        # Read WebKit's actual selected text through this test's X11 clipboard.
        from Xlib import X, display
        screen = display.Display()
        reader = screen.screen().root.create_window(0, 0, 1, 1, 0, X.CopyFromParent)
        clipboard = screen.intern_atom("CLIPBOARD")
        utf8 = screen.intern_atom("UTF8_STRING")
        try:
            x11("windowfocus", "--sync", target, "key", "ctrl+a", "ctrl+c")
            time.sleep(.1)
            wait_until(lambda: screen.get_selection_owner(clipboard))
            reader.convert_selection(clipboard, utf8, utf8, X.CurrentTime)
            screen.sync()
            wait_until(lambda: reader.get_full_property(utf8, utf8))
            return reader.get_full_property(utf8, utf8).value.decode()
        finally:
            reader.destroy()
            screen.close()

    if "--tray" in sys.argv:
        import desktop_tray
        desktop_tray.exercise(executable, window, wait_until)
        return
    if "--downloads" in sys.argv:
        import downloads
        downloads.interact(executable, window, click, shot, wait_until)
        return

    reader = ScreenReader()
    client = subprocess.Popen([executable])
    try:
        workspace = window("^Subfloor$")
        # The opening animation covers a new window until any key or click.
        reader.find("Switch project, .*")
        x11("windowfocus", "--sync", workspace, "key", "shift")
        time.sleep(.5)
        if "--workspace-downloads" in sys.argv:
            import downloads
            downloads.workspace(workspace, reader, press, shot, wait_until, x11, sys.argv[-2], json.loads(sys.argv[-1]))
            return
        if "--sent-file" in sys.argv:
            import downloads
            downloads.sent(workspace, press, shot, wait_until, *sys.argv[-2:])
            return
        if "--converter" in sys.argv:
            import converter_ui
            converter_ui.interact(workspace, reader, press, shot, wait_until, x11, Path(sys.argv[-1]))
            return
        press("Message", "entry")
        x11("type", "--delay", "5", CORRECTION)
        shot("steer", workspace)
        x11("key", "Return")
        time.sleep(.85)
        shot("accepted", workspace)
        # Escape clears the navigation's search box, then closes the drawer from the empty one.
        press("Switch project, current project Calculator")
        # A busy machine opens the drawer later than the next key.
        reader.find("Search projects", "entry")
        x11("type", "Inv")
        reader.find("Clear search")
        x11("key", "Escape")
        # The project name is the button label. Sharing is its accessible description.
        reader.find("Calculator", "button", description="Personal")
        x11("key", "Escape")
        press("Switch project, current project Calculator")
        # A busy machine opens the drawer later than the next key.
        reader.find("Search projects", "entry")
        x11("type", "Inventory")
        time.sleep(.3)
        shot("project-search", workspace)
        inventory = reader.find("Inventory", "button", description="Personal")
        assert ["button", "Calculator"] not in reader.look()[0]
        click(workspace, *inventory)
        press("What are we working on.", "heading")
        switched = selected_text(workspace)
        assert "Inventory" in switched and "What are we working on?" in switched, switched
        press("Switch project, current project Inventory")
        x11("type", "Calculator")
        click(workspace, *reader.find("Calculator", "button", description="Personal"))
        reader.find("Switch project, current project Calculator")
        press("Status")
        x11("mousemove", "--window", workspace, 820, 420)
        shot("status", workspace)
        press("Status", "heading")
        status = selected_text(workspace)
        assert "Connected" in status and "Your usage limits" in status, status
        x11("key", "Escape")
        press("Settings", "button")
        reader.find("Project mode")
        shot("settings", workspace)
        # The circled i beside the Settings title opens the manual.
        press("Subfloor help", "link")
        opened = Path(os.environ["HOME"]) / "opened-urls"
        wait_until(lambda: opened.exists() and opened.read_text().strip())
        assert opened.read_text().splitlines() == [docs_url("help/workspace.html")]
        press("Switch project, .*")
        x11("mousemove", "--window", workspace, 820, 420)
        shot("menu", workspace)
        press("Switch server", "link")
        picker = window("Servers")
        time.sleep(.4)
        shot("picker", picker)
    finally:
        client.terminate()
        client.wait(timeout=5)

    requests = []
    status_code = 403

    class AccessFixture(BaseHTTPRequestHandler):
        def log_message(self, *_):
            pass

        def do_GET(self):
            requests.append(self.path)
            self.send_response(status_code)
            if self.path == "/api/status":
                self.send_header("Content-Type", "application/json")
                body = b'{"running":0,"action_needed":0}'
            else:
                self.send_header("Content-Type", "text/html")
                body = (f'<!doctype html><form action="/draft"><label>Draft <input name="body"></label>'
                        f'<button>Send</button></form><a href="{docs_url("help/tailscale.html#1-set-up-access-in-tailscale")}">'
                        'Read documentation</a>').encode()
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with ThreadingHTTPServer(("127.0.0.1", 0), AccessFixture) as server:
        worker = threading.Thread(target=server.serve_forever, daemon=True)
        worker.start()
        client = subprocess.Popen([executable], env={**os.environ,
            "SUBFLOOR_URL": f"http://127.0.0.1:{server.server_port}"})
        try:
            workspace = window("^Subfloor$")
            wait_until(lambda: requests.count("/api/status") >= 2, timeout=4)
            shot("access", workspace)
            assert requests == ["/api/status", "/api/status"], requests
            # Retry and Switch are on the trusted access page. A root request
            # with a 403 would instead show arbitrary server content.
            press("Retry now", "link")
            wait_until(lambda: len(requests) >= 3, timeout=2)
            assert set(requests) == {"/api/status"}, requests
            press("Switch server", "link")
            picker = window("Servers")
            shot("access-picker", picker)
            status_code = 200
            wait_until(lambda: "/" in requests)
            # A failed status poll after connection must leave the page (and
            # its unsent form text) intact, including after status recovers.
            time.sleep(.4)
            x11("windowraise", workspace)
            click(workspace, 110, 20)
            x11("type", "Pending draft")
            # Same-tab document destinations (including former bookmarks)
            # must open in the external browser and keep the workspace draft.
            x11("key", "Tab", "Tab", "Return")
            wait_until(lambda: len(opened.read_text().splitlines()) >= 2)
            assert opened.read_text().splitlines() == [
                docs_url("help/workspace.html"), docs_url("help/tailscale.html#1-set-up-access-in-tailscale")]
            before = requests.count("/api/status")
            status_code = 503
            wait_until(lambda: requests.count("/api/status") > before, timeout=17)
            time.sleep(.2)
            before = requests.count("/api/status")
            status_code = 200
            wait_until(lambda: requests.count("/api/status") > before)
            time.sleep(.2)
            assert requests.count("/") == 1, requests
            click(workspace, 110, 20)
            x11("key", "Return")
            wait_until(lambda: "/draft?body=Pending+draft" in requests)
        finally:
            client.terminate()
            client.wait(timeout=5)
            server.shutdown()
            worker.join(timeout=5)


if __name__ == "__main__":
    interact(sys.argv[1])
