# Subfloor test box fingerprint. Sent on stdin to `sh -s` as the box account.
# Prints one "category<TAB>item" line per observation. It lists names, sizes,
# times, locations and setting digests only. It never prints file contents or secret values.
# SF_BOX_ROOT is unset on a real box; the integration fixture sets it.
R="${SF_BOX_ROOT:-}"
H="${HOME:-/nonexistent}"
emit() { printf '%s\t%s\n' "$1" "$2"; }
S=""
if [ "${USER:-}" = root ] && [ "$(id -u)" = 0 ]; then
    emit access admin
elif admin=$(sudo -kn /usr/bin/id -u 2>/dev/null) && [ "$admin" = 0 ]; then
    S="sudo -n"
    emit access admin
else
    emit limit sudo
fi
has() { command -v "$1" >/dev/null 2>&1; }
tag() { awk -v c="$1" 'NF { print c "\t" $0 }'; }

if [ -w "$H" ] && git --version >/dev/null 2>&1 && tar --version >/dev/null 2>&1; then
    emit access tools
fi
for tool in git python3 node cargo dotnet java cmake npm gcc docker sudo; do
    has "$tool" && emit os "tool=$tool"
done

os_release=""
if [ -r "$R/etc/os-release" ]; then
    os_release=$(. "$R/etc/os-release"; printf 'id=%s like=%s version=%s' "${ID:-}" "${ID_LIKE:-}" "${VERSION_ID:-}")
    emit os "$os_release"
fi
emit os "arch=$(uname -m)"
emit os "home=${H#"$R"}"

if has pacman; then
    emit os pm=pacman; pacman -Q 2>/dev/null | tag pkg
elif has dpkg-query; then
    emit os pm=apt; dpkg-query -W -f '${Package} ${Version}\n' 2>/dev/null | tag pkg
elif has rpm; then
    emit os pm=dnf; rpm -qa --qf '%{NAME} %{VERSION}-%{RELEASE}.%{ARCH}\n' 2>/dev/null | sort | tag pkg
else
    emit limit packages
fi

# Seconds since the boot. What only runs then is no finding yet.
uptime=$(sed 's/[. ].*//' "$R/proc/uptime" 2>/dev/null)
[ -z "$uptime" ] || emit uptime "$uptime"

# Of the running services, those the system starts on demand: for a bus name or
# a socket or timer, with files from its own folder only. Names the
# packages those are from.
on_demand() {
    systemctl show $(printf '%s\n' "$running" | awk '{ print $1 }') -p Id -p FragmentPath \
        -p DropInPaths -p UnitFileState -p TriggeredBy -p BusName 2>/dev/null |
        enabled="$enabled" awk '
            BEGIN { RS = ""; FS = "\n"; n = split(ENVIRON["enabled"], rows, "\n")
                    for (i = 1; i <= n; i++) { split(rows[i], row, " "); on[row[1]] = 1 } }
            { split("", v); for (i = 1; i <= NF; i++) { at = index($i, "="); v[substr($i, 1, at - 1)] = substr($i, at + 1) }
              demand = v["UnitFileState"] ~ /^(static|indirect)$/ && v["BusName"] v["TriggeredBy"] != ""
              n = split(v["TriggeredBy"], by, " "); for (i = 1; i <= n; i++) if (by[i] in on) demand = 1
              files = v["FragmentPath"] " " v["DropInPaths"]
              other = files; gsub(/(\/usr)?\/lib\/systemd\/system\/[^ ]+/, "", other)
              if (demand && v["Id"] != "" && v["FragmentPath"] != "" && other !~ /[^ ]/) print v["Id"], files }' |
        while read -r unit files; do
            packages=""
            for file in $files; do
                if has pacman; then from=$(pacman -Qqo "$file" 2>/dev/null)
                elif has dpkg-query; then
                    from=$(dpkg-query -S "$file" 2>/dev/null || dpkg-query -S "${file#/usr}" 2>/dev/null)
                    from=${from%%:*}
                else from=$(rpm -qf --qf '%{NAME}' "$file" 2>/dev/null) || from=""; fi
                [ -n "$from" ] || continue 2
                packages="$packages $from"
            done
            emit demand "$unit$packages"
        done
}

