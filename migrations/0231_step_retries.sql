ALTER TABLE runs ADD COLUMN tries integer NOT NULL DEFAULT 0,
    ADD COLUMN retry_at timestamptz,
    ADD COLUMN machine_wait_since timestamptz;

ALTER TABLE acceptance_checks ADD COLUMN tries integer NOT NULL DEFAULT 0,
    ADD COLUMN retry_at timestamptz,
    ADD COLUMN machine_wait_since timestamptz;
ALTER TABLE pull_requests ADD COLUMN merge_wait_since timestamptz;
CREATE INDEX runs_retry_due ON runs(retry_at)
    WHERE status='queued' AND NOT cancel_requested AND retry_at IS NOT NULL;

ALTER TABLE draft_pulls ADD COLUMN wait_since timestamptz;
UPDATE pull_requests p SET merge_wait_since=now(),
    merge_next_at=CASE WHEN merge_wait IN ('behind','conflicted','github')
        THEN coalesce(merge_next_at,now()) ELSE merge_next_at END
    FROM runs r WHERE p.run_id=r.id AND p.state='open' AND NOT work_on_hold(r)
      AND p.merge_wait IN ('checks_running','behind','conflicted','github')
      AND EXISTS(SELECT FROM merge_word(p));
UPDATE draft_pulls d SET wait_since=now(),next_at=coalesce(next_at,now())
    FROM runs r WHERE d.run_id=r.id AND r.status='running' AND r.delivery->>'stage'='merging'
      AND NOT r.cancel_requested AND NOT work_on_hold(r) AND d.note LIKE 'Draft PR waiting · %';

CREATE INDEX standstills_unapplied ON standstills(kind,subject)
    WHERE state='answered' AND applied_at IS NULL;
