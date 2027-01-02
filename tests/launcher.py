"""Exercise background launch, a side-by-side scratch trial and upgrade with a private Linux HOME.

Usage: python3 tests/launcher.py PREVIOUS.tar.gz [CANDIDATE.tar.gz]
Without CANDIDATE, use the built debug host and the checkout's launcher.
"""
from concurrent.futures import ThreadPoolExecutor
import ctypes
import json
import os
from pathlib import Path
import select
import shutil
import socket
import subprocess
import sys
import tarfile
import time
import urllib.request
import uuid

import scratch

ROOT = Path(__file__).resolve().parents[1]


def trial_folder(prefix):
    # The runner's TMPDIR plus .local/state/subfloor-next-trial/pg exceeds
    # the launcher's socket path limit. Keep a short private home outside
    # /tmp, which the trial provider's sandbox replaces.
    return scratch.folder(prefix, dir="/var/tmp")


def unpack(archive, dest):
    with tarfile.open(archive, "r:gz") as bundle:
        bundle.extractall(dest, filter="data")
    return next(dest.iterdir())


def fixture(path, command):
    path.unlink(missing_ok=True)
    path.write_text("#!/bin/sh\n" + command + "\n")
    path.chmod(0o700)


def port(other=None):
    while True:
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            number = str(sock.getsockname()[1])
        if number not in ("39170", "39171", other):
            return number


def candidate_tree(dest):
    if len(sys.argv) == 3:
        return unpack(sys.argv[2], dest)
    (dest / "bin").mkdir(parents=True)
    for binary in ("subfloord", "sf"):
        shutil.copy2(ROOT / "target/debug" / binary, dest / "bin")
    (dest / "scripts").mkdir()
    for name in ("env", "subfloor", "install-launcher", "install-stop", "one-install", "sc"):
        shutil.copy2(ROOT / "scripts" / name, dest / "scripts")
    (dest / "web").symlink_to(ROOT / "web")
    return dest


def launch(tree, action, env, error=None, *, timeout=45):
    proc = subprocess.run(["scripts/subfloor", *action.split()], cwd=tree, env=env,
                          stdin=subprocess.DEVNULL, capture_output=True, text=True, timeout=timeout)
    if error is None:
        if proc.returncode:
            print(proc.stderr, file=sys.stderr, flush=True)
        proc.check_returncode()
    else:
        assert proc.returncode != 0 and error in proc.stderr, proc
    return proc


def install_running(tree, env, state):
    pidfiles = [state / "subfloord.pid", state / "postgres/postmaster.pid"]
    processes = [Path("/proc", path.read_text().splitlines()[0], "exe") for path in pidfiles]
    assert all(process.exists() for process in processes)
    launch(tree, "install", env)
    assert not any(path.exists() for path in pidfiles + processes)
    apps = Path(env.get("XDG_DATA_HOME", Path(env["HOME"]) / ".local/share")) / "applications"
    entry = apps / "dev.subfloor.next.local.desktop"
    assert f'"{tree}/scripts/subfloor"' in entry.read_text()


def replaced_checkout(previous, candidate, env):
    # A checkout rebuild replaces target/debug/subfloord while the original
    # process keeps its executable open. Use only a disposable extraction.
    debug = previous / "target/debug"
    debug.parent.mkdir()
    (previous / "bin").rename(debug)
    binary = debug / "subfloord"
    state = Path(env["SF_STATE"])
    pidfile = state / "subfloord.pid"
    launch(previous, "start", env)
    try:
        pid = pidfile.read_text().strip()
        replacement = shutil.copy2(binary, debug / "replacement")
        replacement.replace(binary)
        assert os.readlink(f"/proc/{pid}/exe") == f"{binary} (deleted)"
        install_running(candidate, env, state)
    finally:
        if pidfile.exists() or (state / "postgres/postmaster.pid").exists():
            launch(previous, "stop", env)
        reap()
    print("✓ Install stopped a previous checkout after its debug executable was replaced.")


def environment(path):
    pairs = path.read_bytes().decode().strip("\0").split("\0")
    return dict(pair.split("=", 1) for pair in pairs if pair)


def owner(state):
    # Releases before the owner token count any local caller as the owner.
    token = Path(state, "owner/token")
    return {"Authorization": "Bearer " + token.read_text().strip()} if token.exists() else {}