# A graphical login must be this account's actual auto-login session,
# not just a running display manager or a successful SSH command.
desktop() {
    session=$(loginctl show-user "$USER" -p Display --value 2>/dev/null)
    [ -n "$session" ] || return 1
    properties=$(loginctl show-session "$session" -p Type -p Service -p Active 2>/dev/null) || return 1
    echo "$properties" | grep -qx 'Active=yes' &&
    echo "$properties" | grep -Eq '^Type=(x11|wayland)$' &&
    echo "$properties" | grep -Eq '^Service=(gdm|lightdm|sddm)-autologin$'
}

if has systemctl; then
    init=systemd
    emit os init=systemd
    enabled=$(systemctl list-unit-files --no-legend --no-pager --plain --state=enabled 2>/dev/null) || exit 1
    running=$(systemctl list-units --no-legend --no-pager --plain --type=service --state=running 2>/dev/null) || exit 1
    echo "$enabled" | awk 'NF { print "unit\t" $1 " enabled" }'
    echo "$running" | awk 'NF { print "unit\t" $1 " running" }'
    on_demand
    # A user service can survive the end of the command that started it.
    runtime="$R/run/user/$(id -u)"
    if [ -S "$runtime/bus" ]; then
        services=$(XDG_RUNTIME_DIR="$runtime" systemctl --user list-units --no-legend --no-pager --plain --type=service --state=running 2>/dev/null) || exit 1
        echo "$services" | awk 'NF { print "unit\tuser " $1 " running" }'
    fi
    echo "$enabled" | grep -Eq '^tailscaled\.service[[:space:]]+enabled' && emit access startup
    if [ -L "$R/etc/systemd/system/display-manager.service" ] ||
        printf '%s\n' "$enabled" "$running" | grep -Eq '^(display-manager|gdm3?|lightdm|sddm|xdm|lxdm|greetd)\.service '; then
        # The automatic login comes some time after the first SSH session.
        until desktop && emit access desktop || [ "${uptime:-90}" -ge 90 ]; do
            sleep 3; uptime=$((uptime + 3))
        done
    else
        emit access headless
    fi
elif [ "$(uname -s)" = Darwin ]; then
    launchctl print system/com.tailscale.tailscaled >/dev/null 2>&1 && emit access startup
    if [ "$(defaults read /Library/Preferences/com.apple.loginwindow autoLoginUser 2>/dev/null)" = "$USER" ] &&
        [ "$(stat -f %Su /dev/console)" = "$USER" ]; then
        emit access desktop
    fi
else
    emit limit units
fi

awk -F: 'NF { print "user\t" $1 " " $3 " " $7 }' "$R/etc/passwd" 2>/dev/null
awk -F: 'NF { print "group\t" $1 ":" $4 }' "$R/etc/group" 2>/dev/null

# Listening TCP sockets with the owning program, never a process ID.
# tailscaled's own peer ports move on restart and are excluded.
if has ss; then
    $S ss -Hltnp 2>/dev/null | awk '
        /"tailscaled"/ || $4 ~ /%tailscale/ { next }
        NF { p = ""; if (match($0, /users:\(\("[^"]*"/)) p = substr($0, RSTART + 9, RLENGTH - 10)
             print "port\ttcp " $4 (p == "" ? "" : " " p) }'
else
    emit limit ports
fi

if has tailscale; then
    serve=$(tailscale serve status --json 2>/dev/null | tr -d ' \t\r\n')
    case "$serve" in ""|"{}"|"null") ;; *) emit serve "$serve" ;; esac
fi

crontab -l 2>/dev/null | awk '!/^[ \t]*#/ && NF { print "cron\t" $0 }'
for d in "$R/var/spool/cron" "$R/var/spool/cron/crontabs"; do
    [ -d "$d" ] || continue
    $S find "$d" -maxdepth 1 -type f -exec cksum {} + 2>/dev/null \
        | awk -v r="$R" '{ p = $3; if (r != "" && index(p, r) == 1) p = substr(p, length(r) + 1); print "cron\tspool " p " " $1 " " $2 }'
done

engine() {
    kind=$1; shift
    "$@" ps -a --no-trunc --format '{{.ID}} {{.Names}} {{.Image}}' 2>/dev/null |
        awk -v kind="$kind" 'NF >= 3 {
            print "container\t" $2 " " $3
            print "container-id\t" kind " " $1 " " $2 " " $3
        }'
    "$@" images --format '{{.Repository}}:{{.Tag}} {{.ID}}' 2>/dev/null | tag image
    "$@" volume ls -q 2>/dev/null | tag volume
}
if has docker; then engine docker $S docker; fi
if has podman; then engine user-podman podman; [ -z "$S" ] || engine podman $S podman; fi

