m=$1
exec 3<&0
if [ -n "$2" ]; then
c=$2
exec 4>&2
else
exec 4>&1
echo "$m start"
c=
r=
IFS= read -r l <&3 || exit 1
if [ "$l" = "$m keys" ]; then
while IFS= read -r l <&3 && [ "$l" != "$m keys end" ]; do
n=${l%% *}
case "$n" in SF_TEST_KEY_*) ;; *) exit 1 ;; esac
case "$n" in *[!A-Z0-9_]*) exit 1 ;; esac
decode=-d
[ "$3" != macos ] || decode=-D
v=$(printf %s "${l#* }" | base64 "$decode" && printf .) || exit 1
export "$n=${v%.}"
unset v
done
IFS= read -r l <&3 || exit 1
fi
while :; do
if [ "$l" = "$m" ]; then
r=1
break
fi
c="$c$l
"
IFS= read -r l <&3 || break
done
[ -n "$r" ] || exit 1
fi
if [ "$3" = macos ]; then
    /usr/bin/caffeinate -i -w "$$" </dev/null >/dev/null 2>&1 3<&- 4>&- &
tmp=$(mktemp -d "${TMPDIR:-/tmp}/subfloor.XXXXXXXX") || exit 1
trap 'rm -rf -- "$tmp"' EXIT
export TMP="$tmp" TEMP="$tmp" TMPDIR="$tmp" GIT_TERMINAL_PROMPT=0
fi
k=${m#SF-}
z() {
kill -$1 -$p
r=$?
for f in $(grep -ls "SF_COMMAND=$k" /proc/[0-9]*/environ); do
f=${f#/proc/}
kill -$1 ${f%/*} && r=0
done
return $r
}
e() {
z TERM || return
for t in .1 .2 .3 .4 .5 .5 1; do
sleep $t
z 0 || return
done
for t in 1 2 3; do
z KILL || return
sleep .1
done
}
if command -v setsid >/dev/null 2>&1; then
SF_COMMAND=$k setsid /bin/sh -c "$c" </dev/null 2>&4 3<&- 4>&- &
else
set -m
SF_COMMAND=$k /bin/sh -c "$c" </dev/null 2>&4 3<&- 4>&- &
fi
p=$!
{ read -r l <&3; e; } >/dev/null 2>&1 4>&- &
w=$!
wait $p
s=$?
[ -n "$2" ] || printf "\n%s %s\n" "$m" "$s"
e >/dev/null 2>&1
kill -KILL $w 2>/dev/null
exit $s
