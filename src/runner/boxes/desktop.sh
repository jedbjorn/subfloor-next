# Fixed guest login policy. The authenticated sudo caller is the account.
# Never enable root login, alter PAM, grant groups or create a credential.
desktop() {
    [ -x /usr/bin/python3 ] || exit 70
    result=0
    admin /usr/bin/python3 -IS - "${SF_BOX_ROOT:-}" <<'DESKTOP' || result=$?
import os, pwd, re, stat, subprocess, sys, tempfile, time
from pathlib import Path

if sys.platform != "linux":
    sys.exit(71)
fixture = sys.argv[1]
root = Path(fixture or "/")
uid = os.geteuid()
if fixture:
    if uid == 0 or root != Path(os.environ["SF_BOX_ROOT"]) or root.resolve() != root:
        sys.exit(70)
    user = os.environ["USER"]
    commands = root / "fakebin"
else:
    user = os.environ.get("SUDO_USER", "")
    if uid or not user or os.environ.get("SUDO_UID", "0") == "0":
        sys.exit(70)
    try:
        if str(pwd.getpwnam(user).pw_uid) != os.environ["SUDO_UID"]:
            sys.exit(70)
    except KeyError:
        sys.exit(70)
    commands = root / "usr/bin"
if not re.fullmatch(r"[a-z_][a-z0-9_-]*", user) or user == "root":
    sys.exit(70)

environment = {"PATH": "/usr/bin:/bin", "LC_ALL": "C"}
if fixture:
    environment.update(USER=user, SF_BOX_ROOT=fixture, PATH=str(commands))

def run(command, *args):
    try:
        return subprocess.check_output([commands / command, *args], text=True, timeout=15,
                                       env=environment, stdin=subprocess.DEVNULL, stderr=subprocess.DEVNULL).strip()
    except (OSError, subprocess.SubprocessError):
        sys.exit(71)

unit = run("systemctl", "show", "display-manager.service", "-p", "Id", "--value")
manager = unit.split(".")[0]
if unit not in ("gdm.service", "gdm3.service", "lightdm.service", "sddm.service"):
    sys.exit(71)
run("systemctl", "is-active", "--quiet", unit)
service = ("gdm" if manager == "gdm3" else manager) + "-autologin"

def logged_in(starting=False):
    ready = False
    for row in run("loginctl", "list-sessions", "--no-legend", "--no-pager").splitlines():
        session = row.split()[0]
        if not re.fullmatch(r"[a-zA-Z0-9_-]+", session):
            sys.exit(71)
        facts = run("loginctl", "show-session", session, "-p", "Name", "-p", "Type", "-p", "Class",
                    "-p", "Active", "-p", "Service", "-p", "Remote", "-p", "Display", "-p", "Seat")
        props = dict(line.split("=", 1) for line in facts.splitlines())
        if not props.get("Type") or not props.get("Class"):
            sys.exit(71)
        if props["Class"] == "greeter":
            continue
        if props["Type"] in ("tty", "unspecified") and not props.get("Display") and not props.get("Seat"):
            continue
        if not (props["Type"] in ("x11", "wayland") and props.get("Name") == user
                and props.get("Remote") == "no" and props.get("Service") == service):
            sys.exit(72)
        if props.get("Active") == "yes":
            ready = True
        elif not starting:
            sys.exit(72)
    return ready

if logged_in():
    sys.exit(0)

def trusted(path, kind):
    info = path.lstat()
    return (kind(info.st_mode) and info.st_uid == uid and not info.st_mode & 0o022
            and path.resolve() == path)

etc = root / "etc"
sessions = [p.name for d in ("xsessions", "wayland-sessions")
            for p in (root / "usr/share" / d).glob("*.desktop")
            if trusted(p, stat.S_ISREG) and re.fullmatch(r"[\w.+-]+\.desktop", p.name)]
if not sessions:
    sys.exit(73)
if manager.startswith("gdm"):
    files = [etc / name for name in ("gdm/custom.conf", "gdm3/custom.conf", "gdm3/daemon.conf")]
    paths = [p for p in files if p.exists()]
    if len(paths) > 1 or (not paths and not files[0].parent.is_dir()):
        sys.exit(74)
    path, section = (paths or files)[0], "daemon"
    settings = {"AutomaticLoginEnable": "True", "AutomaticLogin": user}
elif manager == "lightdm":
    path, section = etc / "lightdm/lightdm.conf", "Seat:seat0"
    settings = {"autologin-user": user, "autologin-user-timeout": "0"}
else:
    path, section = etc / "sddm.conf", "Autologin"
    settings = {"User": user}

def configure():
    if not trusted(path.parent, stat.S_ISDIR) or path.is_symlink():
        sys.exit(74)
    exists = path.exists()
    if exists and (not trusted(path, stat.S_ISREG) or path.stat().st_nlink != 1):
        sys.exit(74)
    original = path.read_text() if exists else ""
    lines = original.splitlines(keepends=True)
    if lines and not lines[-1].endswith("\n"):
        lines[-1] += "\n"
    # Keep comments, unrelated sections and startup settings intact.
    headers = [i for i, line in enumerate(lines) if line.lstrip().startswith("[")]
    matches = [i for i in headers if lines[i].strip() == "[" + section + "]"]
    if len(matches) > 1:
        sys.exit(74)
    if not matches:
        lines.append("\n[" + section + "]\n")
    start = matches[0] + 1 if matches else len(lines)
    stop = next((i for i in headers if i >= start), len(lines))
    if manager == "sddm":
        selected = [s.split("=", 1)[1].strip() for s in lines[start:stop] if re.match(r"\s*Session\s*=", s)]
        if len(selected) == 1 and (selected[0] in sessions or selected[0] + ".desktop" in sessions):
            pass
        elif len(sessions) == 1 and not any(selected):
            settings["Session"] = sessions[0]
        else:
            sys.exit(73)
    keep = [line for line in lines[start:stop] if line.partition("=")[0].strip() not in settings]
    lines[start:stop] = [f"{key}={value}\n" for key, value in settings.items()] + keep
    updated = "".join(lines)
    if updated == original or logged_in():
        return
    with tempfile.NamedTemporaryFile(dir=path.parent, mode="w", delete=False) as out:
        temporary = Path(out.name)
        try:
            if exists:
                info = path.stat()
                os.fchown(out.fileno(), uid, info.st_gid)
                os.fchmod(out.fileno(), stat.S_IMODE(info.st_mode))
            out.write(updated)
            out.flush()
            os.replace(temporary, path)
        finally:
            temporary.unlink(missing_ok=True)

try:
    configure()
except (OSError, UnicodeError):
    sys.exit(74)
if not logged_in():
    run("systemctl", "try-restart", "--no-block", unit)
    for _ in range(60):
        time.sleep(0.5)
        if logged_in(starting=True):
            break
    else:
        sys.exit(75)
DESKTOP
    case "$result" in
        0) ;;
        7[0-5]) exit "$result" ;;
        *) exit 70 ;;
    esac
}