# Ordinary settings can be restored byte for byte, but not ctime. Hash
# them as the account, not root. For sign-in locations, links and unrelated
# files use only metadata; no file contents leave the guest.
settings() {
    python3 -IS - "$H/.config" <<'SETTINGS'
import hashlib, os, re, stat, sys

def failed(error):
    raise error

def evidence(relative, parent, name, info):
    if stat.S_ISDIR(info.st_mode):
        return b""
    # Match the configuration format, not a particular application's basename.
    setting = name.lower().endswith((".conf", ".cfg", ".ini", ".prefs", ".json", ".jsonc",
                                     ".toml", ".yaml", ".yml", ".xml", ".properties",
                                     "setting", "settings", "preference", "preferences"))
    private = re.search(r"auth|credential|secret|passw|token|key|login|session|account|cookie|(^|/)(id_|\.)"
                        r"|^(gh|gcloud|docker|kube|subfloor-next)/", relative, re.I)
    if private or not stat.S_ISREG(info.st_mode) or info.st_nlink != 1 or ("." in name and not setting):
        return str((info.st_size, info.st_ctime_ns)).encode()
    fd = os.open(name, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK, dir_fd=parent)
    with os.fdopen(fd, "rb") as file:
        if not os.path.samestat(info, os.fstat(fd)):
            sys.exit(1)
        digest = hashlib.sha256()
        for block in iter(lambda: file.read(65536), b""):
            digest.update(block)
        return digest.digest()

root = sys.argv[1]
info = os.lstat(root)
summary = hashlib.sha256(str((info.st_mode, info.st_uid, info.st_gid)).encode())
included = False
for path, dirs, files, parent in os.fwalk(root, onerror=failed):
    dirs.sort()
    for name in sorted(dirs + files):
        relative = os.path.relpath(os.path.join(path, name), root)
        info = os.stat(name, dir_fd=parent, follow_symlinks=False)
        # A first runner check may create these parents too. Still walk
        # every child, including unexpected contents in either directory.
        if (relative == "subfloor-next" and stat.S_ISDIR(info.st_mode)
                and set(os.listdir(os.path.join(path, name))) <= {"drive-workspaces", "runner.lock"}):
            continue
        if relative == "subfloor-next/drive-workspaces" and stat.S_ISDIR(info.st_mode):
            continue
        if relative == "subfloor-next/runner.lock" and stat.S_ISREG(info.st_mode) and not info.st_size:
            continue
        included = True
        summary.update(os.fsencode(relative) + b"\0")
        summary.update(str((info.st_mode, info.st_uid, info.st_gid)).encode())
        summary.update(evidence(relative, parent, name, info))
print(summary.hexdigest() if included else "empty")
SETTINGS
}

# Collect Ubuntu evidence from the same walk as the ordinary fingerprint.
# A legacy fingerprint has no evidence to compare, and cannot use it.
ubuntu=""
boot=""
fwupd=""
case "$os_release" in
    "id=ubuntu "*)
        if [ "$(uname -s)" = Linux ] && [ "${init:-}" = systemd ] &&
            { [ -n "$S" ] || [ "$(id -u)" = 0 ]; } && has dpkg-query; then
            ubuntu=1
            boot=$(cat "$R/proc/sys/kernel/random/boot_id" 2>/dev/null | tr -d '-')
            if ! printf '%s\n' "$boot" | grep -Eq '^[0-9a-f]{32}$'; then boot=""; fi
            # The packaged system service uses private temporary directories.
            if dpkg-query -W -f='${db:Status-Status}\n' fwupd 2>/dev/null | grep -qx installed &&
                properties=$(systemctl show fwupd.service -p FragmentPath -p DropInPaths -p PrivateTmp 2>/dev/null) &&
                printf '%s\n' "$properties" | grep -Eq '^FragmentPath=/(usr/)?lib/systemd/system/fwupd\.service$' &&
                printf '%s\n' "$properties" | grep -qx 'DropInPaths=' &&
                printf '%s\n' "$properties" | grep -qx 'PrivateTmp=yes'; then
                fwupd=1
                emit ubuntu-proof fwupd
            fi
            emit ubuntu-proof v2
        fi
        ;;
esac

