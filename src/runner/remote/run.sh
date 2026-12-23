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
while IFS= read -r l <&3; do
if [ "$l" = "$m" ]; then
r=1
break
fi
c="$c$l
"
done
[ -n "$r" ] || exit 1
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
