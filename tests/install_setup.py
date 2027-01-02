"""scripts/setup and scripts/uninstall on fake systems.

Each case copies the scripts into a temporary tree and runs them with a PATH
of stub commands and a fake os-release. No root, network or packages. `live`
runs setup's last step against a real server with the fake Tailscale and a
fake sudo (integration.py --setup).
"""
import json
import os
from pathlib import Path
import pwd
import re
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
BASE = ["bash", "env", "sed", "awk", "sort", "head", "cut", "grep", "sha256sum", "cat",
        "mkdir", "dirname", "nproc", "uname", "rm", "date", "wc", "tail", "xargs", "stat", "id", "touch", "sleep",
        "readlink", "realpath", "getconf"]
HEADLESS = "No desktop session found: setting up the browser host only."
LATER = "To add the desktop app later, run setup again with --desktop."
INSTALL_CLI = "Install Codex or Claude Code, then ask the DevOps or admin chat to walk you through setup."
ONCE_OPEN = "Once it's open, ask the DevOps or admin chat to walk you through setup."
ARCH_RUST = "Version         : 1:1.100.1-2"
USER = pwd.getpwuid(os.getuid()).pw_name
VERSION = next(line.split("=", 1)[1] for line in (ROOT / "scripts/env").read_text().splitlines()
               if line.startswith("SF_VERSION="))
SUDO_ONCE = "These need sudo once, now; tailnet pairing and updates then need none."
DRY = ["Will build the web app and host.", "Will start Subfloor.",
       "Will then pair this server with your tailnet (the questions of cli tailnet).", "Dry run: nothing changed."]
OPEN = "Open https://box.example.ts.net"
USAGE = ("Usage: scripts/subfloor setup [--yes] [--dry-run] [--host-only|--desktop] [--operators|--no-operators] "
         "[--owner LOGIN|--no-owner] [--port N] [--no-tailscale-operator] [--no-tailnet] [--no-autostart]")


def tailscale(state="Running", operator=True, serve=None, **me):
    """A Tailscale stub: status, debug prefs and Serve status."""
    info = {"BackendState": state, "Self": {"DNSName": "box.example.ts.net.", "UserID": 1, **me}}
    prefs = {"OperatorUser": USER if operator else ""}
    return f"""case "$1 $2" in
  "status --json") echo '{json.dumps(info)}' ;;
  "debug prefs") echo '{json.dumps(prefs)}' ;;
  "serve status") echo '{json.dumps(serve or {})}' ;;
  *) exit 1 ;;
esac"""


def stub(path, body):
    # Never write through a linked base tool.
    path.unlink(missing_ok=True)
    path.write_text("#!/bin/bash\n" + body + "\n")
    path.chmod(0o755)


def tools(**over):
    """A box with everything the source build needs. None removes a tool."""
    found = {
        "git": "exit 0", "curl": "exit 0", "python3": "exec /usr/bin/python3 \"$@\"", "cc": "exit 0",
        "pkg-config": "[[ $1 != --exists ]]", "node": "echo 22.24.0", "npm": "exit 0",
        "rustc": "echo 'rustc 1.100.1 (20ddd0171 2026-11-25)'", "cargo": "exit 0",
        "initdb": "exit 0", "pg_ctl": "exit 0", "pg_isready": "exit 0", "psql": "exit 0",
        "tailscale": tailscale(),
    }
    found.update(over)
    return {name: body for name, body in found.items() if body is not None}


def run(*args, os_release="ID=arch", commands=None, display=False, release=False, bwrap="exit 0", prepare=None,
        files=(), repeat=1, script="scripts/setup", extra_env=None, check=None, scratch=True, wrap=(), pdf=True):
    with tempfile.TemporaryDirectory(prefix="subfloor-setup-") as tmp:
        tmp = Path(tmp)
        tree, bin_dir, root, home = tmp / "tree", tmp / "bin", tmp / "root", tmp / "home"
        for path in (tree / "scripts", tree / "desktop", bin_dir, root / "etc", root / "usr/bin", home):
            path.mkdir(parents=True)
        for name in ("scripts/setup", "scripts/env", "scripts/uninstall", "scripts/one-install", "scripts/at-boot"):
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
        if pdf:
            stub(root / "usr/bin/pdftotext", "exit 0")
        env = {"PATH": str(bin_dir), "HOME": str(home), "SF_SETUP_ROOT": str(root), "LC_ALL": "C"}
        if scratch:
            # Beside any real server on this computer: the fake state is not the account's default.
            env["SF_SCRATCH_SERVER"] = "1"
        env.update({k: v.replace("__HOME__", str(home)) for k, v in (extra_env or {}).items()})
        if display:
            env["WAYLAND_DISPLAY"] = "wayland-0"
        if prepare:
            prepare(tree, home)
        for _ in range(repeat):
            result = subprocess.run([*wrap, "bash", script, *args], cwd=tree, env=env, text=True,
                                    stdin=subprocess.DEVNULL, capture_output=True, timeout=20)
        sudo = (tmp / "sudo.log").read_text() if (tmp / "sudo.log").exists() else ""
        seen = {name: (tree / name).read_text().splitlines() if (tree / name).exists() else [] for name in files}
        if check:
            check(tree, home)
        return result.returncode, (result.stdout + result.stderr).splitlines(), sudo, seen


# scripts/subfloor stand-in. State lives in .local: up (answers status), foreign (stop refuses),
# hung (a recorded daemon that does not answer status). Every call is recorded.
SERVICE = r'''d=$(dirname "$0")/..; mkdir -p "$d/.local"
if [[ $1 == cli ]]; then
  # cli tailnet stand-in: .local/tailnet holds "CODE" and the lines to print.
  # Recorded without setup's closing lines (--note), which it prints before the address.
  args=() notes=() i=1
  while (( i <= $# )); do
    if [[ ${!i} == --note ]]; then i=$((i + 1)); notes+=("${!i}"); else args+=("${!i}"); fi; i=$((i + 1))
  done
  echo "${args[*]}" >> "$d/.local/tailnet-calls"
  if [[ -e $d/.local/tailnet ]]; then source "$d/.local/tailnet"; fi
  if [[ ${args[*]} == *--off* ]]; then echo "Remote access is off."; else printf '%s\n' "${notes[@]}"; echo "Open https://box.example.ts.net"; fi
  exit 0
fi
echo "$1" >> "$d/.local/calls"
case $1 in
  status) [[ -e $d/.local/up && ! -e $d/.local/hung ]] || exit 1
          echo "Subfloor is running at http://127.0.0.1:39170: 1 running, 0 need action." ;;
  stop) if [[ -e $d/.local/foreign ]]; then echo "Daemon PID 1 does not match SF_STATE and SF_PORT." >&2; exit 1; fi
        [[ -e $d/.local/stubborn ]] || rm -f "$d/.local/up" ;;
  start) [[ ! -e $d/.local/nostart ]] || exit 1
         touch "$d/.local/up"
         # Another app holds 39170: the first start stores the port it took instead.
         if [[ -e $d/.local/taken ]]; then echo 39172 > "$SF_STATE/port"; fi ;;
esac
exit 0'''
BUILD = r'''d=$(dirname "$0")/..
echo "$*" >> "$d/built"
if [[ -e $d/.local/failbuild ]]; then echo "error: boom"; exit 1; fi'''


