# Fixed argv only, inside private namespaces with the network for this one
# child. The binary patch arrives on stdin and the token on descriptor 3. The
# host supplies two full Git IDs, UTC seconds, a checked sf/ branch, the
# remote URL, its protocol and the commit message. The project's own Git
# config, hooks and includes are never read: only its objects, read-only.
base=$1
tree=$2
when=$3
branch=$4
url=$5
protocol=$6
message=$7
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
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_ATTR_NOSYSTEM=1
export GIT_NO_LAZY_FETCH=1 GIT_TERMINAL_PROMPT=0 GIT_NO_REPLACE_OBJECTS=1
export GIT_AUTHOR_NAME='Subfloor Next' GIT_COMMITTER_NAME='Subfloor Next'
export GIT_AUTHOR_EMAIL=noreply@subfloor.invalid GIT_COMMITTER_EMAIL=noreply@subfloor.invalid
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
commit=$(printf '%s\n' "$message" | git commit-tree "$tree" -p "$base" --no-gpg-sign -F -) || exit 10
printf '%s\n' "$commit"

# One credential, read from the inherited descriptor when Git asks for it.
# Never a force push: the refspec has no +, and a moved branch is refused.
helper='!f() { test "$1" = get || exit 0; printf "username=x-access-token\npassword="; cat <&3; printf "\n"; }; f'
if out=$(git -c protocol.allow=never -c "protocol.$protocol.allow=always" \
        -c http.followRedirects=false -c credential.helper= -c "credential.helper=$helper" \
        -c credential.interactive=false -c core.askPass= -c push.recurseSubmodules=no \
        push --porcelain --no-verify -- "$url" "$commit:refs/heads/$branch" 2>/work/err); then
    exit 0
fi
case $out in
    *'[remote rejected]'*) exit 23 ;;
    *'[rejected]'*) exit 20 ;;
esac
exit 21
