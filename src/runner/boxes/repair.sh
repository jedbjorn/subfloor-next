# A fixed set of guest operations. Only the host chooses an action. No
# checkout, command text, repository or package name is accepted as input.
set -eu
cd /
PATH=/usr/bin:/bin:/usr/sbin:/sbin
# The isolated guest fixture may only call its own stubs.
if [ -n "${SF_BOX_ROOT:-}" ]; then
    PATH="$SF_BOX_ROOT/fakebin"
fi
export PATH
admin() {
    if [ -z "${SF_BOX_ROOT:-}" ] && [ "$(id -u)" = 0 ]; then
        "$@"
    else
        sudo -n "$@"
    fi
}

pm=
for name in pacman apt-get dnf; do
    if command -v "$name" >/dev/null; then pm=$name; break; fi
done
if [ -z "$pm" ] && [ -z "${SF_BOX_ROOT:-}" ] && [ "$(uname -s)" = Darwin ] && [ "$(id -u)" != 0 ]; then
    for brew in /opt/homebrew/bin/brew /usr/local/bin/brew; do
        if [ -x "$brew" ]; then pm=brew; break; fi
    done
fi
package() {
    case "$pm" in
        pacman) arg=$1 ;;
        apt-get) arg=$2 ;;
        dnf) arg=$3 ;;
        brew) arg=$4 ;;
        *) exit 20 ;;
    esac
    [ "$arg" != - ] || exit 20
    case " $packages " in *" $arg "*) ;; *) packages="$packages $arg" ;; esac
}

packages=
for action in "$@"; do
    case "$action" in
        desktop) desktop ;;
        startup) admin systemctl enable tailscaled.service ;;
        # Only the server can select these fixed operations. A project
        # requesting a tool cannot supply an upkeep action.
        reboot) admin systemd-run --on-active=3s systemctl reboot ;;
        update)
            case "$pm" in
                pacman) admin pacman -Syu --noconfirm ;;
                apt-get)
                    admin apt-get -o APT::Update::Error-Mode=any update
                    admin env DEBIAN_FRONTEND=noninteractive apt-get -y --no-remove -o Dpkg::Options::=--force-confold upgrade ;;
                dnf) admin dnf upgrade -y ;;
                *) exit 20 ;;
            esac ;;
        check-packages)
            case "$pm" in
                pacman) admin pacman -Dk ;;
                apt-get) admin apt-get check ;;
                dnf) admin dnf check ;;
                *) exit 20 ;;
            esac
            printf '%s\n' 'packages verified' ;;
        git) package git git git git ;;
        tar) package tar tar tar gnu-tar ;;
        python3) package python python3 python3 python ;;
        curl) package curl curl curl curl ;;
        jq) package jq jq jq jq ;;
        rg) package ripgrep ripgrep ripgrep ripgrep ;;
        shellcheck) package shellcheck shellcheck ShellCheck shellcheck ;;
        bwrap) package bubblewrap bubblewrap bubblewrap - ;;
        cmake) package cmake cmake cmake cmake ;;
        ninja) package ninja ninja-build ninja-build ninja ;;
        make) package make make make make ;;
        gcc|cc) package gcc gcc gcc gcc ;;
        rustc) package rust rustc rust rust ;;
        cargo) package rust cargo cargo rust ;;
        node) package nodejs nodejs nodejs node ;;
        npm) package npm npm npm node ;;
        psql|createdb|pg_isready) package postgresql-libs postgresql-client postgresql libpq ;;
        pg_config) package postgresql-libs libpq-dev libpq-devel libpq ;;
        initdb|pg_ctl) package postgresql postgresql postgresql-server postgresql@16 ;;
        chromium) package chromium chromium chromium - ;;
        ffmpeg) package ffmpeg ffmpeg ffmpeg-free ffmpeg ;;
        Xvfb) package xorg-server-xvfb xvfb xorg-x11-server-Xvfb - ;;
        pkg-config) package pkgconf pkg-config pkgconf-pkg-config pkgconf ;;
        *) exit 21 ;;
    esac
done
# Names above are constants. Do not refresh or upgrade unrelated packages.
[ -n "$packages" ] || exit 0
set -f
case "$pm" in
    pacman) admin pacman -S --needed --noconfirm -- $packages ;;
    apt-get) admin env DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends -- $packages ;;
    dnf) admin dnf install -y -- $packages ;;
    brew) HOMEBREW_NO_AUTO_UPDATE=1 "$brew" install $packages ;;
esac