def reap(timeout=5):
    # Only the test's own descendants, including detached hosts and PostgreSQL.
    until = time.monotonic() + timeout
    while time.monotonic() < until:
        try:
            if not os.waitpid(-1, os.WNOHANG)[0]:
                time.sleep(.05)
        except ChildProcessError:
            return
    raise AssertionError("A service did not exit")


def no_connection(listener):
    listener.setblocking(False)
    try:
        listener.accept()
    except BlockingIOError:
        return
    raise AssertionError("The launcher contacted a foreign listener")


def stop_during_input(tree, env):
    # Leave a verified CLI waiting for its input. Stopping must still work,
    # and a replacement listener must never receive the delayed POST.
    project = str(uuid.uuid4())
    window = json.dumps({"project_id": project, "observed_at": int(time.time()), "window_minutes": 15, "version": "1.2.3",
                         "availability": "up", "coverage": "complete",
                         "errors": dict.fromkeys(("timeout", "upstream", "database", "application", "other"), 0)})
    command = ["scripts/subfloor", "trial", "cli", "diagnostics", "import", project, "--revision", str(uuid.uuid4())]
    proc = subprocess.Popen(command, cwd=tree, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE, text=True)
    try:
        for _ in range(250):
            assert proc.poll() is None, proc.stderr.read()
            if Path(f"/proc/{proc.pid}/exe").samefile(tree / "bin/sf"):
                # During exec, /proc can expose the new executable before
                # its environment is available.
                settings = environment(Path(f"/proc/{proc.pid}/environ"))
                if settings:
                    break
            time.sleep(.02)
        else:
            raise AssertionError("The trial client did not start")
        assert settings["SF_PORT"] == env["SF_TRIAL_PORT"]
        assert not {"SF_DATABASE_URL", "SF_TRIAL_PORT", "SUBFLOOR_URL", "PGHOST",
                    "PGOPTIONS", "SF_TAILNET_HOST", "SF_OWNER"}.intersection(settings)
        launch(tree, "trial stop", env)
        with socket.socket() as foreign:
            foreign.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            foreign.bind(("127.0.0.1", int(env["SF_TRIAL_PORT"])))
            foreign.listen()
            out, err = proc.communicate(window, timeout=5)
            assert proc.returncode != 0 and not out and "Diagnostics unavailable" in err, (out, err)
            assert project not in err
            no_connection(foreign)
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=5)


def upgrade_entries(previous, candidate, home, first):
    data = home / "menu data"
    apps = data / "applications"
    state = home / "trial menu state"
    env = dict(first, XDG_DATA_HOME=str(data), XDG_STATE_HOME=str(state),
               SF_TRIAL_PORT=port(first["SF_PORT"]))
    launch(previous, "install", env)
    old = apps / "dev.subfloor.next-local.desktop"
    pilot = apps / "dev.subfloor.next-trial.desktop"
    regular = apps / "dev.subfloor.next.local.desktop"
    trial = apps / "dev.subfloor.next.trial.desktop"
    # 0.1 and 0.2 installed only an entry with the older ID. Later releases use
    # the regular one, so give those the entry an early install left behind.
    if not old.exists():
        regular.rename(old)
    # This is the original
    # pilot's separate trial entry, pointing at a different installation.
    original = f"""[Desktop Entry]
Type=Application
Name=Subfloor Next Trial
Comment=Open the separate local trial workspace
Exec=env SF_TRIAL_PORT={env["SF_TRIAL_PORT"]} "XDG_STATE_HOME={state}" "{previous}/scripts/subfloor" trial desktop
Icon={previous}/desktop/icons/128x128.png
Terminal=false
Categories=Development;
StartupNotify=true
"""
    pilot.write_text(original)
    trial.write_text(original + "# Keep existing Subfloor pins without a second Applications entry.\nNoDisplay=true\n")
    custom = apps / "custom-trial.desktop"
    custom.write_text(original.replace("Exec=env", "Exec=nice env"))
    assert f'Exec="{previous}/scripts/subfloor" desktop' in old.read_text()
    # One install, one client: the trial entries of older builds go; a customized one stays.
    launch(candidate, "trial install", env, "trial [start|desktop|link|status|stop]")
    assert pilot.exists() and trial.exists()
    for _ in range(2):
        launch(candidate, "install", env)
        entry = regular.read_text()
        assert f'"{candidate}/scripts/subfloor"' in entry and "NoDisplay" not in entry
        assert old.read_text().startswith(entry) and old.read_text().endswith("NoDisplay=true\n")
    assert set(apps.glob("*.desktop")) == {regular, old, custom}
    assert not (state / "subfloor-next-trial").exists()

    # Either ID can be customized. Reject both before replacing any file.
    regular.rename(data / "pin")
    regular.symlink_to(data / "pin")
    before = {path: path.read_bytes() for path in apps.iterdir()}
    launch(candidate, "install", env, "customized or linked")
    assert regular.is_symlink() and {path: path.read_bytes() for path in apps.iterdir()} == before
    old.write_text(old.read_text() + "Hidden=false\n")
    regular.unlink()
    (data / "pin").rename(regular)
    before = {path: path.read_bytes() for path in apps.iterdir()}
    launch(candidate, "install", env, "customized or linked")
    assert {path: path.read_bytes() for path in apps.iterdir()} == before
    print("✓ Updated the menu entry, kept old pins hidden, removed older trial entries and preserved "
          "customized launchers.")


