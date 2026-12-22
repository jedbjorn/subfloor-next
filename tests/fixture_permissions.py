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


def shell_report(request):
    """PERM_SH <script> PERM_SH_END: what the turn's own shell can really do."""
    import subprocess
    script = request.split("PERM_SH ", 1)[1].split(" PERM_SH_END", 1)[0]
    done = subprocess.run(["/bin/sh", "-c", script], capture_output=True, text=True, timeout=30)
    return " Shell " + "; ".join(done.stdout.split("\n")).strip("; ") + "."
