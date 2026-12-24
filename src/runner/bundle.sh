# Fixed argv only, inside a private mount and network namespace. The binary
# patch arrives on stdin. The host supplies two full Git IDs, UTC seconds, how
# many bytes the changed files may hold together, the commit message, and the
# author's and the committer's name and address.
base=$1
tree=$2
ref=refs/heads/subfloor-reviewed
case ${#base} in
    40) format=sha1 ;;
    64) format=sha256 ;;
    *) exit 1 ;;
esac
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_ATTR_NOSYSTEM=1
export GIT_ALLOW_PROTOCOL='' GIT_NO_LAZY_FETCH=1 GIT_TERMINAL_PROMPT=0
export GIT_AUTHOR_NAME="$6" GIT_AUTHOR_EMAIL="$7"
export GIT_COMMITTER_NAME="$8" GIT_COMMITTER_EMAIL="$9"
export GIT_AUTHOR_DATE="@$3 +0000" GIT_COMMITTER_DATE="@$3 +0000"
git init -q --bare --template= --object-format="$format" --initial-branch=main .
# Keep mappings small when reading a large repository under RLIMIT_AS.
git config core.packedGitWindowSize 16m
git config core.packedGitLimit 64m
export GIT_ALTERNATE_OBJECT_DIRECTORIES=/objects GIT_INDEX_FILE=/work/index
git cat-file commit "$base" > parent
test "$(git hash-object -t commit parent)" = "$base"
git read-tree "$base"
git apply --cached --whitespace=nowarn
test "$(git write-tree)" = "$tree"
commit=$(git commit-tree "$tree" -p "$base" --no-gpg-sign -m "$5")
git update-ref "$ref" "$commit"

# A Git bundle normally includes the parent subject. Write the standard
# envelope with an anonymous prerequisite instead. Limit packing to the
# one commit and objects introduced by its tree, even in a shared store.
git rev-list --objects --no-object-names "$ref" "^$base" > changes
# Bound expanded content as well as transmitted bytes. A small binary diff
# can describe a large result. Missing objects fail before the pack is sent.
git cat-file --batch-check='%(objectsize)' --buffer < changes > sizes
bytes=0
while read -r size; do
    case "$size" in ''|*[!0-9]*|????????????*) exit 1 ;; esac
    bytes=$((bytes + size))
    test "$bytes" -le "$4" || exit 1
done < sizes
git pack-objects --stdout --threads=1 --no-reuse-object < changes > change.pack
git index-pack --strict --threads=1 change.pack > /dev/null
git show-index < change.idx > index-list
cut -d' ' -f2 index-list > packed
sort changes > expected
cmp expected packed
if test "$format" = sha256; then
    printf '# v3 git bundle\n@object-format=sha256\n'
else
    printf '# v2 git bundle\n'
fi
printf -- '-%s Base\n%s %s\n\n' "$base" "$commit" "$ref"
cat change.pack
