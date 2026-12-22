m=$1
exec 3<&0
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
if command -v setsid >/dev/null 2>&1; then
setsid /bin/sh -c "$c" </dev/null 2>&1 3<&- &
else
set -m
/bin/sh -c "$c" </dev/null 2>&1 3<&- &
fi
p=$!
{ read -r l <&3; kill -TERM -$p; sleep 3; kill -KILL -$p; } >/dev/null 2>&1 &
w=$!
wait $p
s=$?
kill -KILL $w 2>/dev/null
printf "\n%s %s\n" "$m" "$s"
