"""scripts/setup detection and package plans on fake systems.

Each case copies the setup script into a temporary tree and runs it with a
PATH of stub commands and a fake os-release. No root, network or packages.
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
BASE = ["bash", "env", "sed", "awk", "sort", "head", "cut", "grep", "sha256sum", "cat",
        "mkdir", "dirname", "nproc", "uname", "rm", "date", "wc", "tail", "xargs", "stat", "id", "touch", "sleep"]
HEADLESS = "No display found: setting up the browser host only (--desktop to change)."
ARCH_RUST = "Version         : 1:1.100.1-2"


def stub(path, body):
    path.write_text("#!/bin/bash\n" + body + "\n")
    path.chmod(0o755)


def tools(**over):
    """A box with everything the source build needs. None removes a tool."""
    found = {
        "git": "exit 0", "curl": "exit 0", "python3": "exit 0", "cc": "exit 0",
        "pkg-config": "[[ $1 != --exists ]]", "node": "echo 22.24.0", "npm": "exit 0",
        "rustc": "echo 'rustc 1.100.1 (20ddd0171 2026-11-25)'", "cargo": "exit 0",
        "initdb": "exit 0", "pg_ctl": "exit 0", "pg_isready": "exit 0", "psql": "exit 0",
    }
    found.update(over)
    return {name: body for name, body in found.items() if body is not None}


def run(*args, os_release="ID=arch", commands=None, display=False, release=False, bwrap="exit 0", prepare=None,
        files=(), repeat=1):
    with tempfile.TemporaryDirectory(prefix="subfloor-setup-") as tmp:
        tmp = Path(tmp)
        tree, bin_dir, root, home = tmp / "tree", tmp / "bin", tmp / "root", tmp / "home"
        for path in (tree / "scripts", tree / "desktop", bin_dir, root / "etc", root / "usr/bin", home):
            path.mkdir(parents=True)
        for name in ("scripts/setup", "scripts/env"):
            shutil.copy2(ROOT / name, tree / name)
        if release:
            (tree / "bin").mkdir()
            stub(tree / "bin/subfloord", "exit 0")
        else:
            for name in ("Cargo.toml", "desktop/Cargo.toml"):
                shutil.copy2(ROOT / name, tree / name)
        for name in BASE:
            os.symlink(shutil.which(name), bin_dir / name)
        for name, body in (commands if commands is not None else tools()).items():
            stub(bin_dir / name, body)
        (root / "etc/os-release").write_text(os_release + "\n")
        if bwrap is not None:
            stub(root / "usr/bin/bwrap", bwrap)
        env = {"PATH": str(bin_dir), "HOME": str(home), "SF_SETUP_ROOT": str(root), "LC_ALL": "C"}
        if display:
            env["WAYLAND_DISPLAY"] = "wayland-0"
        if prepare:
            prepare(tree, home)
        for _ in range(repeat):
            result = subprocess.run(["bash", "scripts/setup", *args], cwd=tree, env=env, text=True,
                                    stdin=subprocess.DEVNULL, capture_output=True, timeout=20)
        sudo = (tmp / "sudo.log").read_text() if (tmp / "sudo.log").exists() else ""
        seen = {name: (tree / name).read_text().splitlines() if (tree / name).exists() else [] for name in files}
        return result.returncode, (result.stdout + result.stderr).splitlines(), sudo, seen


# scripts/subfloor stand-in. State lives in .local: up (answers status), foreign (stop refuses),
# hung (a recorded daemon that does not answer status). Every call is recorded.
SERVICE = r'''d=$(dirname "$0")/..; mkdir -p "$d/.local"
echo "$1" >> "$d/.local/calls"
case $1 in
  status) [[ -e $d/.local/up && ! -e $d/.local/hung ]] || exit 1
          echo "Subfloor is running at http://127.0.0.1:39170: 1 running, 0 need action." ;;
  stop) if [[ -e $d/.local/foreign ]]; then echo "Daemon PID 1 does not match SF_STATE and SF_PORT." >&2; exit 1; fi
        [[ -e $d/.local/stubborn ]] || rm -f "$d/.local/up" ;;
  start) touch "$d/.local/up"
         # Another app holds 39170: the first start stores the port it took instead.
         if [[ -e $d/.local/taken ]]; then echo 39172 > "$SF_STATE/port"; fi ;;
esac
exit 0'''
BUILD = r'''d=$(dirname "$0")/..
echo "$*" >> "$d/built"
if [[ -e $d/.local/failbuild ]]; then echo "error: boom"; exit 1; fi'''


def builds(commands):
    """Stage progress, adopting a hand-built checkout, replacing a running build and the first-access hint."""
    real = {"git": "exec /usr/bin/git \"$@\"", "python3": "exec /usr/bin/python3 \"$@\""}
    commands = {**commands, **real}
    # Without Tailscale: the local address and one line about Tailscale, never a tunnel.
    local_only = ["Subfloor is running at http://127.0.0.1:39170 on this machine only.",
              "To open it from your other devices, connect this machine to Tailscale and run setup again."]
    tail = ["Provider CLIs missing: Codex, Claude Code, OpenCode",
            "Next: install Codex or Claude Code, then ask the DevOps or admin chat in the app to walk you through setup."]
    built = ["Building (log: .local/setup.log)", "  Web app… 0m 00s", "  Host… 0m 00s", "Built in 0m 00s."]
    calls = [".local/calls"]

    def checkout(age, serve=None, flags=(), pid=False):
        def prepare(tree, home):
            stub(tree / "scripts/subfloor", SERVICE)
            stub(tree / "scripts/build", BUILD)
            git = ["git", "-C", str(tree), "-c", "user.name=T", "-c", "user.email=t@example.test"]
            subprocess.run([*git, "init", "-q"], check=True)
            (tree / ".gitignore").write_text(".local/\ntarget/\nweb/dist/\nbuilt\n")
            subprocess.run([*git, "add", "."], check=True)
            subprocess.run([*git, "commit", "-qm", "fixture"], check=True)
            for name in ("target/debug/subfloord", "web/dist/0.3.3/index.html"):
                out = tree / name
                out.parent.mkdir(parents=True, exist_ok=True)
                stub(out, "exit 0")
                stamp = out.stat().st_mtime + age
                os.utime(out, (stamp, stamp))
            (tree / ".local").mkdir(exist_ok=True)
            for flag in flags:
                (tree / ".local" / flag).touch()
            state = home / ".local/state/subfloor-next"
            state.mkdir(parents=True, mode=0o700)
            if serve:
                (state / "serve.json").write_text(serve)
            if pid:
                (state / "subfloord.pid").write_text(f"{os.getpid()}\n")
        return prepare

    def seen(result):
        """Everything but the status polls."""
        return [c for c in result[3][".local/calls"] if c != "status"]

    def go(*args, age=100, repeat=1, **options):
        return run("--yes", *args, commands=commands, prepare=checkout(age, **options), files=calls, repeat=repeat)

    # Item 5: a hand-built checkout is adopted and started; the line says so once.
    expect(go(), 0, [HEADLESS, "Using the existing build.", *local_only, *tail])
    # A second run changes nothing and says so once, with no build and no restart.
    twice = go(age=-100, repeat=2)
    expect(twice, 0, [HEADLESS, "Already set up. Nothing changed.", *local_only, *tail])
    assert seen(twice) == ["start"], twice
    adopted = go(flags=("up",))
    expect(adopted, 0, [HEADLESS, "Already set up. Nothing changed.", *local_only, *tail])
    assert seen(adopted) == [], adopted
    expect(go(age=-100), 0, [HEADLESS, *built, *local_only, *tail])

    # Item 2: a running older build is stopped, rebuilt and started again after asking.
    swap = go(age=-100, flags=("up",))
    expect(swap, 0, [
        HEADLESS, "Subfloor is running at http://127.0.0.1:39170: 1 running, 0 need action.",
        "That is an older build. Replacing it interrupts running work.", "Stopped it.", *built, *local_only, *tail])
    assert seen(swap) == ["stop", "start"], swap
    # Without --yes and without a terminal it asks nothing, stops nothing and changes nothing.
    ask = run(commands=commands, prepare=checkout(-100, flags=("up",)), files=calls)
    expect(ask, 1, [HEADLESS, "Subfloor is running at http://127.0.0.1:39170: 1 running, 0 need action.",
                    "That is an older build. Replacing it interrupts running work.",
                    "No terminal to confirm. Run again with --yes, or stop it when idle (./scripts/subfloor stop)."])
    assert seen(ask) == [], ask
    # A service that scripts/subfloor will not identify as this checkout's own is never touched,
    # even one that is recorded but does not answer.
    for flags, pid in ((("up", "foreign"), False), (("hung", "foreign"), True)):
        other = go(age=-100, flags=flags, pid=pid)
        assert other[0] == 1 and other[1][-1].startswith("Not stopped, nothing touched: Daemon PID 1 does not match"), other
        assert seen(other) == ["stop"] and "Building (log: .local/setup.log)" not in other[1], other
    # Something that keeps answering after stop is not ours either.
    stuck = go(age=-100, flags=("up", "stubborn"))
    assert stuck[0] == 1 and stuck[1][-1] == ("Something still answers on port 39170 and is not this "
                                              "checkout's service. Setup did not touch it."), stuck
    # A failed build brings the previous build back.
    broken = go(age=-100, flags=("up", "failbuild"))
    expect(broken, 1, [
        HEADLESS, "Subfloor is running at http://127.0.0.1:39170: 1 running, 0 need action.",
        "That is an older build. Replacing it interrupts running work.", "Stopped it.",
        "Building (log: .local/setup.log)", "  Web app… ",
        "Started the previous build again.",
        "Build failed: error: boom. See .local/setup.log, fix it, then run setup again."])
    assert seen(broken) == ["stop", "start"], broken
    # Nothing was running: a failed build starts nothing.
    idle = go(age=-100, flags=("failbuild",))
    assert idle[0] == 1 and seen(idle) == [], idle

    # Item 1: the first-access line follows what the box has.
    def tailscale(**me):
        info = {"BackendState": "Running", "Self": {"DNSName": "box.tail0000.ts.net.", "UserID": 1, **me}}
        return {**commands, "tailscale": f"echo '{json.dumps(info)}'"}
    user = tailscale()
    pair = ["Subfloor is running on this server only.", "To open it from your tailnet, run:",
            "  ./scripts/subfloor cli tailnet"]
    expect(run("--yes", commands=user, prepare=checkout(100), files=calls), 0,
           [HEADLESS, "Using the existing build.", *pair, *tail])
    paired = '{"owner": "owner@example.test", "host": "box.tail0000.ts.net"}'
    expect(run("--yes", commands=user, prepare=checkout(100, paired)), 0, [
        HEADLESS, "Using the existing build.", "Subfloor is running. From your tailnet: https://box.tail0000.ts.net",
        *tail])
    tagged = tailscale(Tags=["tag:server"])
    expect(run("--yes", commands=tagged, prepare=checkout(100)), 0, [
        HEADLESS, "Using the existing build.", "Subfloor is running on this server only.",
        "This device is tagged. To open it from your tailnet, run with your Tailscale login:",
        "  ./scripts/subfloor cli tailnet --owner YOUR_LOGIN", *tail])
    # A tag:sf-server machine needs no login: the plain command offers operator-tag access.
    server = tailscale(Tags=["tag:sf-operator", "tag:sf-server"])
    expect(run("--yes", commands=server, prepare=checkout(100)), 0, [
        HEADLESS, "Using the existing build.", *pair, *tail])
    operators = '{"owner": "local", "host": "box.tail0000.ts.net", "operators": true}'
    expect(run("--yes", commands=server, prepare=checkout(100, operators)), 0, [
        HEADLESS, "Using the existing build.", "Subfloor is running. From your tailnet: https://box.tail0000.ts.net",
        *tail])
    # A tagged server paired from the terminal keeps its pairing in serve.json.
    expect(run("--yes", commands=tagged, prepare=checkout(100, paired)), 0, [
        HEADLESS, "Using the existing build.", "Subfloor is running. From your tailnet: https://box.tail0000.ts.net",
        *tail])
    # Paired beside another app on 443: the stored port is part of the address.
    beside = '{"owner": "owner@example.test", "host": "box.tail0000.ts.net", "port": 8444}'
    expect(run("--yes", commands=tagged, prepare=checkout(100, beside)), 0, [
        HEADLESS, "Using the existing build.", "Subfloor is running. From your tailnet: https://box.tail0000.ts.net:8444",
        *tail])
    # Tailscale that is installed but signed out is the same as none.
    out = {**commands, "tailscale": "echo '{\"BackendState\": \"NeedsLogin\"}'"}
    expect(run("--yes", commands=out, prepare=checkout(100)), 0, [HEADLESS, "Using the existing build.", *local_only, *tail])
    moved = [line.replace("39170", "39172") for line in local_only]
    expect(run("--yes", commands=out, prepare=checkout(100, flags=("taken",))), 0,
           [HEADLESS, "Using the existing build.", *moved, *tail])
    # A desktop session just gets the local address.
    expect(run("--yes", "--host-only", display=True, commands=user, prepare=checkout(100)), 0, [
        "Using the existing build.", "Subfloor is running at http://127.0.0.1:39170", *tail])

    # Item 3: only OpenCode installed points to the Vault, not to installing another CLI.
    open_only = {**commands, "opencode": "exit 0"}
    expect(run("--yes", commands=open_only, prepare=checkout(100)), 0, [
        HEADLESS, "Using the existing build.", *local_only, "Provider CLIs found: OpenCode",
        "Provider CLIs missing: Codex, Claude Code",
        "Next: open the app, add a provider key in Global settings → Vault, then ask the DevOps or admin chat to walk you through setup."])
    codex = {**commands, "codex": "exit 0", "opencode": "exit 0"}
    expect(run("--yes", commands=codex, prepare=checkout(100)), 0, [
        HEADLESS, "Using the existing build.", *local_only, "Provider CLIs found: Codex, OpenCode",
        "Provider CLIs missing: Claude Code",
        "Next: open the app and ask the DevOps or admin chat to walk you through setup."])


def web_build():
    """Item 4: scripts/build installs web packages only when package-lock.json changed."""
    with tempfile.TemporaryDirectory(prefix="subfloor-build-") as tmp:
        tmp = Path(tmp)
        tree, bin_dir = tmp / "tree", tmp / "bin"
        for path in (tree / "scripts", tree / "web", bin_dir):
            path.mkdir(parents=True)
        for name in ("scripts/build", "scripts/env"):
            shutil.copy2(ROOT / name, tree / name)
        (tree / "scripts/feature-guide.mjs").write_text("")
        (tree / "web/package-lock.json").write_text("{}")
        for name in BASE:
            os.symlink(shutil.which(name), bin_dir / name)
        stub(bin_dir / "node", f'echo "node $*" >> {tmp}/calls')
        stub(bin_dir / "npm", f'echo "npm $*" >> {tmp}/calls\n[[ $3 != ci ]] || mkdir -p web/node_modules')
        env = {"PATH": str(bin_dir), "HOME": str(tmp), "LC_ALL": "C", "SF_STATE": str(tmp / "state")}

        def build():
            subprocess.run(["bash", "scripts/build", "--only=web"], cwd=tree, env=env, check=True,
                           stdout=subprocess.DEVNULL, timeout=20)
            calls = (tmp / "calls").read_text().splitlines()
            (tmp / "calls").unlink()
            return [c for c in calls if " ci " in c]
        assert build() == ["npm --prefix web ci --no-fund --no-audit"]
        assert build() == []
        (tree / "web/package-lock.json").write_text('{"changed":true}')
        assert build() == ["npm --prefix web ci --no-fund --no-audit"]
        shutil.rmtree(tree / "web/node_modules")
        assert build() == ["npm --prefix web ci --no-fund --no-audit"]


def expect(result, code, lines, sudo=""):
    assert result[0] == code and result[1] == lines and result[2] == sudo, result


def check():
    rust_pkg = {"pacman": f"[[ $1 == -Si && $2 == rust ]] && echo '{ARCH_RUST}'"}
    vm = tools(initdb=None, rustc=None, cargo=None, **rust_pkg)
    # The clean Arch VM: no PostgreSQL, no Rust, no display.
    expect(run("--dry-run", commands=vm), 0, [
        HEADLESS,
        "Missing: PostgreSQL server tools, Rust 1.91+",
        "Will run: sudo pacman -S --needed --noconfirm postgresql rust",
        "Dry run: nothing changed.",
    ])
    # Arch derivatives with a display build the tray client and need its libraries.
    expect(run("--dry-run", os_release="ID=cachyos\nID_LIKE=arch", display=True,
               commands={**vm, "pkg-config": "exit 1"}), 0, [
        "Missing: PostgreSQL server tools, Rust 1.92+, Desktop libraries (GTK, WebKitGTK, AppIndicator)",
        "Will run: sudo pacman -S --needed --noconfirm postgresql rust webkit2gtk-4.1 gtk3 libayatana-appindicator",
        "Dry run: nothing changed.",
    ])
    # Either AppIndicator flavour satisfies the tray; the flag skips the client.
    expect(run("--dry-run", display=True, commands=tools(**{"pkg-config": '[[ $2 != ayatana-* ]]'})), 0,
           ["Nothing to install."])
    expect(run("--dry-run", "--host-only", display=True, commands=tools(**{"pkg-config": "exit 1"})), 0,
           ["Nothing to install."])
    # An old distribution Rust or a system rustup means a per-checkout rustup install.
    debian = tools(git=None, node=None, npm=None, initdb=None, rustc=None, cargo=None,
                   **{"apt-get": "exit 0", "apt-cache": "echo '  Candidate: 1.85.0+dfsg1-1'"})
    expect(run("--dry-run", os_release="ID=debian", commands=debian), 0, [
        HEADLESS,
        "Missing: Git, PostgreSQL server tools, Node 22.13+ and npm, Rust 1.91+",
        "Will run: sudo apt-get update && sudo apt-get install -y git postgresql nodejs npm",
        "Will install Rust for this checkout with rustup (no sudo).",
        "Dry run: nothing changed.",
    ])
    ubuntu = {**debian, "apt-cache": "echo '  Candidate: 1.95.0+dfsg0ubuntu1-0ubuntu1'"}
    lines = run("--dry-run", os_release='ID=ubuntu\nID_LIKE="debian"', commands=ubuntu)[1]
    assert lines[2] == "Will run: sudo apt-get update && sudo apt-get install -y git postgresql nodejs npm rustc cargo", lines
    expect(run("--dry-run", commands=tools(rustc="echo 'rustc 1.80.0 (x)'", rustup="exit 0", **rust_pkg)), 0, [
        HEADLESS,
        "Missing: Rust 1.91+",
        "Will install Rust for this checkout with rustup (no sudo).",
        "Dry run: nothing changed.",
    ])
    expect(run("--dry-run", commands=tools(rustc=None, cargo=None, pacman="exit 1")), 0, [
        HEADLESS, "Missing: Rust 1.91+", "Will install Rust for this checkout with rustup (no sudo).",
        "Dry run: nothing changed.",
    ])
    # Versions below the minimum count as missing.
    old = tools(python3="exit 1", node="echo 22.12.0", **rust_pkg)
    expect(run("--dry-run", commands=old), 0, [
        HEADLESS,
        "Missing: Python 3.9+, Node 22.13+ and npm",
        "Will run: sudo pacman -S --needed --noconfirm python nodejs npm",
        "Dry run: nothing changed.",
    ])
    expect(run("--dry-run", os_release="ID=fedora", bwrap=None,
               commands=tools(initdb=None, cc=None, dnf="exit 0")), 0, [
        HEADLESS,
        "Missing: PostgreSQL server tools, Bubblewrap, C compiler and pkg-config",
        "Will run: sudo dnf install -y postgresql-server postgresql bubblewrap gcc pkgconf-pkg-config",
        "Dry run: nothing changed.",
    ])
    # Unknown distributions and a distribution without its package manager stop with the list.
    for release, commands in (("ID=gentoo", tools(initdb=None)), ("ID=arch", tools(initdb=None))):
        expect(run("--dry-run", os_release=release, commands=commands), 1, [
            HEADLESS, "Missing: PostgreSQL server tools",
            "Install these with your package manager, then run setup again.",
        ])
    # A release archive needs no build toolchain.
    expect(run("--dry-run", release=True, commands=tools(rustc=None, cargo=None, node=None, npm=None, cc=None)),
           0, [HEADLESS, "Nothing to install."])
    # Bubblewrap must be able to create the namespaces the host uses.
    expect(run("--dry-run", bwrap="exit 1"), 1, [
        HEADLESS, "Nothing to install.",
        "Bubblewrap can't create user namespaces. Enable unprivileged user namespaces, then run setup again.",
    ])
    # Without a terminal or --yes nothing is installed and nothing waits for input.
    record = 'echo "$*" >> "$(dirname "$(dirname "$0")")/sudo.log"'
    needs_pg = tools(initdb=None, sudo=record, **rust_pkg)
    expect(run(commands=needs_pg), 1, [
        HEADLESS, "Missing: PostgreSQL server tools",
        "Will run: sudo pacman -S --needed --noconfirm postgresql",
        "No terminal to confirm. Run again with --yes, or run the command above yourself.",
    ])
    # With --yes it runs exactly the shown command without a password prompt, then checks again.
    expect(run("--yes", commands=needs_pg), 1, [
        HEADLESS, "Missing: PostgreSQL server tools",
        "Will run: sudo pacman -S --needed --noconfirm postgresql",
        "Installing packages…",
        "Still missing: PostgreSQL server tools. Install it yourself, then run setup again.",
    ], sudo="-n pacman -S --needed --noconfirm postgresql\n")
    expect(run("--yes", commands=tools(initdb=None, **rust_pkg)), 1, [
        HEADLESS, "Missing: PostgreSQL server tools",
        "Will run: sudo pacman -S --needed --noconfirm postgresql",
        "sudo not found. Ask an administrator to run the command above, then run setup again.",
    ])
    # Mirrors drop old versions: a stale package database needs a full upgrade, not -Sy.
    stale = tools(initdb=None, sudo="echo \"error: failed retrieving file 'postgresql-18.1-1-x86_64.pkg.tar.zst' "
                  "from mirror : The requested URL returned error: 404\"; "
                  "echo 'error: failed to commit transaction (failed to retrieve some files)'; exit 1", **rust_pkg)
    expect(run("--yes", commands=stale), 1, [
        HEADLESS, "Missing: PostgreSQL server tools",
        "Will run: sudo pacman -S --needed --noconfirm postgresql",
        "Installing packages…",
        "The package database is out of date: run a full system upgrade (sudo pacman -Syu), then run setup again.",
    ])
    builds(tools(**rust_pkg))
    web_build()
    local_port()
    expect(run("--bogus"), 2, ["Usage: scripts/subfloor setup [--yes] [--host-only|--desktop] [--dry-run]"])
    print("✓ Setup finds missing tools, maps Arch, Debian and Fedora packages, confirms once and never hangs", flush=True)
    print("✓ Setup names a stale Arch package database, times each build stage, keeps a current hand build "
          "and says so once", flush=True)
    print("✓ Setup replaces a running older build after asking, never touches a service it cannot identify, "
          "restores it after a failed build and skips npm ci while the lockfile is unchanged", flush=True)
    print("✓ Setup prints the exact first-access step: local address, tailnet pairing, tagged device or a line about Tailscale, "
          "and a Vault step for OpenCode alone", flush=True)


# A stand-in daemon: a copy of Python whose sitecustomize answers /api/status on SF_PORT,
# so scripts/subfloor's own process and port checks hold. Never contacts the network.
DAEMON = r'''import http.server, json, os, sys
if sys.executable.endswith("/subfloord"):
    class Status(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            body = json.dumps({"running": 0, "action_needed": 0}).encode()
            self.send_response(200 if self.path == "/api/status" else 404)
            self.end_headers()
            self.wfile.write(body)
        def log_message(self, *args):
            pass
    http.server.HTTPServer(("127.0.0.1", int(os.environ["SF_PORT"])), Status).serve_forever()
'''


def local_port():
    """Default port free, default taken (another port is stored and kept), explicit SF_PORT wins.
    Runs in a private network namespace so no real local server is touched."""
    if subprocess.run(["unshare", "-rn", "true"], capture_output=True).returncode != 0:
        print("- Skipped the local port check: no unprivileged network namespace", flush=True)
        return
    with tempfile.TemporaryDirectory(prefix="subfloor-port-") as tmp:
        tmp = Path(tmp)
        tree, state, web, site = tmp / "tree", tmp / "state", tmp / "web", tmp / "site"
        for path in (tree / "scripts", tree / "bin", web, site):
            path.mkdir(parents=True)
        state.mkdir(mode=0o700)
        for name in ("scripts/subfloor", "scripts/env"):
            shutil.copy2(ROOT / name, tree / name)
        shutil.copy2(shutil.which("python3"), tree / "bin/subfloord")
        (site / "sitecustomize.py").write_text(DAEMON)
        (web / "index.html").write_text("<html></html>")
        script = r'''set -e
ip link set lo up
sf() { env "$@" scripts/subfloor "${cmd[@]}" 2>&1; }
cmd=(start); sf; cmd=(stop); sf; ls "$SF_STATE"
python3 -c 'import socket, time; s = socket.socket(); s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
s.bind(("127.0.0.1", 39170)); s.listen(); time.sleep(60)' &
holder=$!; sleep .3
cmd=(start); sf; cat "$SF_STATE/port"; cmd=(stop); sf
kill $holder; wait $holder 2>/dev/null || true
cmd=(start); sf; cmd=(status); sf; cmd=(stop); sf
cmd=(start); sf SF_PORT=39180; cmd=(stop); sf SF_PORT=39180; cat "$SF_STATE/port"'''
        env = {"PATH": os.environ["PATH"], "HOME": str(tmp), "SF_STATE": str(state), "SF_WEB": str(web),
               "SF_DATABASE_URL": "postgresql:///unused", "PYTHONHOME": "/usr", "PYTHONPATH": str(site),
               "LC_ALL": "C"}
        out = subprocess.run(["unshare", "-rn", "bash", "-c", script], cwd=tree, env=env, text=True,
                             capture_output=True, timeout=60)
        assert out.stdout.splitlines() == [
            "Subfloor is running at http://127.0.0.1:39170", "Stopped Subfloor.",
            "daemon.log",
            "Subfloor is running at http://127.0.0.1:39172", "39172", "Stopped Subfloor.",
            "Subfloor is running at http://127.0.0.1:39172",
            "Subfloor is running at http://127.0.0.1:39172: 0 running, 0 need action.", "Stopped Subfloor.",
            "Subfloor is running at http://127.0.0.1:39180", "Stopped Subfloor.", "39172",
        ], (out.stdout, out.stderr)
    print("✓ The local port is 39170 when free; otherwise a free one is stored once and kept, "
          "and SF_PORT still wins", flush=True)


if __name__ == "__main__":
    check()