def checkout(age, serve=None, flags=(), pid=False, tailnet=None):
    """A source checkout built `age` seconds after its sources, with stand-ins
    for scripts/subfloor and scripts/build. `tailnet` is the cli stand-in's script."""
    def prepare(tree, home):
        stub(tree / "scripts/subfloor", SERVICE)
        stub(tree / "scripts/build", BUILD)
        git = ["git", "-C", str(tree), "-c", "user.name=T", "-c", "user.email=t@example.test"]
        subprocess.run([*git, "init", "-q"], check=True)
        (tree / ".gitignore").write_text(".local/\ntarget/\nweb/dist/\nbuilt\n")
        subprocess.run([*git, "add", "."], check=True)
        subprocess.run([*git, "commit", "-qm", "fixture"], check=True)
        for name in ("target/debug/subfloord", f"web/dist/{VERSION}/index.html"):
            out = tree / name
            out.parent.mkdir(parents=True, exist_ok=True)
            stub(out, "exit 0")
            stamp = out.stat().st_mtime + age
            os.utime(out, (stamp, stamp))
        (tree / ".local").mkdir(exist_ok=True)
        for flag in flags:
            (tree / ".local" / flag).touch()
        if tailnet:
            (tree / ".local/tailnet").write_text(tailnet)
        state = home / ".local/state/subfloor-next"
        state.mkdir(parents=True, mode=0o700)
        if serve:
            (state / "serve.json").write_text(serve)
        if pid:
            (state / "subfloord.pid").write_text(f"{os.getpid()}\n")
    return prepare


def builds(commands):
    """Stage progress, adopting a hand-built checkout, replacing a running build and the last step."""
    real = {"git": "exec /usr/bin/git \"$@\"", "python3": "exec /usr/bin/python3 \"$@\""}
    commands = {**commands, **real}
    tail = ["Provider CLIs missing: Codex, Claude Code, OpenCode"]
    # The closing lines come just before the address.
    end = [LATER, INSTALL_CLI, OPEN]

    def expect_build(result, prefix):
        # Even a stub build can cross a second boundary under load.
        elapsed = r"(?:0|[1-9][0-9]*)m [0-5][0-9]s"
        stages = result[1][len(prefix) + 1:len(prefix) + 4]
        assert len(stages) == 3, result
        for line, pattern in zip(stages, [f"  Web app… {elapsed}", f"  Host… {elapsed}", rf"Built in {elapsed}\."]):
            assert re.fullmatch(pattern, line), result
        expect(result, 0, [*prefix, "Building (log: .local/setup.log)", *stages, *tail, *end])

    calls = [".local/calls", ".local/tailnet-calls"]

    def seen(result):
        """Everything but the status polls and the tailnet step."""
        return [c for c in result[3][".local/calls"] if c != "status"]

    def go(*args, age=100, repeat=1, **options):
        return run("--yes", *args, commands=commands, prepare=checkout(age, **options), files=calls, repeat=repeat)

    # Item 5: a hand-built checkout is adopted and started; the line says so once.
    first = go()
    expect(first, 0, [HEADLESS, "Using the existing build.", *tail, *end])
    # The last step is cli tailnet with setup's --yes; it decides nothing else itself.
    assert first[3][".local/tailnet-calls"] == ["cli tailnet --yes"], first
    # A second run changes nothing and says so once, with no build and no restart.
    twice = go(age=-100, repeat=2)
    expect(twice, 0, [HEADLESS, "Already set up. Nothing changed.", *tail, *end])
    assert seen(twice) == ["start"], twice
    adopted = go(flags=("up",))
    expect(adopted, 0, [HEADLESS, "Already set up. Nothing changed.", *tail, *end])
    assert seen(adopted) == [], adopted
    expect_build(go(age=-100), [HEADLESS])

    # Item 2: a running older build is stopped, rebuilt and started again after asking.
    swap = go(age=-100, flags=("up",))
    expect_build(swap, [
        HEADLESS, "Subfloor is running at http://127.0.0.1:39170: 1 running, 0 need action.",
        "That is an older build. Replacing it interrupts running work.", "Stopped it."])
    assert seen(swap) == ["stop", "start"], swap
    # Without --yes and without a terminal it asks nothing, stops nothing and changes nothing.
    ask = run(commands=commands, prepare=checkout(-100, flags=("up",)), files=calls)
    expect(ask, 3, [HEADLESS, "Subfloor is running at http://127.0.0.1:39170: 1 running, 0 need action.",
                    "That is an older build. Replacing it interrupts running work.",
                    "Issue: No terminal to confirm: run again with --yes, or stop it when idle (./scripts/subfloor stop)."])
    assert seen(ask) == [] and ask[3][".local/tailnet-calls"] == [], ask
    # A service that scripts/subfloor will not identify as this checkout's own is never touched,
    # even one that is recorded but does not answer.
    for flags, pid in ((("up", "foreign"), False), (("hung", "foreign"), True)):
        other = go(age=-100, flags=flags, pid=pid)
        assert other[0] == 1 and other[1][-1].startswith("Issue: Not stopped, nothing touched: Daemon PID 1 does not match"), other
        assert seen(other) == ["stop"] and "Building (log: .local/setup.log)" not in other[1], other
    # Something that keeps answering after stop is not ours either.
    stuck = go(age=-100, flags=("up", "stubborn"))
    assert stuck[0] == 1 and stuck[1][-1] == ("Issue: Something still answers on port 39170 and is not this "
                                              "checkout's service. Setup did not touch it."), stuck
    # A failed build brings the previous build back; its exit code is 6.
    broken = go(age=-100, flags=("up", "failbuild"))
    expect(broken, 6, [
        HEADLESS, "Subfloor is running at http://127.0.0.1:39170: 1 running, 0 need action.",
        "That is an older build. Replacing it interrupts running work.", "Stopped it.",
        "Building (log: .local/setup.log)", "  Web app… ",
        "Started the previous build again.",
        "Issue: Build failed: error: boom. See .local/setup.log, fix it, then run setup again."])
    assert seen(broken) == ["stop", "start"], broken
    # Nothing was running: a failed build starts nothing.
    idle = go(age=-100, flags=("failbuild",))
    assert idle[0] == 6 and seen(idle) == [], idle
    # A start that fails is exit code 7.
    dead = go(flags=("nostart",))
    assert dead[0] == 7 and dead[1][-1].startswith("Issue: Start failed (log: .local/setup.log)"), dead

    # Item 1: the last step follows the machine.
    # The tailnet flags go to cli tailnet as given, with --yes.
    flags = go("--operators", "--owner", "tester@example.com", "--port", "39500")
    assert flags[3][".local/tailnet-calls"] == [
        "cli tailnet --operators --owner tester@example.com --port 39500 --yes"], flags
    nobody = go("--no-operators", "--no-owner")
    assert nobody[3][".local/tailnet-calls"] == ["cli tailnet --no-operators --no-owner --yes"], nobody
    # cli tailnet's last line becomes the result line, with its exit code for a choice or root.
    for code, line, out in ((3, "Run again with --operators to give devices tagged tag:sf-operator full owner access "
                                  "through box.example.ts.net, or with --no-operators.", 3),
                            (4, "sudo refused (a password is required), so nothing changed: run `sudo tailscale serve "
                                "--bg http://127.0.0.1:39172` yourself, then run this again.", 4),
                            (1, "Tailscale is not connected. Run: sudo tailscale up", 1),
                            (9, "Something else.", 1)):
        stopped = go(tailnet=f"echo 'Error: {line}' >&2; exit {code}")
        expect(stopped, out, [HEADLESS, "Using the existing build.", *tail, f"Issue: {line}"])
    # Not on a tailnet: the server stays built and running locally, and one line says what to do.
    for state, line in (("NeedsLogin", "Connect this machine to Tailscale (sudo tailscale up), then run setup again."),
                        ("NeedsMachineAuth", "Approve this machine in the Tailscale admin console, then run setup again.")):
        off = {**commands, "tailscale": tailscale(state)}
        result = run("--yes", commands=off, prepare=checkout(100), files=calls)
        expect(result, 8, [HEADLESS, "Using the existing build.", *tail, f"Issue: {line}"])
        assert seen(result) == ["start"] and result[3][".local/tailnet-calls"] == [], result
    # --no-tailnet is the explicit choice of the local address alone; Tailscale is then not needed.
    local = {**commands}
    del local["tailscale"]
    alone = run("--yes", "--no-tailnet", commands=local, prepare=checkout(100), files=calls)
    expect(alone, 0, [HEADLESS, "Using the existing build.", *tail, LATER, INSTALL_CLI, "Open http://127.0.0.1:39170 on this machine."])
    assert alone[3][".local/tailnet-calls"] == [], alone
    expect(run("--no-tailnet", "--operators", commands=local), 2, [USAGE])
    # A port chosen with SF_PORT is used as it is.
    chosen = run("--yes", "--no-tailnet", commands=local, prepare=checkout(100), extra_env={"SF_PORT": "39555"})
    expect(chosen, 0, [HEADLESS, "Using the existing build.", *tail, LATER, INSTALL_CLI, "Open http://127.0.0.1:39555 on this machine."])
    # A taken local port is claimed once and said in one line.
    moved = run("--yes", "--no-tailnet", commands=local, prepare=checkout(100, flags=("taken",)))
    expect(moved, 0, [HEADLESS, "Subfloor uses local port 39172 on this server.", "Using the existing build.", *tail,
                      LATER, INSTALL_CLI, "Open http://127.0.0.1:39172 on this machine."])
    # A desktop session pairs too.
    expect(run("--yes", "--host-only", display=True, commands=commands, prepare=checkout(100)), 0, [
        "Using the existing build.", *tail, INSTALL_CLI, OPEN])
    # Item 3: only OpenCode installed points to the Vault, not to installing another CLI.
    open_only = {**commands, "opencode": "exit 0"}
    expect(run("--yes", commands=open_only, prepare=checkout(100)), 0, [
        HEADLESS, "Using the existing build.", "Provider CLIs found: OpenCode",
        "Provider CLIs missing: Codex, Claude Code",
        LATER, "Once it's open, add a provider key in Global settings → Vault, then ask the DevOps or admin chat to "
        "walk you through setup.", OPEN])
    codex = {**commands, "codex": "exit 0", "opencode": "exit 0"}
    expect(run("--yes", commands=codex, prepare=checkout(100)), 0, [
        HEADLESS, "Using the existing build.", "Provider CLIs found: Codex, OpenCode",
        "Provider CLIs missing: Claude Code",
        LATER, ONCE_OPEN, OPEN])
    # Dry run: the plan, and nothing runs. On a current running install it asks cli tailnet for its plan.
    plan = run("--dry-run", "--operators", commands=commands, prepare=checkout(-100, flags=("up",)), files=calls)
    expect(plan, 0, [HEADLESS, "Nothing to install.", "Will build the web app and host.",
                     "Will stop the running older build, then start the new one.",
                     "Will then pair this server with your tailnet (the questions of cli tailnet).",
                     "Dry run: nothing changed."])
    assert seen(plan) == [] and plan[3][".local/tailnet-calls"] == [], plan
    current = run("--dry-run", "--operators", commands=commands, prepare=checkout(100, flags=("up",)), files=calls)
    assert current[0] == 0 and current[3][".local/tailnet-calls"] == ["cli tailnet --operators --dry-run"], current
    assert seen(current) == [], current


