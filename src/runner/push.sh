# Fixed argv only, inside private namespaces with the network for this one
# child. The binary patch arrives on stdin and the token on descriptor 3. The
# host supplies two full Git IDs, UTC seconds, a checked sf/ branch, the
# remote URL, its protocol, the commit message, what to do, the parent of the
# new commit (the base, an ancestor GitHub already has or this branch's last
# commit), the commit the secret check read, the default branch's commit when
# the new commit also brings that in (or nothing), its author's and its
# committer's name and address, and then this branch's earlier commits whole,
# oldest first: they exist only here and on GitHub. The project's own Git
# config, hooks and includes are never read: only its objects, read-only.
#
# `check` and `tips` send nothing: they print every commit the push would
# send, whole, for the host's secret check (src/github/boundary.rs). `push`
# sends exactly the commit that was checked, or nothing.
base=$1
tree=$2
when=$3
branch=$4
url=$5
protocol=$6
message=$7
mode=$8
parent=$9
expect=${10}
second=${11}
export GIT_AUTHOR_NAME="${12}" GIT_AUTHOR_EMAIL="${13}"
export GIT_COMMITTER_NAME="${14}" GIT_COMMITTER_EMAIL="${15}"
shift 15
case ${#base} in
    40) format=sha1 ;;
    64) format=sha256 ;;
    *) exit 2 ;;
esac
case $branch in
    sf/*) ;;
    *) exit 2 ;;
esac
case $protocol in
    https|file) ;;
    *) exit 2 ;;
esac
case $mode in
    check|tips) ;;
    push) test -n "$expect" || exit 2 ;;
    *) exit 2 ;;
esac
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_ATTR_NOSYSTEM=1
export GIT_NO_LAZY_FETCH=1 GIT_TERMINAL_PROMPT=0 GIT_NO_REPLACE_OBJECTS=1
export GIT_AUTHOR_DATE="@$when +0000" GIT_COMMITTER_DATE="@$when +0000"
git init -q --bare --template= --object-format="$format" --initial-branch=main .
git config core.packedGitWindowSize 16m
git config core.packedGitLimit 64m
git config pack.threads 1
# The project's objects through this repository's own alternates file, so
# no variable carries them on to the transport or the remote side.
printf '/objects\n' > objects/info/alternates
rebuild() {
    git cat-file commit "$base" > parent &&
        test "$(git hash-object -t commit parent)" = "$base" &&
        GIT_INDEX_FILE=/work/index git read-tree "$base" &&
        GIT_INDEX_FILE=/work/index git apply --cached --whitespace=nowarn &&
        test "$(GIT_INDEX_FILE=/work/index git write-tree)" = "$tree"
}
rebuild || exit 10
# Made again from the same bytes, so with the same IDs. One that came out
# otherwise is not the parent the next commit names, and that one fails.
for earlier in "$@"; do
    printf '%s\n' "$earlier" | git hash-object -t commit -w --stdin >/dev/null || exit 10
done
commit=$(printf '%s\n' "$message" | git commit-tree "$tree" -p "$parent" ${second:+-p "$second"} --no-gpg-sign -F -) || exit 10
test "$mode" != push || test "$commit" = "$expect" || exit 10
printf '%s\n' "$commit"

# One credential, read from the inherited descriptor when Git asks for it.
helper='!f() { test "$1" = get || exit 0; printf "username=x-access-token\npassword="; cat <&3; printf "\n"; }; f'
remote() {
    git -c protocol.allow=never -c "protocol.$protocol.allow=always" \
        -c http.followRedirects=false -c credential.helper= -c "credential.helper=$helper" \
        -c credential.interactive=false -c core.askPass= -c core.alternateRefsCommand=true "$@"
}

if [ "$mode" != push ]; then
    # What GitHub already has, by Git's own negotiation, which finds shared
    # history even when GitHub has moved on. `tips` is for a server that
    # cannot negotiate alone: the branches it lists that are known here.
    if [ "$mode" = check ]; then
        known=$(remote fetch --negotiate-only --negotiation-tip="$commit" -- "$url" 2>/work/err) || {
            # Nothing shared at all: everything is new.
            grep -q "expected 'acknowledgments'" /work/err || exit 25
            known=
        }
    else
        remote ls-remote --refs -- "$url" >/work/listed 2>/work/err || exit 21
        known=$(cut -f1 /work/listed | sort -u | while read -r id; do
            if git cat-file -e "$id^{commit}" 2>/dev/null; then printf '%s\n' "$id"; fi
        done)
    fi
    # The newest commit GitHub has, or "-".
    near=-
    if [ -n "$known" ]; then near=$(git rev-list --no-walk --max-count=1 $known) || exit 26; fi
    printf '%s\n' "$near"
    # GitHub refuses files over 100 MB, and so does the check.
    git rev-list --objects "$commit" --not $known >/work/unsent || exit 26
    large=$(git cat-file --batch-check='%(objecttype) %(objectsize) %(rest)' </work/unsent |
        while read -r type size name; do
            if [ "$type" = blob ] && [ "$size" -gt 104857600 ]; then printf '%s\n' "$name"; break; fi
        done)
    if [ -n "$large" ]; then
        printf '%s\n' "$large"
        exit 24
    fi
    # Every line each commit adds, binary files too, with names and messages.
    exec git -c core.quotePath=false log --reverse -p -c -M --text -U3 --no-color --no-notes \
        --no-ext-diff --no-textconv --src-prefix= --dst-prefix= \
        --format='%x00%H%x00%an <%ae>%x00%cn <%ce>%x00%B%x00' "$commit" --not $known
fi

# Never a force push: the refspec has no +, and a moved branch is refused.
if out=$(remote -c push.recurseSubmodules=no \
        push --porcelain --no-verify -- "$url" "$commit:refs/heads/$branch" 2>/work/err); then
    exit 0
fi
case $out in
    *'[remote rejected]'*) exit 23 ;;
    *'[rejected]'*) exit 20 ;;
esac
exit 21
