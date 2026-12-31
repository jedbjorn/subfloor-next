# Used inside a subshell on the guest. Check every staging ancestor before
# writing through it or removing anything; never follow a redirected path.
sf_dir() {
    [ ! -L "$1" ] || exit 1
    [ -e "$1" ] || return 0
    [ -d "$1" ] && [ -x "$1" ] && [ -r "$1" ] || exit 1
}
[ "$(cd "${HOME:?}" && pwd -P)" = "$HOME" ] || exit 1
# An interrupted upload or still-running child may outlive the connection.
# Keep a shared lock until the last inheriting process exits.
if command -v flock >/dev/null; then
    exec 9<"$HOME"
    flock -sn 9 || exit 1
fi
for sf_path in .cache .cache/subfloor .cache/subfloor/test-files .cache/subfloor/scratch .cache/subfloor/kept work .sf-tests; do
    sf_dir "$HOME/$sf_path"
done
# A Linux bind mount can point outside the account even on the same filesystem.
if [ "$(uname -s)" = Linux ]; then
    awk -v home="$HOME/" '
        { p = $5; gsub(/\\040/, " ", p) }
        index(p, home) == 1 {
            p = substr(p, length(home)+1)
            if (p == ".cache" || p ~ /^(\.cache\/subfloor|work|\.sf-tests)(\/|$)/) exit 1
        }' /proc/self/mountinfo || exit 1
fi
# Compiled code in the checkout here: ignored folders their tool tagged as a
# cache, no links. Nothing else that Git does not have survives sf_clean.
# The checkout's own settings could name another folder to work on.
sf_git() { git --git-dir=.git --work-tree=. "$@"; }
sf_tagged() {
    sf_git ls-files --others --ignored --exclude-standard --directory | while IFS= read -r sf_path; do
        case "$sf_path" in */) ;; *) continue ;; esac
        if [ -f "${sf_path}CACHEDIR.TAG" ]; then printf '%s\n' "$sf_path"; fi
    done
}
sf_clean() {
    set --
    while IFS= read -r sf_path; do
        [ -z "$sf_path" ] || set -- "$@" -e "/$sf_path"
    done <<TAGGED
$(sf_tagged)
TAGGED
    sf_git clean -ffdxq "$@"
}