def uninstalls(commands):
    """scripts/uninstall in a temporary home: the state path it deletes, --keep-data,
    --yes and the route step. Every path it could touch is inside the test's own tree."""
    real = {"python3": "exec /usr/bin/python3 \"$@\"", "realpath": "exec /usr/bin/realpath \"$@\"",
            "rm": "exec /usr/bin/rm \"$@\"", "mktemp": "exec /usr/bin/mktemp \"$@\""}
    files = [".local/calls", ".local/tailnet-calls"]
    paired = '{"owner":"local","host":"box.example.ts.net","operators":true}'

    def remove(*args, serve=None, routed=False, wrong=None, make=True):
        found = {}
        mine = {"box.example.ts.net:443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:39172"}}}}
        other = {"box.example.ts.net:8804": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:3002"}}}}
        stubs = {**commands, **real, "tailscale": tailscale(serve={"Web": {**other, **(mine if routed else {})}})}
        extra = {}

        def prepare(tree, home):
            checkout(100, serve=serve)(tree, home)
            state = home / ".local/state/subfloor-next"
            (state / "proxy-port").write_text("39172\n")
            (state / "daemon.log").write_text("")
            if not make:
                shutil.rmtree(state)
            if wrong:
                target = home / wrong
                target.mkdir(exist_ok=True)
                (target / "keep").write_text("someone else's file\n")
                extra["path"] = target

        def check(tree, home):
            found["state"] = (home / ".local/state/subfloor-next").exists()
            found["home"] = home
            if wrong:
                found["wrong"] = (home / wrong / "keep").exists()
        environment = None
        if wrong:
            # The path is only known inside the temporary home, so the stub env names it there.
            environment = {"SF_STATE": "__HOME__/" + wrong}
        result = run(*args, commands=stubs, prepare=prepare, files=files, script="scripts/uninstall",
                     extra_env=environment, check=check)
        return result, found

    def state(found):
        return str(found["home"] / ".local/state/subfloor-next")
    # Without a terminal it needs --yes, and nothing changes.
    asked, found = remove()
    assert asked[0] == 3 and asked[1][-1] == "Issue: No terminal to confirm: run again with --yes." and found["state"], asked
    assert asked[3][".local/calls"] == [], asked
    # Paired: --off first (only this app's routes, by cli tailnet), then stop, then the state goes.
    done, found = remove("--yes", serve=paired)
    assert done[0] == 0 and done[1] == [f"Subfloor state: {state(found)}", "Remote access is off.",
                                        f"Removed Subfloor Next and its data in {state(found)}."], done
    assert done[3][".local/tailnet-calls"] == ["cli tailnet --off"] and "stop" in done[3][".local/calls"], done
    assert not found["state"], done
    # Unpaired but Serve still routes to its proxy port: --off removes that route too.
    routed, found = remove("--yes", routed=True)
    assert routed[0] == 0 and routed[3][".local/tailnet-calls"] == ["cli tailnet --off"] and not found["state"], routed
    # Neither paired nor routed: no tailnet step at all.
    plain, found = remove("--yes")
    assert plain[0] == 0 and plain[3][".local/tailnet-calls"] == [] and not found["state"], plain
    # --keep-data keeps the whole state directory.
    kept, found = remove("--yes", "--keep-data", serve=paired)
    assert kept[0] == 0 and kept[1][-1] == (f"Subfloor Next is stopped and off the tailnet; its data stays in "
                                           f"{state(found)}.") and found["state"], kept
    # A state path that is not this app's is refused before anything happens.
    for wrong in ("elsewhere", "."):
        refused, found = remove("--yes", wrong=wrong)
        assert refused[0] == 1 and refused[1][-1].startswith("Issue: ") and "nothing removed" in refused[1][-1], refused
        assert found["wrong"] and found["state"], refused
        assert refused[3][".local/calls"] == [] and refused[3][".local/tailnet-calls"] == [], refused
    # Nothing installed: one line, exit 0.
    absent, found = remove("--yes", make=False)
    assert absent[0] == 0 and absent[1][-1].startswith("Subfloor Next is not installed here"), absent


ANOTHER = ("Issue: Another Subfloor install at {} is on this computer: keep that one, "
           "or run ./scripts/subfloor install here to move to this one.")
TRIAL_ENTRY = """[Desktop Entry]
Type=Application
Name=Subfloor Next Trial
Comment=Open the separate local trial workspace
Exec=env SF_TRIAL_PORT=39171 "XDG_STATE_HOME={home}/trial" "{root}/scripts/subfloor" trial desktop
Icon={root}/desktop/icons/128x128.png
Terminal=false
Categories=Development;
StartupNotify=true
"""


def one_install(commands):
    """One install per computer: setup refuses a second one and names it; a rerun in place,
    a dead Applications entry and a scratch server beside a real one are not a second install.
    Older builds' trial entries go on a rerun and on uninstall."""
    real = {"git": "exec /usr/bin/git \"$@\"", "python3": "exec /usr/bin/python3 \"$@\""}
    commands = {**commands, **real}
    seen = {}
    holders = []

    def entry(home, target, name="dev.subfloor.next.local.desktop"):
        apps = home / ".local/share/applications"
        apps.mkdir(parents=True, exist_ok=True)
        (apps / name).write_text(f'[Desktop Entry]\nType=Application\nName=Subfloor Next\n'
                                 f'Exec="{target}/scripts/subfloor" desktop\n')

    def elsewhere(home):
        other = home / "elsewhere"
        (other / "scripts").mkdir(parents=True, exist_ok=True)
        (other / "bin").mkdir(exist_ok=True)
        stub(other / "scripts/subfloor", "exit 0")
        return other

    def remember(tree, home):
        seen.update(tree=tree, home=home)

    def go(*args, prepare, **options):
        def both(tree, home):
            checkout(100)(tree, home)
            prepare(tree, home)
        return run(*args, commands=commands, prepare=both, check=remember, **options)

    # An Applications entry that opens another install: refused before anything runs.
    result = go("--dry-run", prepare=lambda tree, home: entry(home, elsewhere(home)))
    expect(result, 1, [ANOTHER.format(seen["home"] / "elsewhere")])
    result = go("--yes", prepare=lambda tree, home: entry(home, elsewhere(home), "dev.subfloor.next-local.desktop"),
                files=[".local/calls"])
    expect(result, 1, [ANOTHER.format(seen["home"] / "elsewhere")])
    assert result[3][".local/calls"] == [], result
    # An entry for a folder that is gone is no install; one for this install is the rerun.
    result = go("--dry-run", prepare=lambda tree, home: entry(home, home / "gone"))
    assert result[0] == 0 and result[1][-1] == "Dry run: nothing changed.", result
    result = go("--yes", prepare=lambda tree, home: entry(home, tree), files=[".local/calls"], repeat=2)
    expect(result, 0, [HEADLESS, "Already set up. Nothing changed.",
                       "Provider CLIs missing: Codex, Claude Code, OpenCode", LATER, INSTALL_CLI, OPEN])

    # The server this state records runs from another install.
    def program(where, tree, home, source):
        path = {"other": home / "elsewhere/bin/subfloord", "here": tree / "target/debug/subfloord",
                "unknown": home / "python3"}[where]
        if where == "other":
            elsewhere(home)
        path.parent.mkdir(parents=True, exist_ok=True)
        path.unlink(missing_ok=True)
        shutil.copy2(os.path.realpath(shutil.which(source)), path)
        return path

    def recorded(where):
        def prepare(tree, home):
            holder = subprocess.Popen([program(where, tree, home, "sleep"), "30"])
            holders.append(holder)
            (home / ".local/state/subfloor-next/subfloord.pid").write_text(f"{holder.pid}\n")
        return prepare
    try:
        result = go("--dry-run", prepare=recorded("other"))
        expect(result, 1, [ANOTHER.format(seen["home"] / "elsewhere")])
        result = go("--dry-run", prepare=recorded("here"))
        assert result[0] == 0 and result[1][-1] == "Dry run: nothing changed.", result
    finally:
        for holder in holders:
            holder.kill()
            holder.wait()

    # The computer's claim (src/instance.rs), held in a private network namespace.
    unshare = shutil.which("unshare")
    if not unshare or subprocess.run([unshare, "-cn", "true"], capture_output=True).returncode != 0:
        print("- Skipped the server claim check: no unprivileged network namespace", flush=True)
    else:
        hold = r'''env PYTHONHOME=/usr "HOLDER" -c 'import socket, time
s = socket.socket(socket.AF_UNIX); s.bind("\0dev.subfloor.server"); s.listen(); time.sleep(30)' &
holder=$!
for _ in {1..100}; do grep -q '@dev.subfloor.server$' /proc/net/unix && break; sleep .05; done
code=0; bash scripts/setup "$@" || code=$?
kill $holder; wait $holder 2>/dev/null; exit $code'''

        def claimed(where, scratch=False):
            def prepare(tree, home):
                (tree / "hold").write_text(hold.replace("HOLDER", str(program(where, tree, home, "python3"))))
            return go("--dry-run", prepare=prepare, script="hold", wrap=[unshare, "-cn"], scratch=scratch)
        expect(claimed("other"), 1, [ANOTHER.format(seen["home"] / "elsewhere")])
        expect(claimed("unknown"), 1, ["Issue: Subfloor runs on this computer from another account: keep one install."])
        # This install's own server, and a scratch server beside the real one, pass.
        for result in (claimed("here"), claimed("other", scratch=True)):
            assert result[0] == 0 and result[1][-1] == "Dry run: nothing changed.", result

    # Older builds' trial entries go on a rerun (exactly as generated only) and on uninstall.
    def trials(tree, home):
        apps = home / ".local/share/applications"
        apps.mkdir(parents=True, exist_ok=True)
        (apps / "dev.subfloor.next.trial.desktop").write_text(TRIAL_ENTRY.format(home=home, root=tree))
        (apps / "dev.subfloor.next-trial.desktop").write_text(TRIAL_ENTRY.format(home=home, root=home / "old"))
        (apps / "custom.desktop").write_text(TRIAL_ENTRY.format(home=home, root=tree).replace("Exec=env", "Exec=nice env"))

    def remaining(tree, home):
        seen["left"] = sorted(p.name for p in (home / ".local/share/applications").iterdir())
    result = run("--yes", commands=commands, prepare=lambda t, h: (checkout(100)(t, h), trials(t, h)), check=remaining)
    expect(result, 0, [HEADLESS, "Removed Subfloor Next Trial from Applications.", "Using the existing build.",
                       "Provider CLIs missing: Codex, Claude Code, OpenCode", LATER, INSTALL_CLI, OPEN])
    assert seen["left"] == ["custom.desktop"], seen
    stubs = {**commands, "realpath": "exec /usr/bin/realpath \"$@\"", "rm": "exec /usr/bin/rm \"$@\""}
    result = run("--yes", "--keep-data", commands=stubs, script="scripts/uninstall", check=remaining,
                 prepare=lambda t, h: (checkout(100)(t, h), trials(t, h)))
    assert result[0] == 0 and "Removed Subfloor Next Trial from Applications." in result[1], result
    assert seen["left"] == ["custom.desktop"], seen
    print("✓ One install per computer: setup refuses a second one (Applications entry, recorded server or the "
          "computer's claim) with one line naming it; a rerun in place, a dead entry and a scratch server pass; "
          "old trial entries go", flush=True)


def at_boot(commands):
    """The account's own install starts with the computer: a user unit and lingering,
    written once, off with --no-autostart or uninstall. systemctl and loginctl are stand-ins,
    and a private network namespace hides any real server from the one-install check."""
    unshare = shutil.which("unshare")
    if not unshare or subprocess.run([unshare, "-cn", "true"], capture_output=True).returncode != 0:
        print("- Skipped the start with the computer: no unprivileged network namespace", flush=True)
        return
    record = 'd=$HOME/.config/systemd/user; echo "NAME $*" >> "$HOME/boot.log"\n'
    commands = {**commands, "git": "exec /usr/bin/git \"$@\"", "python3": "exec /usr/bin/python3 \"$@\"",
                "realpath": "exec /usr/bin/realpath \"$@\"",
                "systemctl": record.replace("NAME", "systemctl") + 'if [[ $2 == enable ]]; then /usr/bin/mkdir -p '
                '"$d/default.target.wants"; /usr/bin/ln -sf "$d/$3" "$d/default.target.wants/$3"; fi',
                "loginctl": record.replace("NAME", "loginctl")}
    seen = {}

    def look(tree, home):
        unit = home / ".config/systemd/user/subfloor-next.service"
        seen.update(unit=unit.read_text() if unit.exists() else None, tree=tree,
                    log=(home / "boot.log").read_text().splitlines() if (home / "boot.log").exists() else [])

    def go(*args, prepare=checkout(100), **options):
        return run(*args, commands=commands, prepare=prepare, check=look, scratch=options.pop("scratch", False),
                   wrap=[unshare, "-cn"], **options)
    on, off = "Subfloor starts with this computer from now on.", "Subfloor no longer starts with this computer."
    result = go("--yes")
    assert result[0] == 0 and on in result[1] and result[1][-1] == OPEN, result
    unit = seen["unit"].splitlines()
    assert f'ExecStart="{seen["tree"]}/scripts/subfloor" start' in unit and "WantedBy=default.target" in unit, unit
    assert [line for line in seen["log"] if "show-" not in line] == [
        "systemctl --user daemon-reload", "systemctl --user enable subfloor-next.service", "loginctl enable-linger"], seen
    # A rerun finds it on and says nothing.
    again = go("--yes", repeat=2)
    assert on not in again[1] and "Already set up. Nothing changed." in again[1], again
    assert seen["log"].count("loginctl enable-linger") == 1, seen
    # Not wanted, only planned, a scratch server, or a unit someone wrote by hand.
    assert on not in go("--yes", "--no-autostart")[1] and seen["unit"] is None and not any("linger" in line for line in seen["log"]), seen
    plan = go("--dry-run")
    assert "Will start Subfloor with this computer from now on." in plan[1] and seen["unit"] is None, plan
    assert on not in go("--yes", scratch=True)[1] and seen["unit"] is None and not any("linger" in line for line in seen["log"]), seen

    def written(text):
        def prepare(tree, home):
            checkout(100)(tree, home)
            folder = home / ".config/systemd/user"
            folder.mkdir(parents=True)
            (folder / "subfloor-next.service").write_text(text.replace("TREE", str(tree)))
        return prepare
    assert on not in go("--yes", prepare=written("[Service]\n"))[1] and seen["unit"] == "[Service]\n", seen
    ours = ("# Written by Subfloor's setup. Remove it with: scripts/subfloor setup --no-autostart\n"
            'ExecStart="TREE/scripts/subfloor" start\n')
    assert off in go("--yes", "--no-autostart", prepare=written(ours))[1] and seen["unit"] is None, seen
    gone = go("--yes", script="scripts/uninstall", prepare=written(ours))
    assert gone[0] == 0 and off in gone[1] and seen["unit"] is None, gone
    print("✓ Setup starts Subfloor with the computer once; --no-autostart and uninstall end it, and a unit "
          "written by hand stays", flush=True)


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
    vm = tools(initdb=None, rustc=None, cargo=None, tailscale=None, **rust_pkg)
    # The clean Arch VM: no PostgreSQL, no Rust, no Tailscale, no display. Every
    # root step is listed, then asked for once.
    expect(run("--dry-run", commands=vm), 0, [
        HEADLESS,
        "Missing: PostgreSQL server tools, Rust 1.91+, Tailscale",
        "Will run: sudo pacman -S --needed --noconfirm postgresql rust tailscale",
        f"Will run: sudo tailscale set --operator={USER}",
        SUDO_ONCE,
        "Will build the web app and host.", "Will start Subfloor.",
        "Will stop here until this machine is connected to Tailscale (sudo tailscale up).",
        "Dry run: nothing changed.",
    ])
    # Poppler is optional: one line says how to get it, and nothing waits for it.
    for family, how in (("ID=arch", "sudo pacman -S --needed --noconfirm poppler"),
                        ("ID=debian", "sudo apt-get update && sudo apt-get install -y poppler-utils"),
                        ("ID=fedora", "sudo dnf install -y poppler-utils"), ("ID=other", "install Poppler")):
        manager = {"ID=arch": {"pacman": "exit 0"}, "ID=debian": {"apt-get": "exit 0"},
                   "ID=fedora": {"dnf": "exit 0"}}.get(family, {})
        said = run("--dry-run", os_release=family, pdf=False, commands=tools(**manager))
        assert said[0] == 0 and said[1].count("Optional: research reads PDFs with Poppler: " + how) == 1, said
    # Arch derivatives with a display build the tray client and need its libraries.
    expect(run("--dry-run", os_release="ID=cachyos\nID_LIKE=arch", display=True,
               commands={**vm, "tailscale": tailscale(), "pkg-config": "exit 1"}), 0, [
        "Missing: PostgreSQL server tools, Rust 1.92+, Desktop libraries (GTK, WebKitGTK, AppIndicator)",
        "Will run: sudo pacman -S --needed --noconfirm postgresql rust webkit2gtk-4.1 gtk3 libayatana-appindicator",
        SUDO_ONCE, "Will build the web app, host and desktop app.", "Will add Subfloor Next to Applications.", *DRY[1:],
    ])
    # Over SSH (no display here) this user's graphical login on the machine counts as a display,
    # read from loginctl; a text login, none at all, or no loginctl means the browser host only.
    def loginctl(kind):
        return f"""case "$1 $2 $3 $4" in
  "show-user {USER} -p Display") echo '{'' if kind is None else '3'}' ;;
  "show-session 3 -p Type") echo '{kind}' ;;
  *) exit 1 ;;
esac"""
    no_libs = {"pkg-config": "exit 1", **rust_pkg}
    for kind in ("wayland", "x11"):
        expect(run("--dry-run", commands=tools(loginctl=loginctl(kind), **no_libs)), 0, [
            "Missing: Desktop libraries (GTK, WebKitGTK, AppIndicator)",
            "Will run: sudo pacman -S --needed --noconfirm webkit2gtk-4.1 gtk3 libayatana-appindicator",
            SUDO_ONCE, "Will build the web app, host and desktop app.", "Will add Subfloor Next to Applications.",
            *DRY[1:]])
    for other in (tools(loginctl=loginctl(None), **no_libs), tools(loginctl=loginctl("tty"), **no_libs),
                  tools(**no_libs)):
        expect(run("--dry-run", commands=other), 0, [HEADLESS, "Nothing to install.", *DRY])
    # Either AppIndicator flavour satisfies the tray; the flag skips the client.
    expect(run("--dry-run", display=True, commands=tools(**{"pkg-config": '[[ $2 != ayatana-* ]]'})), 0,
           ["Nothing to install.", "Will build the web app, host and desktop app.",
            "Will add Subfloor Next to Applications.", *DRY[1:]])
    expect(run("--dry-run", "--host-only", display=True, commands=tools(**{"pkg-config": "exit 1"})), 0,
           ["Nothing to install.", *DRY])
    # An old distribution Rust or a system rustup means a per-checkout rustup install.
    debian = tools(git=None, node=None, npm=None, initdb=None, rustc=None, cargo=None,
                   **{"apt-get": "exit 0", "apt-cache": "echo '  Candidate: 1.85.0+dfsg1-1'"})
    expect(run("--dry-run", os_release="ID=debian", commands=debian), 0, [
        HEADLESS,
        "Missing: Git, PostgreSQL server tools, Node 22.13+ and npm, Rust 1.91+",
        "Will run: sudo apt-get update && sudo apt-get install -y git postgresql nodejs npm",
        "Will install Rust for this checkout with rustup (no sudo).",
        SUDO_ONCE, *DRY,
    ])
    ubuntu = {**debian, "apt-cache": "echo '  Candidate: 1.95.0+dfsg0ubuntu1-0ubuntu1'"}
    lines = run("--dry-run", os_release='ID=ubuntu\nID_LIKE="debian"', commands=ubuntu)[1]
    assert lines[2] == "Will run: sudo apt-get update && sudo apt-get install -y git postgresql nodejs npm rustc cargo", lines
    # Tailscale has no Debian package here: it is listed to install by hand.
    expect(run("--dry-run", os_release="ID=debian", commands=tools(tailscale=None, **{"apt-get": "exit 0"})), 5, [
        HEADLESS, "Missing: Tailscale", "Issue: Install these with your package manager, then run setup again."])
    expect(run("--dry-run", commands=tools(rustc="echo 'rustc 1.80.0 (x)'", rustup="exit 0", **rust_pkg)), 0, [
        HEADLESS,
        "Missing: Rust 1.91+",
        "Will install Rust for this checkout with rustup (no sudo).",
        *DRY,
    ])
    expect(run("--dry-run", commands=tools(rustc=None, cargo=None, pacman="exit 1")), 0, [
        HEADLESS, "Missing: Rust 1.91+", "Will install Rust for this checkout with rustup (no sudo).", *DRY,
    ])
    # Versions below the minimum count as missing.
    old = tools(python3="exit 1", node="echo 22.12.0", **rust_pkg)
    expect(run("--dry-run", commands=old), 0, [
        HEADLESS,
        "Missing: Python 3.9+, Node 22.13+ and npm",
        "Will run: sudo pacman -S --needed --noconfirm python nodejs npm",
        # Without Python the Tailscale state can't be read yet: the plan assumes the worst.
        f"Will run: sudo tailscale set --operator={USER}",
        SUDO_ONCE, *DRY[:2],
        "Will stop here until this machine is connected to Tailscale (sudo tailscale up).", DRY[-1],
    ])
    expect(run("--dry-run", os_release="ID=fedora", bwrap=None,
               commands=tools(initdb=None, cc=None, dnf="exit 0")), 0, [
        HEADLESS,
        "Missing: PostgreSQL server tools, Bubblewrap, C compiler and pkg-config",
        "Will run: sudo dnf install -y postgresql-server postgresql bubblewrap gcc pkgconf-pkg-config",
        SUDO_ONCE, *DRY,
    ])
    # Unknown distributions and a distribution without its package manager stop with the list.
    for release, commands in (("ID=gentoo", tools(initdb=None)), ("ID=arch", tools(initdb=None))):
        expect(run("--dry-run", os_release=release, commands=commands), 5, [
            HEADLESS, "Missing: PostgreSQL server tools",
            "Issue: Install these with your package manager, then run setup again.",
        ])
    # A release archive needs no build toolchain.
    expect(run("--dry-run", release=True, commands=tools(rustc=None, cargo=None, node=None, npm=None, cc=None)),
           0, [HEADLESS, "Nothing to install.", *DRY[1:]])
    # Bubblewrap must be able to create the namespaces the host uses.
    expect(run("--dry-run", bwrap="exit 1"), 1, [
        HEADLESS, "Nothing to install.",
        "Issue: Bubblewrap can't create user namespaces: enable unprivileged user namespaces, then run setup again.",
    ])
    # Without a terminal or --yes nothing is installed and nothing waits for input.
    record = 'echo "$*" >> "$(dirname "$(dirname "$0")")/sudo.log"'
    needs_pg = tools(initdb=None, sudo=record, **rust_pkg)
    plan = [HEADLESS, "Missing: PostgreSQL server tools", "Will run: sudo pacman -S --needed --noconfirm postgresql", SUDO_ONCE]
    expect(run(commands=needs_pg), 3, [
        *plan, "Issue: No terminal to confirm: run again with --yes, or run the commands above yourself.",
    ])
    # With --yes it runs exactly the shown command without a password prompt, then checks again.
    expect(run("--yes", commands=needs_pg), 5, [
        *plan, "Installing packages…",
        "Issue: Still missing: PostgreSQL server tools. Install it yourself, then run setup again.",
    ], sudo="-n pacman -S --needed --noconfirm postgresql\n")
    expect(run("--yes", commands=tools(initdb=None, **rust_pkg)), 4, [
        *plan, "Issue: sudo not found: ask an administrator to run the commands above, then run setup again.",
    ])
    # sudo that wants a password nobody can type: one line, exit 4, nothing changed.
    refuse = 'echo "sudo: a password is required" >&2; exit 1'
    expect(run("--yes", commands=tools(initdb=None, sudo=refuse, **rust_pkg)), 4, [
        *plan, "Installing packages…",
        "Issue: sudo refused (a password is required), so nothing changed: run setup in a terminal, "
        "or run the commands above yourself.",
    ])
    # Mirrors drop old versions: a stale package database needs a full upgrade, not -Sy.
    stale = tools(initdb=None, sudo="echo \"error: failed retrieving file 'postgresql-18.1-1-x86_64.pkg.tar.zst' "
                  "from mirror : The requested URL returned error: 404\"; "
                  "echo 'error: failed to commit transaction (failed to retrieve some files)'; exit 1", **rust_pkg)
    expect(run("--yes", commands=stale), 5, [
        *plan, "Installing packages…",
        "Issue: The package database is out of date: run a full system upgrade (sudo pacman -Syu), then run setup again.",
    ])
    # Not yet Tailscale's operator: the same single sudo moment makes this user the operator,
    # so pairing, port changes and removal need no sudo; --no-tailscale-operator skips it.
    sudo_exec = record + '\nshift; exec "$@"'
    operator = {**tools(**rust_pkg), "sudo": sudo_exec,
                "tailscale": tailscale(operator=False).replace("*) exit 1", "set\\ --operator=*) exit 0 ;;\n  *) exit 1")}
    real = {"git": "exec /usr/bin/git \"$@\"", "python3": "exec /usr/bin/python3 \"$@\""}
    made = run("--yes", commands={**operator, **real}, prepare=checkout(100))
    assert made[0] == 0 and made[1][:4] == [HEADLESS, f"Will run: sudo tailscale set --operator={USER}", SUDO_ONCE,
                                            f"Tailscale now lets {USER} change Serve without sudo."], made
    assert made[1][-1] == OPEN and made[2].startswith("-n ") and made[2].endswith(f"/tailscale set --operator={USER}\n"), made
    skipped = run("--yes", "--no-tailscale-operator", commands={**operator, **real}, prepare=checkout(100))
    assert skipped[0] == 0 and skipped[2] == "" and SUDO_ONCE not in skipped[1], skipped
    builds(tools(**rust_pkg))
    uninstalls(tools(**rust_pkg))
    one_install(tools(**rust_pkg))
    at_boot(tools(**rust_pkg))
    web_build()
    local_port()
    expect(run("--bogus"), 2, [USAGE])
    print("✓ Setup finds missing tools (Tailscale too), maps Arch, Debian and Fedora packages, asks for sudo once "
          "and never hangs", flush=True)
    print("✓ Setup names a stale Arch package database, times each build stage, keeps a current hand build "
          "and says so once", flush=True)
    print("✓ Setup replaces a running older build after asking, never touches a service it cannot identify, "
          "restores it after a failed build and skips npm ci while the lockfile is unchanged", flush=True)
    print("✓ Setup ends with the tailnet address or one Issue line with its exit code: needs a choice 3, root 4, "
          "dependency 5, build 6, start 7, not on Tailscale 8", flush=True)
    print("✓ Uninstall turns tailnet access off first, deletes only this app's state directory, keeps it with "
          "--keep-data and refuses any other path", flush=True)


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
        shutil.copy2(ROOT / "scripts/subfloor", tree / "scripts/subfloor")
        # Some release workers deny binds to the installed app's ports even
        # in a private namespace. Change only the fixture's default number.
        source = (ROOT / "scripts/env").read_text()
        default = "    SF_PORT=39170\n"
        assert source.count(default) == 1
        (tree / "scripts/env").write_text(source.replace(default, '    SF_PORT=$EXAMPLE_SETUP_PORT\n'))
        shutil.copy2(shutil.which("python3"), tree / "bin/subfloord")
        (site / "sitecustomize.py").write_text(DAEMON)
        (web / "index.html").write_text("<html></html>")
        script = r'''set -e
ip link set lo up
EXAMPLE_SETUP_PORT=$(python3 - <<'PY'
from contextlib import ExitStack
import socket

for base in range(48000, 64000, 32):
    try:
        with ExitStack() as stack:
            for offset in (0, 2, 10, 20, 21, 25):
                sock = stack.enter_context(socket.socket())
                sock.bind(("127.0.0.1", base + offset))
    except OSError:
        continue
    print(base)
    break
else:
    raise SystemExit("No bindable range for the setup port fixture")
PY
)
export EXAMPLE_SETUP_PORT
echo "$EXAMPLE_SETUP_PORT"
sf() { env "$@" scripts/subfloor "${cmd[@]}" 2>&1; }
holder=
release() {
    if [[ -n $holder ]]; then
        kill "$holder" 2>/dev/null || true
        wait "$holder" 2>/dev/null || true
        holder=
    fi
}
trap release EXIT
hold() {
    rm -f example-port-ready
    python3 -c 'from pathlib import Path
import socket, sys, time
with socket.socket() as sock:
    sock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    sock.bind(("127.0.0.1", int(sys.argv[1])))
    sock.listen()
    Path("example-port-ready").touch()
    time.sleep(60)' "$1" &
    holder=$!
    while [[ ! -e example-port-ready ]]; do
        kill -0 "$holder" 2>/dev/null || wait "$holder"
        sleep .02
    done
}
cmd=(start); sf; cmd=(stop); sf; ls "$SF_STATE"
hold "$EXAMPLE_SETUP_PORT"
cmd=(start); sf; cat "$SF_STATE/port"; cmd=(stop); sf
release
cmd=(start); sf; cmd=(status); sf; cmd=(stop); sf
explicit=$((EXAMPLE_SETUP_PORT + 10))
moved=$((EXAMPLE_SETUP_PORT + 20))
next=$((EXAMPLE_SETUP_PORT + 21))
busy=$((EXAMPLE_SETUP_PORT + 25))
cmd=(start); sf "SF_PORT=$explicit"; cmd=(stop); sf "SF_PORT=$explicit"; cat "$SF_STATE/port"
cmd=(start); sf; cmd=(port "$moved"); sf; cat "$SF_STATE/port"; cmd=(status); sf
hold "$busy"
cmd=(port "$busy"); sf || true; cmd=(port "$moved"); sf; cmd=(port "$next"); sf "SF_PORT=$next" || true
release
cmd=(stop); sf'''
        env = {"PATH": os.environ["PATH"], "HOME": str(tmp), "SF_STATE": str(state), "SF_WEB": str(web),
               "SF_DATABASE_URL": "postgresql:///unused", "PYTHONHOME": "/usr", "PYTHONPATH": str(site),
               "LC_ALL": "C"}
        out = subprocess.run(["unshare", "-rn", "bash", "-c", script], cwd=tree, env=env, text=True,
                             capture_output=True, timeout=60)
        assert out.returncode == 0, (out.stdout, out.stderr)
        base, *lines = out.stdout.splitlines()
        base = int(base)
        fallback, explicit, moved, busy = (base + offset for offset in (2, 10, 20, 25))
        assert lines == [
            f"Subfloor is running at http://127.0.0.1:{base}", "Stopped Subfloor.",
            "daemon.log",
            f"Subfloor uses local port {fallback} on this server.",
            f"Subfloor is running at http://127.0.0.1:{fallback}", str(fallback), "Stopped Subfloor.",
            f"Subfloor is running at http://127.0.0.1:{fallback}",
            f"Subfloor is running at http://127.0.0.1:{fallback}: 0 running, 0 need action.", "Stopped Subfloor.",
            f"Subfloor is running at http://127.0.0.1:{explicit}", "Stopped Subfloor.", str(fallback),
            # One command moves the local port: it restarts on the new one and keeps it.
            f"Subfloor is running at http://127.0.0.1:{fallback}",
            f"Subfloor uses local port {moved} on this server.", str(moved),
            f"Subfloor is running at http://127.0.0.1:{moved}: 0 running, 0 need action.",
            f"Port {busy} is in use. Choose another.", f"Subfloor already uses local port {moved}.",
            "SF_PORT is set: change it there instead.",
            "Stopped Subfloor.",
        ], (out.stdout, out.stderr)
    print("✓ The default local port is used when free; otherwise a free one is stored once and kept, "
          "SF_PORT still wins and `scripts/subfloor port N` moves it", flush=True)


def prepare(_repo):
    check()


def live(it):
    """Setup's last step with the real `cli tailnet` against a running server (integration.py
    --setup), the fake Tailscale and a fake sudo: every case ends with the address or one
    Issue line, and a refusal leaves nothing half paired."""
    import shlex
    it.stop()
    it.env.pop("SF_OWNER")
    it.env.pop("SF_TAILNET_HOST")
    wrapper = it.fake_tailnet()
    it.launch()
    state, host, owner = it.state, it.HOST, it.OWNER
    served, tagged, logins = state / "fixture-serve", state / "fixture-tagged", state / "fixture-logins"
    operator, refuse = state / "fixture-operator", state / "sudo-refuse"
    pairing = state / "serve.json"
    route = f"http://127.0.0.1:{it.proxy_port()}"
    # The checkout stand-in passes `cli` to the real scripts/subfloor with the server's environment.
    real = " ".join(f"{k}={shlex.quote(v)}" for k, v in it.env.items())
    cli = f"cd {shlex.quote(str(ROOT))} && exec env -i {real} scripts/subfloor \"$@\"\n"
    sudo = {"sudo": f'exec {shlex.quote(str(state / "fake-bin/sudo"))} "$@"'}
    tail = ["Provider CLIs missing: Codex, Claude Code, OpenCode"]
    ready = [HEADLESS, "Already set up. Nothing changed.", *tail]
    # The closing lines, just before the address.
    end = [LATER, INSTALL_CLI]
    real_tools = {"git": "exec /usr/bin/git \"$@\"", "python3": "exec /usr/bin/python3 \"$@\""}

    def setup(*args):
        return run(*args, commands={**tools(), **real_tools, **sudo}, prepare=checkout(100, flags=("up",), tailnet=cli),
                   extra_env={"SF_TAILSCALE": str(wrapper)})

    def reset():
        for path in (served, tagged, logins, pairing, refuse):
            path.unlink(missing_ok=True)
        operator.write_text(it.getpass.getuser() + "\n")
        it.sudo_calls()

    def snapshot():
        return served.read_bytes() if served.exists() else b"", pairing.read_bytes() if pairing.exists() else b""
    cert = it.CERT
    try:
        # Happy path on a tag:sf-server machine, as an agent runs it.
        reset()
        tagged.write_text("tag:sf-server\n")
        happy = setup("--yes", "--operators")
        expect(happy, 0, [*ready, it.uses(443), f"Paired {host} with devices tagged tag:sf-operator.", cert, *end,
                          f"Open https://{host}"])
        assert it.sudo_calls() == [] and json.loads(served.read_text())["Web"][f"{host}:443"] == {
            "Handlers": {"/": {"Proxy": route}}}
        # The update path: run again (no flags beyond --yes); pairing and port stay, same last line.
        before = snapshot()
        again = setup("--yes")
        expect(again, 0, [*ready, *end, f"Open https://{host}"])
        assert snapshot() == before
        # Dry run: cli tailnet's plan, nothing changes.
        plan = setup("--dry-run", "--port", "39500")
        assert plan[0] == 0 and plan[1][-1] == "Dry run: nothing changed." and snapshot() == before, plan
        assert f"Will move Subfloor from port 443 to 39500." in plan[1], plan
        # --off removes only this app's route.
        other = json.loads(served.read_text())
        other["TCP"]["8804"] = {"HTTPS": True}
        other["Web"][f"{host}:8804"] = {"Handlers": {"/": {"Proxy": "http://127.0.0.1:3002"}}}
        served.write_text(json.dumps(other, indent=2, sort_keys=True))
        off = it.tailnet("--off")
        assert off.returncode == 0 and off.stdout.splitlines() == [
            "Remote access is off.", "Removed Subfloor's Serve route on port 443."], off
        assert json.loads(served.read_text()) == {"TCP": {"8804": {"HTTPS": True}},
                                                  "Web": {f"{host}:8804": other["Web"][f"{host}:8804"]}}
        # tag:sf-server without the operator choice: without a terminal it stops and names the flag.
        reset()
        tagged.write_text("tag:sf-server\n")
        choose = setup("--yes")
        expect(choose, 3, [*ready, f"Issue: Run again with --operators to give devices tagged tag:sf-operator "
                                   f"full owner access through {host}, or with --no-operators."])
        assert snapshot() == (b"", b"")
        # A user-owned device: --yes gives the signed-in login owner access.
        reset()
        user = setup("--yes")
        expect(user, 0, [*ready, it.uses(443), f"Paired {host} with {owner}.", cert, *end, f"Open https://{host}"])
        it.tailnet("--off")
        # An already paired server: the same flags change who has access, with the address and port kept.
        reset()
        tagged.write_text("tag:sf-server\n")
        expect(setup("--yes", "--no-operators", "--owner", "second@example.com"), 0,
               [*ready, it.uses(443), f"Paired {host} with second@example.com.", cert, *end, f"Open https://{host}"])
        before = served.read_bytes()
        added = setup("--yes", "--operators")
        expect(added, 0, [*ready, "Added devices tagged tag:sf-operator.", *end, f"Open https://{host}"])
        assert json.loads(pairing.read_text()) == {"owner": "second@example.com", "host": host, "operators": True}
        assert served.read_bytes() == before
        noop = snapshot()
        expect(setup("--yes", "--operators"), 0, [*ready, *end, f"Open https://{host}"])
        assert snapshot() == noop
        expect(setup("--yes", "--no-owner"), 0, [*ready, "Removed the owner login second@example.com.", *end, f"Open https://{host}"])
        assert json.loads(pairing.read_text()) == {"owner": "local", "host": host, "operators": True}
        last = setup("--yes", "--no-operators")
        expect(last, 1, [*ready, "Issue: That would leave no access. Use --off to turn remote access off."])
        assert served.read_bytes() == before
        it.tailnet("--off")
        # Tagged without sf-server, one login and several: it names the flag and stops.
        for names in (["tester@example.com"], ["tester@example.com", "second@example.com"]):
            reset()
            tagged.write_text("tag:example\n")
            logins.write_text("\n".join(names) + "\n")
            stop = setup("--yes")
            listed = ", ".join(sorted(names))
            assert stop[0] == 3 and stop[1][-1] == (f"Issue: This device is tagged: run again with --owner and your "
                                                    f"login, one of: {listed}."), stop
            assert snapshot() == (b"", b"")
        named = setup("--yes", "--owner", "second@example.com")
        expect(named, 0, [*ready, it.uses(443), f"Paired {host} with second@example.com.", cert, *end, f"Open https://{host}"])
        it.tailnet("--off")
        # 443 used by another app: the first free port from 39443 is chosen, printed and kept.
        reset()
        taken = {"TCP": {"443": {"HTTPS": True}},
                 "Web": {f"{host}:443": {"Handlers": {"/": {"Proxy": "http://127.0.0.1:3000"}}}}}
        served.write_text(json.dumps(taken, indent=2, sort_keys=True))
        moved = setup("--yes")
        expect(moved, 0, [*ready, it.uses(39443), f"Paired {host}:39443 with {owner}.", cert, *end,
                          f"Open https://{host}:39443"])
        kept = setup("--yes")
        expect(kept, 0, [*ready, *end, f"Open https://{host}:39443"])
        it.tailnet("--off")
        assert json.loads(served.read_text()) == taken
        # Not yet Tailscale's operator: setup's one sudo moment makes this user the operator,
        # so pairing then runs without sudo.
        reset()
        operator.unlink()
        named_op = setup("--yes")
        assert named_op[0] == 0 and named_op[1][-1] == f"Open https://{host}", named_op
        assert f"Tailscale now lets {it.getpass.getuser()} change Serve without sudo." in named_op[1], named_op
        assert it.sudo_calls() == [f"-n {wrapper} set --operator={it.getpass.getuser()}"], "one sudo call"
        it.tailnet("--off")
        # sudo refused in setup's sudo moment: one Issue line, exit 4, nothing paired or routed.
        reset()
        operator.unlink()
        refuse.touch()
        refused = setup("--yes")
        assert refused[0] == 4 and refused[1][-1] == ("Issue: sudo refused (a password is required), so nothing "
                                                      "changed: run setup in a terminal, or run the commands above "
                                                      "yourself."), refused
        assert snapshot() == (b"", b"") and not operator.exists()
        # Refused later, when the route itself needs root (operator setting declined).
        later = setup("--yes", "--no-tailscale-operator")
        assert later[0] == 4 and later[1][-1] == (f"Issue: sudo refused (a password is required), so nothing changed: "
                                                  f"run `sudo tailscale serve --bg {route}` yourself, then run this "
                                                  f"again."), later
        assert snapshot() == (b"", b"")
    finally:
        reset()
        served.unlink(missing_ok=True)
    print("✓ Setup's last step pairs through the real cli tailnet: sf-server with --operators, a user device, "
          "tagged boxes naming --owner, 443 taken, the operator set in one sudo moment, sudo refused with nothing "
          "half paired, the update re-run and --off", flush=True)


if __name__ == "__main__":
    check()