# Bind the stock man-db tag bytes to the inode, change time and parents
# seen by the metadata walk. The probe never runs as root or follows links.
man_tags() {
    /usr/bin/python3 -IS - "${R:-/}" <<'MAN_TAGS'
from contextlib import ExitStack
from hashlib import sha256
import os, stat, sys

DIRECTORY = os.O_DIRECTORY | os.O_NOFOLLOW
TAG = "CACHEDIR.TAG"
DIGEST = "8b55d7cbbc76e617005d85c23c06a52019a10c6a622a0a43287c198b6f6f2100"
LOCALES = "cs da de es fi fr hr hu id it ja ko nl pl pt pt_BR ro ru sl sr sv tr uk zh_CN zh_TW".split()


def descriptor(stack, name, flags, parent=None):
    fd = os.open(name, flags, dir_fd=parent)
    stack.callback(os.close, fd)
    return fd


def tag_receipt(parent, device):
    with ExitStack() as stack:
        # O_PATH pins the node so a swap cannot turn a tag read into an
        # open on a symlink, FIFO or device.
        node = descriptor(stack, TAG, os.O_PATH | os.O_NOFOLLOW, parent)
        info = os.fstat(node)
        if (info.st_dev != device or info.st_nlink != 1 or info.st_size != 190
                or info.st_mode != (stat.S_IFREG | 0o644)):
            return None
        fd = descriptor(stack, f"/proc/self/fd/{node}", os.O_RDONLY)
        content = os.read(fd, 191)
        end = os.fstat(fd)
        if end.st_ctime_ns != info.st_ctime_ns or sha256(content).hexdigest() != DIGEST:
            return None
        seconds, nanos = divmod(info.st_ctime_ns, 1_000_000_000)
        return f"{device} {info.st_ino} {seconds}.{nanos:09d}0"


if os.geteuid() == 0:
    sys.exit(0)

try:
    with ExitStack() as chain:
        root = descriptor(chain, sys.argv[1], DIRECTORY)
        var = descriptor(chain, "var", DIRECTORY, root)
        cache = descriptor(chain, "cache", DIRECTORY, var)
        man = descriptor(chain, "man", DIRECTORY, cache)
        cache_info, man_info = map(os.fstat, (cache, man))
        if cache_info.st_dev != man_info.st_dev:
            sys.exit(0)
        for locale in ["", *LOCALES]:
            try:
                with ExitStack() as folder:
                    parent = descriptor(folder, locale, DIRECTORY, man) if locale else man
                    parent_info = os.fstat(parent)
                    if parent_info.st_dev != cache_info.st_dev:
                        continue
                    receipt = tag_receipt(parent, cache_info.st_dev)
                    if receipt:
                        name = f"man/{locale}/{TAG}" if locale else f"man/{TAG}"
                        sys.stdout.write(f"man-tag {receipt} {cache_info.st_ino} {man_info.st_ino} "
                                         f"{parent_info.st_ino} {name}\0")
            except OSError:
                continue
except OSError:
    pass
MAN_TAGS
}

