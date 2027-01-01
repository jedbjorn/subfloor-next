-- What becomes of work the server went down with, by one rule for turns,
-- steps, closing turns, jobs, checks, research and releases: it ends when its
-- person cancelled it, it stops when it was there for three crashes in a row
-- (`next_crash`), and else it runs again. Each keeps its own states. What
-- acts outside and cannot tell how far it came has no part in this and never
-- runs again by itself: compactions, commands on a machine, CLI updates and
-- the actions of a test box.
CREATE FUNCTION after_restart(before integer, started timestamptz, cancelled boolean,
    OUT crashes integer, OUT verdict text) LANGUAGE sql STABLE AS $$
    SELECT n,CASE WHEN cancelled THEN 'cancelled' WHEN n>=3 THEN 'stopped' ELSE 'again' END
    FROM next_crash(before,started) n
$$;

-- The receipts of a backlog wait for its last pass. Few are held back at a
-- time, and the loop that lets them go looks for them each round.
CREATE INDEX entry_receipts_held ON entry_receipts(owner) WHERE shown_at='infinity';