def trial(candidate, home, first, old_pid, opener):
    base = home / ".local/state"
    state = base / "subfloor-next-trial"
    pidfile = state / "subfloord.pid"
    database = state / "postgres/postmaster.pid"
    marker = state / ".subfloor-trial"
    number = port(first["SF_PORT"])
    url = f"http://127.0.0.1:{number}"
    ordinary = f"http://127.0.0.1:{first['SF_PORT']}"
    inherited = dict(SF_WEB=str(home / "missing-web"), SF_DATABASE_URL="postgresql:///missing",
                     SF_TAILNET_HOST="invalid", SF_OWNER="invalid", SUBFLOOR_URL=ordinary,
                     SF_ALLOW_HARNESS_UPDATES="codex", SF_STARTUP_HARNESS_UPDATES="codex",
                     SF_NTFY_CONFIG=str(home / "ntfy"), SF_GITHUB_EVENTS_CONFIG=str(home / "events"),
                     PGHOST=str(Path(first["SF_STATE"]) / "pg"), PGOPTIONS="--invalid")
    env = dict(first, **inherited, SF_TRIAL_PORT=number)
    keep = dict(first, SF_STATE=str(state), SF_PORT=number)
    server = home / ".config/dev.subfloor.desktop/server"
    launcher = home / ".local/share/applications/dev.subfloor.next.local.desktop"
    trial_entry = launcher.with_name("dev.subfloor.next.trial.desktop")
    server.parent.mkdir(parents=True)
    server.write_text(ordinary)
    original_entry = launcher.read_text()
    assert f'Exec="{candidate}/scripts/subfloor" desktop' in original_entry

    def check_desktop(directory):
        assert (home / "client").read_text().strip() == url + "/"
        assert (home / "client-flags").read_text().strip() == "--trial"
        client = environment(home / "client-env")
        assert client["SF_STATE"] == str(directory) and client["SF_PORT"] == number
        assert not {"SF_DATABASE_URL", "SF_PG_SOCKET", "PGHOST", "SF_TRIAL_PORT"}.intersection(client)
        for key in ("config", "cache", "data"):
            path = directory / "desktop" / key
            assert client[f"XDG_{key.upper()}_HOME"] == str(path) and path.is_dir()
        assert launcher.read_text() == original_entry and server.read_text() == ordinary

    def api(endpoint, body=None, host=url, folder=None):
        data = json.dumps(body).encode() if body is not None else None
        headers = {"Content-Type": "application/json"} | owner(
            folder or (first["SF_STATE"] if host == ordinary else state))
        req = urllib.request.Request(host + "/api/" + endpoint, data, headers)
        with opener.open(req, timeout=5) as response:
            return json.load(response)

    for bad in ("", "1023", "65536", "00123", "1234/path", "1+2000"):
        launch(candidate, "trial", dict(env, SF_TRIAL_PORT=bad), "numeric SF_TRIAL_PORT")
    for action in ("serve", "db", "install", "start extra", "desktop extra"):
        launch(candidate, "trial " + action, env, "trial [start|desktop|link|status|stop]")
    launch(candidate, "trial cli", env, "trial cli COMMAND")
    launch(candidate, "trial cli projects", env, "No trial")
    launch(candidate, "trial cli job list", env, "No trial")
    launch(candidate, "trial status", env, "No trial")
    launch(candidate, "trial", dict(env, XDG_STATE_HOME=first["SF_STATE"]), "overlaps")
    launch(candidate, "trial", dict(env, SF_STATE=str(state)), "overlaps")
    assert not state.exists()
    base.mkdir(parents=True)
    state.symlink_to(first["SF_STATE"])
    launch(candidate, "trial", env, "overlaps")
    launch(candidate, "trial cli projects", env, "overlaps")
    state.unlink()
    launch(candidate, "trial", dict(env, SF_PORT=number), "different from the ordinary")
    with socket.socket() as foreign:
        foreign.bind(("127.0.0.1", int(number)))
        foreign.listen()
        launch(candidate, "trial", env, "already uses port")
        launch(candidate, "trial desktop", env, "already uses port")
        launch(candidate, "trial status", env, "not running")
        launch(candidate, "trial cli projects", env, "not running")
        assert not trial_entry.exists() and not (home / "client").exists()
        assert not list(state.iterdir())
        no_connection(foreign)

    try:
        with ThreadPoolExecutor(4) as pool:
            results = list(pool.map(lambda _: launch(candidate, "trial", env), range(4)))
        for result in results:
            assert all(text in result.stdout for text in
                       [url, str(state), "provider accounts", f"SF_TRIAL_PORT={number}", "trial stop"])
        pid = pidfile.read_text()
        assert Path("/proc", pid.strip(), "exe").samefile(candidate / "bin/subfloord")
        settings = environment(Path("/proc", pid.strip(), "environ"))
        assert "SF_TRIAL_PORT" not in settings
        assert settings["SF_DATABASE_URL"] == "postgresql:///postgres"
        assert settings["SF_STATE"] == str(state) and settings["PGHOST"] == str(state / "pg")
        assert settings["SF_CODEX"] == settings["SF_CLAUDE"] == "/bin/false"
        assert set(inherited).intersection(settings) == {"SF_DATABASE_URL", "SF_WEB", "PGHOST"}
        web = Path(settings["SF_WEB"])
        assert web.parent == candidate / "web/dist"
        with opener.open(urllib.request.Request(url, headers=owner(state)), timeout=2) as page:
            assert page.read() == (web / "index.html").read_bytes()
        for path in (state, state / "pg", database.parent):
            assert path.stat().st_mode & 0o777 == 0o700
        postgres = database.read_text().splitlines()
        assert postgres[1] == str(database.parent) and postgres[4] == str(state / "pg")
        assert json.loads(launch(candidate, "trial status --json", env).stdout)["running"] == 0
        # Relative paths resolve from the caller. Inherited SF_PORT points at
        # a second disposable server, which must stay completely empty.
        project = json.loads(subprocess.check_output(
            [candidate / "scripts/subfloor", "trial", "cli", "add", "pilot project", "--create"],
            cwd=home, env=env, timeout=15))["id"]
        assert (home / "pilot project").is_dir()
        assert json.loads(launch(candidate, "trial cli projects", env).stdout)[0]["id"] == project
        assert json.loads(launch(candidate, "trial cli questions --json", env).stdout) == []
        job = f"trial cli job list --project {project} --json"
        assert json.loads(launch(candidate, job, env).stdout)["jobs"] == []
        assert json.loads(launch(candidate, "cli projects", env).stdout) == []
        for flag in ("--port=", "--port "):
            launch(candidate, f"trial cli {flag}{first['SF_PORT']} add stray --create", env, "--port")
        assert not (candidate / "stray").exists()
        assert not api("state", host=ordinary)["projects"]
        assert server.read_text() == ordinary and launcher.read_text() == original_entry
        assert not (home / "client").exists() and not trial_entry.exists()
        print("✓ Four overlapping trial starts shared one private database and browser host. "
              "Trial CLI and jobs used only that server. The old server stayed empty.")
        launch(candidate, "trial desktop", env)
        check_desktop(state)
        config = state / "desktop/config"
        config.rmdir()
        config.symlink_to(home / ".config")
        try:
            launch(candidate, "trial desktop", env, "Unexpected link")
            launch(candidate, job, env, "Unexpected link")
        finally:
            config.unlink()
            config.mkdir(mode=0o700)
        launch(candidate, "trial stop", env)
        assert not pidfile.exists() and not database.exists()
        assert set(launcher.parent.glob("*.desktop")) == {launcher}
        assert launcher.read_text() == original_entry and not api("state", host=ordinary)["projects"]
        launch(candidate, "trial", env)
        pid = pidfile.read_text()
        assert api("state")["projects"][0]["id"] == project

        for action in ("trial", "trial desktop", "trial status", "trial stop", job, "trial cli status"):
            launch(candidate, action, dict(env, SF_TRIAL_PORT=first["SF_PORT"]), "same SF_TRIAL_PORT")
        launch(candidate, "trial cli projects", dict(env, SF_PORT=number), "different from the ordinary")
        launch(candidate, "start", keep, "Stop the trial first")
        try:
            pidfile.write_text(old_pid)
            launch(candidate, "trial stop", env, "SF_STATE and SF_PORT")
            launch(candidate, job, env, "SF_STATE and SF_PORT")
            pidfile.write_text("99999999")
            launch(candidate, "trial cli projects", env, "not running")
            pidfile.unlink()
            launch(candidate, "trial stop", env, "Missing trial PID")
            launch(candidate, "trial cli projects", env, "not running")
        finally:
            pidfile.write_text(pid)
        binary = candidate / "bin/subfloord"
        previous = binary.rename(candidate / "bin/original")
        try:
            shutil.copy2(previous, binary)
            launch(candidate, "trial cli projects", env, "Another trial build")
        finally:
            previous.replace(binary)
        try:
            marker.unlink()
            launch(candidate, "trial cli projects", env, "already contains other data")
        finally:
            marker.write_text(number + "\n")
        assert api("state")["projects"][0]["id"] == project
        stop_during_input(candidate, env)
        assert not pidfile.exists() and not database.exists()
        launch(candidate, "trial cli projects", env, "not running")
        launch(candidate, job, env, "not running")
        assert not pidfile.exists() and not database.exists() and marker.read_text().strip() == number
        try:
            shutil.copyfile(Path(first["SF_STATE"]) / "postgres/postmaster.pid", database)
            launch(candidate, "trial stop", env, "PostgreSQL PID")
        finally:
            database.unlink(missing_ok=True)
        launch(candidate, "trial start", env)
        assert api("state")["projects"][0]["id"] == project
        assert json.loads(launch(candidate, job, env).stdout)["jobs"] == []
        launch(candidate, "trial stop", env)
        print("✓ Wrong ports, missing or foreign daemon PIDs and a foreign PostgreSQL PID were refused. "
              "The trial project survived restart.")

        for action, settings in (("trial", env), ("start", keep)):
            launch(candidate, action, dict(settings, SF_TIMEOUT="invalid"), "invalid")
            assert marker.is_file() and not pidfile.exists() and not database.exists()
        try:
            marker.write_text("invalid")
            launch(candidate, "trial", env, "Invalid trial port")
        finally:
            marker.write_text(number + "\n")
        launch(candidate, "status", keep, "Stop the trial first")
        launch(candidate, "start", dict(keep, SF_DATABASE_URL="postgresql:///missing"), "unset SF_DATABASE_URL")
        launch(candidate, "start", keep)
        assert not marker.exists() and api("state")["projects"][0]["id"] == project
        launch(candidate, "trial stop", env, "already contains other data")
        launch(candidate, "trial cli projects", env, "already contains other data")
        assert json.loads(launch(candidate, "status --json", keep).stdout)["running"] == 0
        launch(candidate, "stop", keep)
        launch(candidate, "trial", env, "already contains other data")
        launch(candidate, "trial desktop", env, "already contains other data")
        assert "Subfloor Next Trial" in (home / "notice").read_text()
        assert not api("state", host=ordinary)["projects"]
        print("✓ Failed starts cleaned up. Only a healthy ordinary start kept the trial project "
              "in place and retired the trial.")
        fresh = dict(PATH=first["PATH"], HOME=str(home), XDG_STATE_HOME=str(home / "new trial"),
                     SF_TRIAL_PORT=number, SF_CODEX="/bin/false", SF_CLAUDE="/bin/false")
        try:
            fresh_state = home / "new trial/subfloor-next-trial"
            launch(candidate, "trial install", fresh, "trial [start|desktop|link|status|stop]")
            assert not fresh_state.exists() and not trial_entry.exists()
            # The scratch trial's client has its own profile; the menu entry stays the regular one.
            args = ["env", f"SF_TRIAL_PORT={number}", f"XDG_STATE_HOME={home / 'new trial'}",
                    str(candidate / "scripts/subfloor"), "trial", "desktop"]
            subprocess.run(args, cwd=home, env=dict(env, SF_TRIAL_PORT=first["SF_PORT"]),
                           capture_output=True, check=True, timeout=45)
            check_desktop(fresh_state)
            host = environment(Path("/proc", (fresh_state / "subfloord.pid").read_text().strip(), "environ"))
            assert not {"XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_CACHE_HOME", "SF_TRIAL_PORT"}.intersection(host)
            result = launch(candidate, "trial", fresh)
            assert str(fresh_state) in result.stdout
            assert "XDG_STATE_HOME=" in result.stdout and not api("state", folder=fresh_state)["projects"]
            assert not (base / "subfloor-next").exists()
            print("✓ trial install is gone. The scratch trial's desktop started its host with the given port "
                  "and state path, and isolated only the client profile.")
        finally:
            launch(candidate, "trial stop", fresh)
    finally:
        if marker.exists():
            launch(candidate, "trial stop", env)
        else:
            launch(candidate, "stop", keep)
        assert server.read_text() == ordinary and launcher.read_text() == original_entry
        server.unlink()


