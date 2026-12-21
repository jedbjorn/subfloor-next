# A private object reader with no project configuration, attributes from
# the host, replacement refs, grafts, commit graph or lazy fetching.
base=$1
case ${#base} in
    40) format=sha1 ;;
    64) format=sha256 ;;
    *) exit 1 ;;
esac
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_ATTR_NOSYSTEM=1
export GIT_ALLOW_PROTOCOL='' GIT_NO_LAZY_FETCH=1 GIT_TERMINAL_PROMPT=0
git init -q --bare --template= --object-format="$format" --initial-branch=main .
git config core.packedGitWindowSize 16m
git config core.packedGitLimit 64m
git config core.commitGraph false
export GIT_ALTERNATE_OBJECT_DIRECTORIES=/objects
case "$2" in
    inspect)
        head=$3
        for id in "$head" "$base"; do
            git cat-file commit "$id" > record
            test "$(git hash-object -t commit record)" = "$id"
        done
        tree=$(git rev-parse --verify "$head^{tree}")
        git cat-file tree "$tree" > record
        test "$(git hash-object -t tree record)" = "$tree"
        if git merge-base --is-ancestor "$base" "$head"; then
            echo descendant
        else
            test "$?" -eq 1
            echo unrelated
        fi
        echo "$tree"
        git rev-list --parents -1 "$head"
        ;;
    snapshot)
        tree=$3
        # The dev runner gets only the reviewed files, never the history.
        # Count paths, not just distinct blobs. A tree can repeat a large
        # file many times. A gitlink cannot produce a complete checkout.
        git ls-tree -r -l "$tree" > entries
        n=0
        count=0
        while read -r mode kind id size path; do
            test "$kind" = blob
            case "$size" in ''|*[!0-9]*|??????????*) exit 1 ;; esac
            n=$((n + size))
            count=$((count + 1))
            test "$n" -le 268435456 && test "$count" -le 131072 || exit 1
        done < entries
        git rev-list --objects --no-object-names "$tree" > ids
        git pack-objects --stdout --threads=1 --no-reuse-object < ids
        ;;
    *) exit 1 ;;
esac
