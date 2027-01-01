# Fixed argv only, inside private namespaces with the network for this one
# child: the first hop of the host's fetch of the default branch. The token
# arrives on descriptor 3. The host supplies its own scratch directory (bound
# read-write at its own path), a checked default branch name, one full Git ID
# the project already has, the remote URL and its protocol. The project's
# Git config, hooks and includes are never read: only its objects, read-only.
scratch=$1
branch=$2
have=$3
url=$4
protocol=$5
# `*` takes everything the repository shows, and nothing the project has.
case $branch/${#have} in
    '*/0') format=sha1 ;;
    '*/'*) exit 2 ;;
    */40) format=sha1 ;;
    */64) format=sha256 ;;
    *) exit 2 ;;
esac
case $branch in
    '*') ;;
    ''|-*|*[!A-Za-z0-9._/-]*|*..*) exit 2 ;;
esac
case $protocol in
    https|file) ;;
    *) exit 2 ;;
esac
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_ATTR_NOSYSTEM=1
export GIT_NO_LAZY_FETCH=1 GIT_TERMINAL_PROMPT=0 GIT_NO_REPLACE_OBJECTS=1
cd "$scratch"
git init -q --bare --template= --object-format="$format" --initial-branch=main .
git config core.packedGitWindowSize 16m
git config core.packedGitLimit 64m
git config pack.threads 1
git config uploadpack.allowAnySHA1InWant false
# The project's objects through this repository's own alternates file. A
# ref to a commit the project has makes the fetch send only what is new.
if [ "$branch" = '*' ]; then
    set -- '+refs/heads/*:refs/heads/*' '+refs/tags/*:refs/tags/*' '+refs/pull/*/head:refs/pull/*/head'
else
    printf '/objects\n' > objects/info/alternates
    git update-ref refs/haves/base "$have" 2>/dev/null || true
    set -- "+refs/heads/$branch:refs/heads/subfloor-base"
fi

helper='!f() { test "$1" = get || exit 0; printf "username=x-access-token\npassword="; cat <&3; printf "\n"; }; f'
git -c protocol.allow=never -c "protocol.$protocol.allow=always" \
    -c http.followRedirects=false -c credential.helper= -c "credential.helper=$helper" \
    -c credential.interactive=false -c core.askPass= -c fetch.recurseSubmodules=no \
    -c core.alternateRefsCommand=true \
    fetch --quiet --no-tags --no-write-fetch-head -- "$url" "$@" 2>/work/err || exit 21
[ "$branch" = '*' ] && exit 0
git rev-parse --verify "refs/heads/subfloor-base^{commit}"
