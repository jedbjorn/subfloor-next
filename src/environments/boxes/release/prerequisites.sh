# Sent on stdin to sh under the lease. No project code or files are involved.
set -eu
platform=$1 arch=$2 namespaces=$3
shift 3
result() { printf '%s\n' "$1"; exit 0; }
system=$(uname -s)
case "$platform:$system" in
    linux:Linux|macos:Darwin|windows:CYGWIN*|windows:MINGW*|windows:MSYS*) ;;
    *) result platform ;;
esac
machine=$(uname -m)
[ -z "$arch" ] || [ "$machine" = "$arch" ] || result "arch=$machine"
for tool do
    # Distributions can put the PostgreSQL server tools outside PATH.
    case "$tool" in
        initdb|pg_ctl|pg_isready)
            if bindir=$(pg_config --bindir 2>/dev/null) && [ -x "$bindir/$tool" ]; then
                continue
            fi ;;
    esac
    command -v "$tool" >/dev/null 2>&1 || result "missing=$tool"
    if [ "$tool" = unshare ] && [ "$platform" = linux ] && [ "$namespaces" = true ]; then
        # The one-server suite creates its own user and network namespaces.
        unshare -rn true >/dev/null 2>&1 || result missing=unshare
    fi
done
if [ "$namespaces" = true ]; then
    command -v bwrap >/dev/null 2>&1 || result missing=bwrap
    # Match the sandbox check in scripts/setup. Presence of bwrap alone
    # does not prove that the account may create the required namespaces.
    bwrap --unshare-all --unshare-user --disable-userns --die-with-parent \
        --ro-bind / / --proc /proc --dev /dev true >/dev/null 2>&1 || result missing=user_namespaces
fi
result ready