# One metadata digest per entry under each watched root. Never accept a
# partial walk (including an unsupported find) as an empty inventory.
walk() {
    if [ "$(uname -s)" = Darwin ]; then
        $S find -H "$1" -xdev -exec stat -f '%Sp %z %Fc %N' {} +
    else
        $S find "$1" -xdev -printf '%M:%U:%G:%n %s %C@ %D %i %p\0'
    fi
}
digest() {
    root="$1"
    [ -d "$root" ] || return 0
    config=""
    if [ "$root" = "$H" ] && [ -d "$H/.config" ] && has python3; then
        [ ! -L "$H/.config" ] || return 1
        config=$(settings) || return 1
    fi
    linux=""
    [ "$(uname -s)" = Darwin ] || linux=1
    {
        if [ -n "$ubuntu" ] && [ "$root" = "$R/var/cache" ]; then man_tags; fi
        walk "$root" && { [ -z "$linux" ] && echo complete || printf 'complete\0'; }
    } 2>/dev/null \
        | awk -v root="$root" -v r="$R" -v h="$H" -v config="$config" -v linux="$linux" \
              -v ubuntu="$ubuntu" -v boot="$boot" -v fwupd="$fwupd" '
            BEGIN { if (linux) RS = "\0" }
            function directory(name, mode) {
                return proof_mode[name] ~ ("^" mode ":0:0:[0-9]+$") &&
                    proof_dev[name] == root_dev
            }
            function tracking(top) {
                return ubuntu && ((root == r "/var/cache" && top ~ /^(apt|fwupd|man|motd-news|swcatalog)$/) ||
                    (root == r "/var/lib" && top ~ /^(PackageKit|apt|fwupd|logrotate|systemd|ubuntu-advantage)$/) ||
                    ((root == r "/tmp" || root == r "/var/tmp") &&
                     top ~ /^systemd-private-.*-fwupd[.]service-/))
            }
            function parents_safe(name, parent) {
                if (!directory("", "drwxr-xr-x")) return 0
                parent = name
                while (sub(/\/[^/]+$/, "", parent)) {
                    if (!directory(parent, "drwxr-xr-x")) return 0
                }
                return 1
            }
            function existing_stamp(name) {
                return name == "systemd/timers/stamp-fstrim.timer" ||
                    name == "systemd/timers/stamp-apt-daily-upgrade.timer" ||
                    name == "systemd/timers/stamp-man-db.timer" ||
                    name == "systemd/timers/stamp-e2scrub_all.timer" ||
                    name == "systemd/timers/stamp-update-notifier-motd.timer" ||
                    name == "apt/periodic/upgrade-stamp" ||
                    name == "apt/periodic/unattended-upgrades-stamp"
            }
            function stock_man_tag(name, mode, size, parent, receipt) {
                if (mode != "-rw-r--r--:6:12:1" || size != 190 ||
                    !directory("", "drwxr-xr-x") ||
                    proof_mode["man"] !~ /^drwxr-xr-x:6:12:[0-9]+$/) return 0
                parent = name; sub(/\/CACHEDIR[.]TAG$/, "", parent)
                if (proof_mode[parent] !~ /^drwxr-xr-x:6:12:[0-9]+$/ ||
                    proof_dev[parent] != root_dev || proof_dev["man"] != root_dev) return 0
                receipt = proof_dev[name] " " proof_inode[name] " " proof_time[name] " " \
                    proof_inode[""] " " proof_inode["man"] " " proof_inode[parent]
                return (name in man_receipts) && man_receipts[name] == receipt
            }
            function safe_record(name, mode, size) {
                if (root == r "/var/cache" && name ~ /^man\/(.*\/)?CACHEDIR[.]TAG$/) {
                    return stock_man_tag(name, mode, size)
                }
                if (proof_dev[name] != root_dev || !parents_safe(name)) return 0
                if (root == r "/var/cache" && mode == "-rw-r--r--:0:0:1") {
                    if (name == "fwupd/devices.json") return size == 0
                    if (name == "fwupd/metadata.xmlb") return fwupd && size > 0
                    return size > 0 && ((name == "motd-news" && size <= 4096) ||
                        name ~ /^apt\/(pkgcache|srcpkgcache)[.]bin$/ ||
                        name ~ /^swcatalog\/cache\/C-(os-catalog|local-metainfo)[.]xb$/)
                }
                if (root != r "/var/lib") return 0
                if (name == "logrotate/status") return mode == "-rw-r-----:0:0:1" && size > 0
                if (mode != "-rw-r--r--:0:0:1") return 0
                if (name == "PackageKit/transactions.db") return size > 0
                if (name ~ /^fwupd\/metadata\/lvfs\/firmware[.]xml[.]zst([.]jcat)?$/) {
                    return fwupd && size > 0
                }
                if (existing_stamp(name)) return size == 0
                if (name == "apt/daily_lock" || name ~ /^apt\/periodic\/(update-success|update|download-upgradeable)-stamp$/ ||
                    name ~ /^systemd\/timers\/stamp-(dpkg-db-backup|fwupd-refresh|apt-daily|logrotate|motd-news)[.]timer$/) {
                    return size == 0
                }
                return size > 0 && name ~ /^(ubuntu-advantage\/apt-esm\/var\/lib\/)?apt\/lists\/(security[.]ubuntu[.]com_ubuntu|([a-z0-9-]+[.])?archive[.]ubuntu[.]com_ubuntu|ports[.]ubuntu[.]com_ubuntu-ports|esm[.]ubuntu[.]com_(apps|infra)_ubuntu|pkgs[.]tailscale[.]com_stable_ubuntu)_dists_[a-z0-9-]+_(InRelease|[a-z]+_dep11_Components-amd64[.]yml[.]gz)$/
            }
            function proof(name, top, dir_mode, scope, safe) {
                scope = root_path "/" top
                if (root == r "/tmp" || root == r "/var/tmp") {
                    safe = fwupd && boot != "" && top ~ ("^systemd-private-" boot "-fwupd[.]service-[A-Za-z0-9]{6}$") &&
                        directory("", "drwxrwxrwt") && directory(top, "drwx------") &&
                        directory(top "/tmp", "drwxrwxrwt") && proof_count[top] == 2
                } else {
                    safe = safe_record(name, proof_mode[name], proof_size[name])
                }
                if (safe) {
                    printf "ubuntu-proof\tsafe\t%s\n", scope
                    # Active cache data may refresh in place. Only some
                    # empty stamps and the empty fwupd trees can come and go.
                    if (proof_size[name] > 0 || existing_stamp(name)) {
                        printf "ubuntu-proof\tentry\t%s\t%s\t%s %s\n",
                            scope, name, proof_mode[name], proof_dev[name]
                    }
                    return
                }
                # Keep every other name and its metadata. Directory size,
                # time and link count also move when a child is replaced.
                dir_mode = proof_mode[name]
                if (dir_mode ~ /^d/) sub(/:[0-9]+$/, "", dir_mode)
                printf "ubuntu-proof\tentry\t%s\t%s\t%s %s %s %s\n", scope, name,
                    dir_mode, proof_size[name], proof_time[name], proof_dev[name]
            }
            $0 == "complete" { complete=1; next }
            $1 == "man-tag" {
                man_receipts[$8] = $2 " " $3 " " $4 " " $5 " " $6 " " $7
                next
            }
            { size = $2; mt = $3; p = substr($0, length($1) + length($2) + length($3) + 4)
              if (linux) { dev = $4; inode = $5; p = substr(p, length(dev) + length(inode) + 3) }
              if (p == root) {
                  root_dev = dev; proof_dev[""] = dev; proof_mode[""] = $1; proof_inode[""] = inode
                  next
              }
              # The host parks the project checkout with its compiled code here
              # between loans, and takes it away before another project.
              if ($1 ~ /^d/ && p == h "/.cache/subfloor/kept") next
              if (index(p, h "/.cache/subfloor/kept/") == 1) {
                  parked = substr(p, length(h) + 23); sub(/\/.*/, "", parked)
                  if (length(parked) == 12 && parked !~ /[^0-9a-f]/) next
              }
              if (index(p, root "/") != 1 || (linux && p ~ /[[:cntrl:]]/)) { invalid=1; next }
              if (config == "empty" && p == h "/.config") next
              if (config != "" && index(p, h "/.config/") == 1) next
              if ($1 ~ /^d/ && (p == h "/.cache" || p == h "/.cache/subfloor" ||
                  p == h "/.config/subfloor-next/drive-workspaces")) next
              if ($1 ~ /^-/ && size == 0 && p == h "/.config/subfloor-next/runner.lock") next
              if ($1 ~ /^d/) { size = 0; mt = 0 }
              rel = substr(p, length(root) + 2); slash = index(rel, "/")
              top = slash ? substr(rel, 1, slash - 1) : rel
              key = root "/" top
              # On every distro systemd touches empty stamps when timers run.
              # Ignore only the time, in both the digest and Ubuntu evidence.
              if ((root == r "/var/cache" && rel == "fwupd") ||
                  (root == r "/var/lib" && (rel == "systemd" || rel == "systemd/timers"))) {
                  parents[key] = parents[key] ":" $1
                  safe[rel] = ($1 ~ /^drwx[r-]-[x-][r-]-[x-]:0:0:/)
              }
              if ($1 == "-rw-r--r--:0:0:1" && !size &&
                  ((safe["fwupd"] && rel == "fwupd/devices.json") ||
                   (safe["systemd"] && safe["systemd/timers"] && rel ~ /^systemd\/timers\/stamp-[^/]+[.]timer$/))) mt = 0
              # Keep the existing fwupd mode and parent suffix.
              if ((root == r "/var/cache" && rel == "fwupd/devices.json") ||
                  (root == r "/var/lib" && rel == "systemd/timers/stamp-fwupd-refresh.timer")) {
                  stamp[key] = parents[key] ":" $1
              }
              if (tracking(top) && !(root == r "/var/lib" && $1 ~ /^-/ && rel == "systemd/timesync/clock" && !size)) {
                  proof_count[top]++
                  proof_top[rel] = top
                  proof_mode[rel] = $1
                  proof_size[rel] = size
                  proof_time[rel] = mt
                  proof_dev[rel] = dev
                  proof_inode[rel] = inode
              }
              # Split package records from application data. A package
              # change never excuses other files in the same directory.
              if (root == r "/var/lib") {
                  # Each real SSH session can rotate these two transport
                  # logs. The empty time sync stamp moves even when idle.
                  # Keep state, configuration and every other entry visible.
                  if ($1 ~ /^-/ && rel ~ /^tailscale\/tailscaled\.log[12]\.txt$/) next
                  if ($1 ~ /^-/ && rel == "systemd/timesync/clock" && !size) next
                  if (rel ~ /^pacman\/local\/[^/]+(\/(desc|files|mtree|install|changelog))?$/) {
                      key = p; sub(/\/(desc|files|mtree|install|changelog)$/, "", key)
                  }
                  if (rel ~ /^dpkg\/info\/[^/]+\.(list|md5sums|conffiles|preinst|postinst|prerm|postrm|triggers|symbols|shlibs)$/) {
                      key = p; sub(/(:[^/.]+)?\.[^.]+$/, "", key)
                  }
                  if (rel ~ /^(dpkg\/status-?|rpm\/rpmdb\.sqlite(-wal|-shm)?)$/) key = p
              }
              n[key]++; s[key] += size; m[key] += int(mt); frac[key] += substr(mt, index(mt,".")+1, 9)+0 }
            END { if (!complete || invalid) exit 1
                  root_path = substr(root, length(r) + 1)
                  if (ubuntu && root_dev != "" && root_path ~ /^\/(tmp|var\/(tmp|cache|lib))$/) {
                      mode = proof_mode[""]; sub(/:[0-9]+$/, "", mode)
                      printf "ubuntu-proof\troot\t%s\t%s %s\n", root_path, mode, root_dev
                  }
                  for (name in proof_top) proof(name, proof_top[name])
                  for (k in n) { kk = k; if (r != "" && index(kk, r) == 1) kk = substr(kk, length(r) + 1)
                  extra = (k == h "/.config" ? config : stamp[k])
                  printf "path\t%s %.0f %.0f %.0f.%.0f%s\n", kk, n[k], s[k], m[k], frac[k], extra } }'
}
for root in "$R/etc" "$R/opt" "$R/usr/local" "$R/srv" "$R/tmp" "$R/var/tmp" \
            "$R/var/cache" "$R/var/lib" "$R/var/local" "$H"; do
    digest "$root" || exit 1
