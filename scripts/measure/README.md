# Measure lean reads

Run ./scripts/measure/lean-reads.py from this checkout. It needs Python 3,
Git with the release tag v0.4.0-alpha.42, and the PostgreSQL 18 server and
client tools found by pg_config. Use --before REF for a different
pre-migration baseline.

The script starts its own PostgreSQL on a private Unix socket, applies the
pre-0240 schema and generates 30,000 turns, 1,000 chats and 50,000 file names.
It runs each read three times before and after applying migration 0240 and
prints the fastest execution time and shared block accesses. It checks the
replayed responses for equality except for the browser's digest projection,
which has a compatibility test. The server and fixture are deleted on exit.

Allow about a minute. These numbers compare query plans on a fixed fixture.
They are independent of the installed app and its database.
