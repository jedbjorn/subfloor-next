# The only writable mount is a disposable tmpfs. No project configuration,
# hooks, refs, commit history from GitHub or candidate scripts are used.
base=$1
export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null GIT_ATTR_NOSYSTEM=1
export GIT_ALLOW_PROTOCOL='' GIT_NO_LAZY_FETCH=1 GIT_TERMINAL_PROMPT=0 GIT_OPTIONAL_LOCKS=0
git init -q --bare --template= --object-format=sha1 --initial-branch=main .
git config core.packedGitWindowSize 16m
git config core.packedGitLimit 64m
export GIT_ALTERNATE_OBJECT_DIRECTORIES=/objects GIT_INDEX_FILE=/work/index
git cat-file commit "$base" > record
test "$(git hash-object -t commit record)" = "$base"
tree=$(git rev-parse --verify "$base^{tree}")
git cat-file tree "$tree" > record
test "$(git hash-object -t tree record)" = "$tree"
git read-tree "$base"
case "$2" in
    base)
        export GIT_DIR=/work GIT_WORK_TREE=/checkout
        # Compare the real index separately. Refresh only the scratch
        # index, ignoring any cached stat data and skip-worktree flags.
        GIT_INDEX_FILE=/index git diff-index --cached --no-ext-diff --no-textconv --quiet "$base"
        git update-index --refresh
        git diff-files --no-ext-diff --no-textconv --quiet
        git ls-files --others --exclude-standard > others
        test ! -s others
        printf '%s\0' "$tree"
        # The two npm files are told as versions where they are small text.
        for name in "$3" "$4"; do
            if test "$(git cat-file -t "$base:$name" 2>/dev/null)" = blob &&
                test "$(git cat-file -s "$base:$name")" -le 524288; then
                git cat-file blob "$base:$name" | tr -d '\0'
            fi
            printf '\0'
        done
        git ls-tree -r -t -z "$base"
        ;;
    prove)
        # Input is the content of the changed files, one after another. Only
        # Git reads it, as raw blob data. No repository attributes apply.
        want=$3
        shift 3
        while test "$#" -gt 0; do
            if test "$1" = 0; then
                printf '0 %040d\t%s\0' 0 "$4" | git update-index -z --index-info
            else
                head -c "$3" > record
                test "$(git hash-object --no-filters -w record)" = "$2"
                git update-index --add --cacheinfo "$1" "$2" "$4"
            fi
            shift 4
        done
        test "$(git write-tree)" = "$want"
        ;;
    *) exit 1 ;;
esac
