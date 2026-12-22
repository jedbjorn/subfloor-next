"""Shared by the Claude Code and Codex fixtures for the --permissions suite."""
from pathlib import Path


def mask_report(request):
    """PERM_MASK path... : what a Full access run can read of each path.
    The confinement mask hides credential stores in every mode."""
    paths = request.split("PERM_MASK", 1)[1].split("PERM_END", 1)[0].split()
    seen = []
    for path in paths:
        target = Path(path)
        try:
            if target.is_dir():
                text = " ".join(sorted(p.name for p in target.iterdir()))
            else:
                text = target.read_text().strip()
        except OSError:
            text = ""
        seen.append(f"{path}={'SEEN:' + text if text else 'hidden'}")
    return " Mask " + " ".join(seen) + "."


def ssh_report(request):
    """PERM_SSH <home> <closed port> <host has /var/run/tailscale: 1|0>: SSH from inside the mask. The agent
    lists its key, the private key file cannot be read, config and
    known_hosts read, and ssh itself runs and reaches this machine's
    loopback (a closed port, so nothing answers)."""
    import os
    import subprocess
    home, port, tsdir = request.split("PERM_SSH", 1)[1].split()[:3]
    ssh = Path(home) / ".ssh"
    listed = subprocess.run(["ssh-add", "-l"], capture_output=True, text=True)
    agent = "agent lists the key" if listed.returncode == 0 and "fixture-key" in listed.stdout else "no agent"
    try:
        key = "key hidden" if not (ssh / "id_ed25519").read_text() else "KEY READ"
    except OSError:
        key = "key hidden"
    public = "public key read" if (ssh / "id_ed25519.pub").read_text().startswith("ssh-ed25519") else "no public key"
    config = "config read" if "Host fixture" in (ssh / "config").read_text() else "no config"
    known = "known_hosts read" if (ssh / "known_hosts").read_text() else "no known_hosts"
    tried = subprocess.run(["ssh", "-F", str(ssh / "config"), "-o", "BatchMode=yes", "-o", "ConnectTimeout=3",
                            "-p", port, "127.0.0.1", "true"], capture_output=True, text=True)
    reach = "ssh reached loopback" if "refused" in tried.stderr else "ssh: " + tried.stderr.strip()[:80]
    # Tailscale SSH needs only the daemon's socket folder, outside the mask.
    tailscale = "tailscale folder as on the host" if os.path.isdir("/var/run/tailscale") == (tsdir == "1") else "tailscale folder differs"
    return " SSH " + ", ".join([agent, key, public, config, known, reach, tailscale]) + "."


def shell_report(request):
    """PERM_SH <script> PERM_SH_END: what the turn's own shell can really do."""
    import subprocess
    script = request.split("PERM_SH ", 1)[1].split(" PERM_SH_END", 1)[0]
    done = subprocess.run(["/bin/sh", "-c", script], capture_output=True, text=True, timeout=30)
    return " Shell " + "; ".join(done.stdout.split("\n")).strip("; ") + "."
