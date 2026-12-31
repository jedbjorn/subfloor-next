-- The background pass on entries (src/decisions/worker.rs): what it needs
-- beside the store. Nothing here depends on this file's number.

-- When a job's wait ended, worked out from stored times and turn records
-- (`ready_at`), and whether it ended on the five minutes with no turn
-- following (`held`): its receipts then show under the person's next turn.
-- The pass on a long record is a job as well while it runs, so that one
-- that was interrupted is found and not asked again. A record that waits
-- still has no row: that is its state.
ALTER TABLE entry_jobs
    ADD COLUMN ready_at timestamptz,
    ADD COLUMN held boolean NOT NULL DEFAULT false,
    DROP CONSTRAINT entry_jobs_why_check,
    ADD CONSTRAINT entry_jobs_why_check CHECK (why IN ('filed','edited','upgrade','distilled','record'));

-- From when a receipt shows. The receipts of a backlog of long records show
-- together, once the last record that waits there has had its pass: until
-- then this is 'infinity'.
ALTER TABLE entry_receipts ADD COLUMN shown_at timestamptz NOT NULL DEFAULT clock_timestamp();
UPDATE entry_receipts SET shown_at=created_at;

-- Request 4 asks two things about a stream.
ALTER TYPE entry_question ADD VALUE 'home';
ALTER TYPE entry_question ADD VALUE 'affects';

CREATE INDEX replaced_decisions ON decisions(replaced_by) WHERE replaced_by IS NOT NULL;
CREATE INDEX replaced_preferences ON preferences(replaced_by) WHERE replaced_by IS NOT NULL;

-- When the person said what an entry holds: when it was recorded, for a
-- line distilled from a long record when that record was, and for a line the
-- engine reworded or combined the latest of what it was written from. In a
-- pair the newer one is the person's latest word, so a line of an old record
-- never replaces something said after it.
CREATE FUNCTION entry_said(entry uuid) RETURNS timestamptz LANGUAGE sql STABLE AS $$
    WITH RECURSIVE back(id,depth) AS (
        SELECT entry,0
        UNION ALL
        SELECT o.id,b.depth+1 FROM back b JOIN entries o ON o.replaced_by=b.id
        WHERE o.retired_why IN ('reworded','combined') AND b.depth<32
    )
    SELECT max(coalesce(r.created_at,e.created_at))
    FROM back b JOIN entries e ON e.id=b.id LEFT JOIN decisions r ON r.id=e.distilled_from
    WHERE NOT EXISTS(SELECT FROM entries o WHERE o.replaced_by=b.id AND o.retired_why IN ('reworded','combined'))
$$;