def check(previous, candidate, home):
    # No real desktop or notification bus. Record the launcher's handoffs.
    fixture(home / "notify-send", 'echo "$@" > "$HOME/notice"')
    fixture(candidate / "bin/subfloor-desktop", '''echo "$SUBFLOOR_URL" > "$HOME/client"
echo "$@" > "$HOME/client-flags"
env -0 > "$HOME/client-env"''')
    state = home / "state one"
    other = home / "state two"
    first = dict(PATH=str(home) + os.pathsep + os.environ["PATH"], HOME=str(home),
                 SF_PORT=port(), SF_STATE=str(state), SF_CODEX="/bin/false", SF_CLAUDE="/bin/false",
                 SF_SCRATCH_SERVER="1")
    second = dict(first, SF_PORT=port(first["SF_PORT"]), SF_STATE=str(other))
    pidfile = state / "subfloord.pid"
    database = state / "postgres/postmaster.pid"
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    upgrade_entries(previous, candidate, home, first)

    def verify(tree, env, pid):
        assert Path(env["SF_STATE"], "subfloord.pid").read_text() == pid
        assert Path("/proc", pid.strip(), "exe").samefile(tree / "bin/subfloord")
        url = f"http://127.0.0.1:{env['SF_PORT']}/api/status"
        with opener.open(urllib.request.Request(url, headers=owner(env["SF_STATE"])), timeout=2) as res:
            assert json.load(res)["running"] == 0

    with socket.socket() as foreign:
        foreign.bind(("127.0.0.1", int(first["SF_PORT"])))
        foreign.listen()
        pidfile.write_text("99999999")
        launch(candidate, "install", first, "already uses port")
        no_connection(foreign)
    launch(candidate, "install", first)
    assert not pidfile.exists()
    launch(previous, "start", first)
    try:
        old = pidfile.read_text()
        original = database.read_bytes()
        for action in ("start", "desktop", "stop"):
            result = launch(candidate, action, first, "original installation")
            assert "scripts/subfloor stop" in result.stderr and "Back up" in result.stderr
            verify(previous, first, old)
            assert database.read_bytes() == original
        assert "Back up" in (home / "notice").read_text()
        assert not (home / "client").exists()
        # Launcher validation must precede any shutdown.
        entry = home / ".local/share/applications/dev.subfloor.next.local.desktop"
        generated = entry.read_text()
        custom = generated + "NoDisplay=true\n"
        entry.write_text(custom)
        launch(candidate, "install", first, "customized or linked")
        assert entry.read_text() == custom
        verify(previous, first, old)
        entry.write_text(generated)
        with socket.socket() as foreign:
            foreign.bind(("127.0.0.1", 0))
            foreign.listen()
            url = f"postgresql://127.0.0.1:{foreign.getsockname()[1]}/foreign"
            launch(candidate, "install", dict(first, SF_DATABASE_URL=url), "SF_DATABASE_URL")
            no_connection(foreign)
        verify(previous, first, old)
        trial(candidate, home, first, old, opener)

        # A named client must block shutdown. Then look like a host
        # connection, but hold a lock that prevents checking the queue.
        menu = entry.stat()
        command = ["psql", "-XAtqw", "-h", str(state / "pg"), "-d", "postgres", "-v", "ON_ERROR_STOP=1"]
        with subprocess.Popen(command, env=first, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              text=True) as client:
            for setup, reason in (
                ("SET application_name='fixture'", "Other clients are using PostgreSQL"),
                ("SET application_name=''; BEGIN; LOCK TABLE runs IN ROW EXCLUSIVE MODE", "database locks"),
            ):
                client.stdin.write(setup + "; SELECT 'ready';\n")
                client.stdin.flush()
                assert select.select([client.stdout], [], [], 5)[0] and client.stdout.readline() == "ready\n"
                launch(candidate, "install", first, reason, timeout=6)
                verify(previous, first, old)
                assert database.read_bytes() == original
                assert entry.stat().st_ino == menu.st_ino and entry.read_text() == generated
            client.communicate("ROLLBACK;\n", timeout=5)
            assert client.returncode == 0
        install_running(candidate, first, state)
        print("✓ Install refused a separate database client and a locked queue, then succeeded on retry.")
    finally:
        if pidfile.exists() or database.exists():
            launch(previous, "stop", first)
        reap()
    print("✓ Only install stopped the previous host and database. The scratch trial left both running.")
    replaced_checkout(previous, candidate, first)

    try:
        # A stale PID from a dead process should not block an intentional upgrade.
        pidfile.write_text(old)
        launch(candidate, "start", first)
        current = pidfile.read_text()
        launch(candidate, "start", first)
        launch(candidate, "desktop", dict(first, SF_TRIAL_PORT=second["SF_PORT"]))
        assert not (home / "client-flags").read_text().strip()
        assert (home / "client").read_text().strip() == f"http://127.0.0.1:{first['SF_PORT']}/"
        assert json.loads(launch(candidate, "status --json", first).stdout)["running"] == 0
        verify(candidate, first, current)

        # A port conflict must fail before even initializing a second database.
        launch(candidate, "start", dict(second, SF_PORT=first["SF_PORT"]), "already uses port")
        assert not (other / "postgres").exists()
        with ThreadPoolExecutor(4) as pool:
            list(pool.map(lambda _: launch(candidate, "start", second), range(4)))
        peer = (other / "subfloord.pid").read_text()
        verify(candidate, second, peer)
        print("✓ Repeated launches and four simultaneous first starts reused one daemon per state.")

        # Same binary, two servers. Test both a wrong port and a stale PID
        # pointing to the daemon that actually answers on that port.
        try:
            for recorded in (current, peer):
                pidfile.write_text(recorded)
                for action in ("start", "desktop", "status", "stop", "install"):
                    launch(candidate, action, dict(first, SF_PORT=second["SF_PORT"]), "SF_STATE and SF_PORT")
            pidfile.write_text("invalid")
            launch(candidate, "stop", first, "Invalid subfloord.pid")
            launch(candidate, "install", first, "Invalid subfloord.pid")
        finally:
            pidfile.write_text(current)
        verify(candidate, first, current)
        verify(candidate, second, peer)
        install_running(candidate, second, other)
        verify(candidate, first, current)
    finally:
        launch(candidate, "stop", second)
        launch(candidate, "stop", first)
        reap()
    assert not pidfile.exists() and not database.exists()
    print("✓ Wrong port and stale live PID refused. Each server stopped independently.")


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    # PR_SET_CHILD_SUBREAPER also handles minimal containers with no reaping init.
    if ctypes.CDLL(None).prctl(36, 1, 0, 0, 0):
        sys.exit("Could not register the test as a child subreaper")
    with trial_folder("sf-launch-") as directory:
        home = Path(directory)
        check(unpack(sys.argv[1], home / "previous"), candidate_tree(home / "candidate build"), home)
