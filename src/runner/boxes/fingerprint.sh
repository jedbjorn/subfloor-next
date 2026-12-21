# Subfloor test box fingerprint. Sent on stdin to `sh -s` as the box account.
# Prints one "category<TAB>item" line per observation. It lists names, sizes,
# times and locations only. It never prints file contents or secret values.
# SF_BOX_ROOT is unset on a real box; the integration fixture sets it.
R="${SF_BOX_ROOT:-}"
H="${HOME:-/nonexistent}"
emit() { printf '%s\t%s\n' "$1" "$2"; }
S=""
if [ "$(id -u)" != 0 ]; then
    if sudo -n true 2>/dev/null; then S="sudo -n"; else emit limit sudo; fi
fi
has() { command -v "$1" >/dev/null 2>&1; }
tag() { awk -v c="$1" 'NF { print c "\t" $0 }'; }

if [ -r "$R/etc/os-release" ]; then
    (. "$R/etc/os-release"; emit os "id=${ID:-} like=${ID_LIKE:-} version=${VERSION_ID:-}")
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

if has systemctl; then
    emit os init=systemd
    systemctl list-unit-files --no-legend --no-pager --plain --state=enabled 2>/dev/null \
        | awk 'NF { print "unit\t" $1 " enabled" }'
    systemctl list-units --no-legend --no-pager --plain --type=service --state=running 2>/dev/null \
        | awk 'NF { print "unit\t" $1 " running" }'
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
    "$@" ps -a --format '{{.Names}} {{.Image}}' 2>/dev/null | tag container
    "$@" images --format '{{.Repository}}:{{.Tag}} {{.ID}}' 2>/dev/null | tag image
    "$@" volume ls -q 2>/dev/null | tag volume
}
if has docker; then engine $S docker; fi
if has podman; then engine podman; [ -z "$S" ] || engine $S podman; fi

# One digest per entry directly under each watched root: entry count, total
# file size and summed file modification time. Cheap, and any add, remove or
# edit shows. Directory sizes and times change without a net change; zero them.
digest() {
    root="$1"
    [ -d "$root" ] || return 0
    $S find "$root" -xdev -path "$H/.cache" -prune -o -printf '%y %s %T@ %p\n' 2>/dev/null \
        | awk -v root="$root" -v r="$R" '
            { size = $2; mt = $3; p = substr($0, length($1) + length($2) + length($3) + 4)
              if (p == root) next
              if ($1 == "d") { size = 0; mt = 0 }
              rel = substr(p, length(root) + 2); slash = index(rel, "/")
              key = root "/" (slash ? substr(rel, 1, slash - 1) : rel)
              n[key]++; s[key] += size; m[key] += int(mt) }
            END { for (k in n) { kk = k; if (r != "" && index(kk, r) == 1) kk = substr(kk, length(r) + 1)
                  printf "path\t%s %.0f %.0f %.0f\n", kk, n[k], s[k], m[k] } }'
}
for root in "$R/etc" "$R/opt" "$R/usr/local" "$R/srv" "$H"; do digest "$root"; done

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
    for f in $places; do $S test -s "$R/root/$f" 2>/dev/null && printf '%s\n' "$R/root/$f"; done | strip
    $S find "$R/root/.ssh" -maxdepth 1 -type f -name 'id_*' ! -name '*.pub' -size +0 -print 2>/dev/null | strip
fi
find "$H" -maxdepth 5 \( -name node_modules -o -name .git -o -path "$H/.cache" \) -prune -o -type f \
    \( -name .env -o -name '.env.*' \) ! -name '.env.example' ! -name '.env.sample' ! -name '.env.template' \
    -size +0 -print 2>/dev/null | strip
emit done ok
