"""scripts/setup detection and package plans on fake systems.

Each case copies the setup script into a temporary tree and runs it with a
PATH of stub commands and a fake os-release. No root, network or packages.
"""
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]
BASE = ["bash", "env", "sed", "awk", "sort", "head", "cut", "grep", "sha256sum", "cat",
        "mkdir", "dirname", "nproc", "uname", "rm", "date"]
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


def run(*args, os_release="ID=arch", commands=None, display=False, release=False, bwrap="exit 0"):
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
        result = subprocess.run(["bash", "scripts/setup", *args], cwd=tree, env=env, text=True,
                                stdin=subprocess.DEVNULL, capture_output=True, timeout=20)
        sudo = (tmp / "sudo.log").read_text() if (tmp / "sudo.log").exists() else ""
        return result.returncode, (result.stdout + result.stderr).splitlines(), sudo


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
    expect(run("--bogus"), 2, ["Usage: scripts/subfloor setup [--yes] [--host-only|--desktop] [--dry-run]"])
    print("✓ Setup finds missing tools, maps Arch, Debian and Fedora packages, confirms once and never hangs",
          flush=True)


if __name__ == "__main__":
    check()