done

# Credentials by location only: a file exists and is not empty. Values are
# never read. Root's home is checked only where sudo works.
places='.config/gh/hosts.yml .netrc .git-credentials .aws/credentials .config/gcloud/credentials.db
.config/gcloud/application_default_credentials.json .azure/msal_token_cache.json .azure/accessTokens.json
.codex/auth.json .claude/.credentials.json .local/share/opencode/auth.json .config/opencode/auth.json
.ssh/authorized_keys'
strip() { awk -v r="$R" '{ p = $0; if (r != "" && index(p, r) == 1) p = substr(p, length(r) + 1); print "cred\t" p }'; }
for f in $places; do [ -s "$H/$f" ] && printf '%s\n' "$H/$f"; done | strip
find "$H/.ssh" -maxdepth 1 -type f -name 'id_*' ! -name '*.pub' -size +0 -print 2>/dev/null | strip
if [ -n "$S" ] || [ "$(id -u)" = 0 ]; then
    # Privileged commands can also leave caches and application data here.
    # Inventory the whole home for rolling return and shared image capture.
    admin_home="$R/root"
    if [ "$(uname -s)" = Darwin ]; then admin_home="$R/var/root"; fi
    [ ! -L "$admin_home" ] || exit 1
    [ "$admin_home" = "$H" ] || digest "$admin_home" || exit 1
    for f in $places; do $S test -s "$admin_home/$f" 2>/dev/null && printf '%s\n' "$admin_home/$f"; done | strip
    $S find "$admin_home/.ssh" -maxdepth 1 -type f -name 'id_*' ! -name '*.pub' -size +0 -print 2>/dev/null | strip
fi
find "$H" -maxdepth 5 \( -name node_modules -o -name .git -o -path "$H/.cache" \) -prune -o -type f \
    \( -name .env -o -name '.env.*' \) ! -name '.env.example' ! -name '.env.sample' ! -name '.env.template' \
    -size +0 -print 2>/dev/null | strip
emit done ok
