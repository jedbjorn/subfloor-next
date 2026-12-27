# The disposable database runs inside the local check's private namespaces.
# It listens only on a private socket. Bubblewrap drops the tmpfs on exit.
export PGHOST=/tmp/postgres PGUSER=subfloor PGDATABASE=subfloor_test
export DATABASE_URL="postgresql://$PGUSER@localhost/$PGDATABASE?host=$PGHOST"
if command -v pg_config >/dev/null; then PATH="$(pg_config --bindir):$PATH"; export PATH; fi
mkdir -m 700 "$PGHOST"
initdb -D "$PGHOST/data" -U "$PGUSER" --auth-local=trust --auth-host=reject --encoding=UTF8 --locale=C --no-sync >/dev/null
pg_ctl -D "$PGHOST/data" -l "$PGHOST/log" -w -t 15 -o "-k /tmp/postgres -h '' -c shared_buffers=12MB -c max_connections=12 -c jit=off" start >/dev/null
trap 'pg_ctl -D "$PGHOST/data" -m fast -w stop >/dev/null 2>&1 || true' EXIT
createdb "$PGDATABASE"
psql -X -v ON_ERROR_STOP=1 -Atc 'SELECT 1' >/dev/null
echo "PostgreSQL dev database ready"
