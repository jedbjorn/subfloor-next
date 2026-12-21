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
        read_blob() {
            entry=$(git ls-tree -l "$base" -- "$1")
            # Paths are the two fixed root names below.
            set -- $entry "$2"
            test "$#" -eq 6 && test "$1" = 100644 && test "$2" = blob && test "$4" -le "$6" || exit 1
            git cat-file blob "$3" > record
            test "$(git hash-object --no-filters record)" = "$3"
            cat record
            printf '\0'
        }
        read_blob package.json "$3"
        read_blob package-lock.json "$4"
        ;;
    prove)
        # Input is exactly two prevalidated files. Only Git reads their
        # contents, as raw blob data. No repository attributes apply.
        dd iflag=fullblock bs="$6" count=1 of=manifest status=none
        cat > lock
        test "$(git hash-object --no-filters -w manifest)" = "$4"
        test "$(git hash-object --no-filters -w lock)" = "$5"
        git update-index --cacheinfo 100644 "$4" package.json
        git update-index --cacheinfo 100644 "$5" package-lock.json
        test "$(git write-tree)" = "$3"
        git ls-tree -z "$3"
        ;;
    *) exit 1 ;;
esac
