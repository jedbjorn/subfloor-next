# Answer as the box account, with a small tool and hardware census.
R="${SF_BOX_ROOT:-}"
H="${HOME:?}"
system=$(uname -s) || exit 1
emit() { printf '%s\t%s\n' "$1" "$2"; }
has() {
    tool_path=$(command -v "$1") || return 1
    case "$system:$tool_path" in
        Darwin:/usr/bin/java)
            "$R/usr/libexec/java_home" >/dev/null 2>&1 ;;
        Darwin:/usr/bin/git|Darwin:/usr/bin/gcc|Darwin:/usr/bin/python3)
            "$R/usr/bin/xcode-select" -p >/dev/null 2>&1 ;;
    esac
}

account=$(id -un) || exit 1
emit access "account=$account"
emit hardware "os=$system"
case "$system" in
    Darwin) memory=$(sysctl -n hw.memsize 2>/dev/null) ;;
    Linux) memory=$(awk '/^MemTotal:/ { printf "%.0f", $2 * 1024 }' "$R/proc/meminfo" 2>/dev/null) ;;
esac
[ -z "${memory:-}" ] || emit hardware "memory_bytes=$memory"
for tool in git tar python3 uv node rustc cargo dotnet java cmake npm gcc docker sudo shellcheck bwrap chromium Xvfb ffmpeg pkg-config; do
    has "$tool" && emit os "tool=$tool"
done

os_release=""
if [ "$system" = Linux ] && [ -r "$R/etc/os-release" ]; then
    os_release=$(. "$R/etc/os-release"; printf 'id=%s like=%s version=%s' "${ID:-}" "${ID_LIKE:-}" "${VERSION_ID:-}")
    emit os "$os_release"
fi
arch=$(uname -m) || exit 1
emit os "arch=$arch"

if [ "${2:-}" = basic ]; then
    emit done ok
    exit 0
fi

# Explicit upkeep also needs the system's package manager and login readiness.
S=""
if [ "${USER:-}" = root ] && [ "$(id -u)" = 0 ]; then
    emit access admin
elif admin=$(sudo -kn /usr/bin/id -u 2>/dev/null) && [ "$admin" = 0 ]; then
    S="sudo -n"
    emit access admin
fi

if [ -w "$H" ] && has git && git --version >/dev/null 2>&1 && tar --version >/dev/null 2>&1; then
    emit access tools
fi

if has pacman; then
    emit os pm=pacman
elif has dpkg-query; then
    emit os pm=apt
elif has rpm; then
    emit os pm=dnf
fi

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

if [ "$system" = Linux ] && has systemctl; then
    emit os init=systemd
    running=$(systemctl list-units --no-legend --no-pager --plain --type=service --state=running 2>/dev/null)
    echo "$running" | awk 'NF { print "unit\t" $1 " running" }'

    systemctl list-unit-files --no-legend --no-pager --plain --state=enabled 2>/dev/null |
        grep -Eq '^tailscaled\.service[[:space:]]+enabled' && emit access startup
    if [ -L "$R/etc/systemd/system/display-manager.service" ] ||
        printf '%s\n' "$running" | grep -Eq '^(display-manager|gdm3?|lightdm|sddm|xdm|lxdm|greetd)\.service '; then
        desktop && emit access desktop
    else
        emit access headless
    fi
elif [ "$system" = Darwin ]; then
    launchctl print system/com.tailscale.tailscaled >/dev/null 2>&1 && emit access startup
    if [ "$(defaults read /Library/Preferences/com.apple.loginwindow autoLoginUser 2>/dev/null)" = "$USER" ] &&
        [ "$(stat -f %Su /dev/console)" = "$USER" ]; then
        emit access desktop
    fi
fi

if [ "${2:-}" = snapshot ]; then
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
        admin_home="$R/root"
        if [ "$(uname -s)" = Darwin ]; then admin_home="$R/var/root"; fi
        for f in $places; do $S test -s "$admin_home/$f" 2>/dev/null && printf '%s\n' "$admin_home/$f"; done | strip
        $S find "$admin_home/.ssh" -maxdepth 1 -type f -name 'id_*' ! -name '*.pub' -size +0 -print 2>/dev/null | strip
    fi
    find "$H" -maxdepth 5 \( -name node_modules -o -name .git -o -path "$H/.cache" \) -prune -o -type f \
        \( -name .env -o -name '.env.*' \) ! -name '.env.example' ! -name '.env.sample' ! -name '.env.template' \
        -size +0 -print 2>/dev/null | strip
fi
emit done ok
