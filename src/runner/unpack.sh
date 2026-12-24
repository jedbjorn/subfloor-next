# Every archive in /files, and every archive in those, unpacked under /out for
# the host to read. What cannot be unpacked is read as it is.
open() {
    mkdir -p "$2" || return
    case $1 in
        *.tar|*.tar.*|*.tgz|*.tbz2|*.txz|*.crate) tar -xf "$1" -C "$2" --no-same-owner --no-same-permissions ;;
        *.zip|*.whl|*.jar|*.vsix|*.nupkg|*.apk|*.aar|*.xpi) python3 -Im zipfile -e "$1" "$2" ;;
        *.gz) gzip -dc "$1" > "$2/content" ;;
        *.xz) xz -dc "$1" > "$2/content" ;;
        *.zst) zstd -dcq "$1" > "$2/content" ;;
        *.deb|*.a) (cd "$2" && ar x "$1") ;;
    esac 2>/dev/null
    chmod -R u+rwX "$2" 2>/dev/null
}
for file in /files/*; do
    open "$file" "/out/1/${file##*/}"
done
find /out/1 -type f \( -name '*.tar' -o -name '*.tar.*' -o -name '*.tgz' -o -name '*.zip' -o -name '*.whl' \
    -o -name '*.jar' -o -name '*.gz' -o -name '*.xz' -o -name '*.zst' -o -name '*.crate' \) 2>/dev/null |
    while IFS= read -r file; do open "$file" "/out/2/${file#/out/1/}"; done
exit 0
