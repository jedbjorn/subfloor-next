"""Confirm the dedicated guest account and its command children are idle."""

from pathlib import Path
import sys


def status(process):
    fields = dict(
        line.split(":", 1)
        for line in (process / "status").read_text().splitlines()
        if ":" in line
    )
    return (
        int(fields["PPid"]),
        set(map(int, fields["Uid"].split())),
        fields["State"].split()[0],
        fields.get("Kthread", "").strip() == "1",
    )


def login_manager(process, account):
    # Tailscale SSH can start this user manager and its PAM helper as a
    # side effect of the probe. Their user units have different cgroups.
    scope = f"0::/user.slice/user-{account}.slice/user@{account}.service/init.scope"
    if (process / "cgroup").read_text().splitlines() != [scope]:
        return False
    name = (process / "comm").read_text().strip()
    executable = (process / "exe").readlink()
    return (name, str(executable)) in {
        ("systemd", "/usr/lib/systemd/systemd"),
        ("(sd-pam)", "/usr/lib/systemd/systemd-executor"),
    }


def check(proc, account):
    # Exclude only the probe and its own SSH chain by PID. Other sessions,
    # including a second SSH shell for the same account, must stay visible.
    process = proc / "self"
    ancestors = {int(process.resolve().name)}
    parent, uids, _, _ = status(process)
    if uids != {0} or account == 0:
        return False
    while parent:
        if parent in ancestors:
            return False
        ancestors.add(parent)
        parent, _, _, _ = status(proc / str(parent))

    for process in proc.iterdir():
        if not process.name.isascii() or not process.name.isdecimal():
            continue
        if int(process.name) in ancestors:
            continue
        try:
            _, uids, state, kernel = status(process)
            # Kernel threads have no userspace context to read. Zombies
            # have stopped and cannot carry on or start further work.
            if kernel or state == "Z":
                continue
            belongs = account in uids or int((process / "loginuid").read_text()) == account
            if belongs and not login_manager(process, account):
                return False
            # The remote command guard gives its children an SF_COMMAND
            # marker. Check privileged descendants as well as account PIDs.
            if any(value.startswith(b"SF_COMMAND=")
                   for value in (process / "environ").read_bytes().split(b"\0")):
                return False
        except (FileNotFoundError, ProcessLookupError):
            if process.exists():
                return False
    return True


try:
    if check(Path(sys.argv[2]), int(sys.argv[1])):
        print("quiescent")
except (OSError, ValueError, KeyError, IndexError):
    pass
