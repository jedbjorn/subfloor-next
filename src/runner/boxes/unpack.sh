# Bring the bundle on standard input into the project's checkout at $dir and
# print its commit. Compiled code of an earlier send stays, from this loan or
# from $kept, up to $most kilobytes. If that does not work, start over.
sf_dir "$dir"
sf_dir "$kept"
bundle=$(mktemp "${TMPDIR:-/tmp}/subfloor-bundle.XXXXXXXX") || exit 1
trap 'rm -f "$bundle"' 0
cat > "$bundle"
[ -d "$HOME/work" ] || mkdir -p "$sf_work/new-work"
if [ -d "$kept" ] && [ ! -e "$dir" ]; then
    mkdir -p "$HOME/work"
    mv -- "$kept" "$dir"
fi
fetch() {
    git -c init.defaultBranch=main init -q &&
        git fetch -q --no-tags "$bundle" "+$reference:refs/heads/work"
}
# Compare by content and write only what differs: a compiler goes by the
# times. A new repository, since the last borrower could change the old one.
renew() {
    cd "$dir" && [ "$(du -sk . | cut -f1)" -le "$most" ] && rm -rf .git && fetch &&
        git symbolic-ref HEAD refs/heads/work && git read-tree HEAD &&
        { git update-index -q --refresh || :; } && git checkout-index -q -f -a &&
        sf_clean && [ -z "$(git status --porcelain)" ]
}
if [ ! -d "$dir" ] || ! (renew) >/dev/null 2>&1; then
    rm -rf -- "$dir"
    mkdir -p -- "$dir"
    cd "$dir"
    fetch
    git -c advice.detachedHead=false checkout -q work
fi
cd "$dir"
git rev-parse HEAD
