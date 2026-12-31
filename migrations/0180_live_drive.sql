-- Between the last test and publishing, REV uses what was built.
ALTER TABLE releases DROP CONSTRAINT releases_step_check;
ALTER TABLE releases ADD CONSTRAINT releases_step_check
    CHECK (step IN ('check','build','files','test','drive','sign','upload','publish','compare','done')),
    -- What it said: {answer,fixes,flags}. Another build starts without one.
    ADD COLUMN drive jsonb;
-- A live drive's turn, by the build it uses (releases.test_batch). REV's, in
-- the chat that started the release: that chat's own session and model go on
-- as if it was not there.
ALTER TABLE runs ADD COLUMN live_drive uuid
    CHECK (live_drive IS NULL OR (kind='ask' AND parent_run IS NULL));
CREATE INDEX runs_live_drive ON runs(live_drive,created_at) WHERE live_drive IS NOT NULL;

-- As in 0065: a live drive is not a newer turn of the chat, so a job that
-- ends during or after one still brings its result back.
CREATE OR REPLACE VIEW eligible_job_follow_ups AS
    SELECT r.id,r.machine_id,c.project_id
    FROM runs r JOIN conversations c ON c.id=r.conversation_id JOIN projects p ON p.id=c.project_id
    JOIN members m ON m.project_id=p.id AND m.login=c.owner_login
    WHERE r.job_wake='pending' AND r.job_follow_up AND NOT r.cancel_requested
      AND r.answer<>'' AND r.status IN ('verified','complete','failed')
      AND p.machine_id=r.machine_id AND p.environment_revision=r.environment_revision
      AND (r.kind<>'sprint' OR p.mode<>'solo')
      AND r.id=(SELECT id FROM runs WHERE conversation_id=c.id AND live_drive IS NULL
          ORDER BY created_at DESC,id DESC LIMIT 1)
      AND EXISTS(SELECT FROM background_jobs j WHERE j.source_run=r.id)
      AND NOT EXISTS(SELECT FROM background_jobs j WHERE j.source_run=r.id
          AND (j.cancel_requested OR j.state IN ('lost','cancelled')));

-- As in 0094, but a live drive neither ends the wait of a turn paused in its
-- chat, nor loses its own wait to the chat's next turn.
CREATE OR REPLACE FUNCTION end_wait() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    UPDATE runs SET status=status,resume_at=NULL,progress='Stopped at a usage limit'
        WHERE resume_at IS NOT NULL AND delivery IS NULL AND live_drive IS NULL
          AND conversation_id=NEW.conversation_id AND id<>NEW.id;
    RETURN NULL;
END $$;
DROP TRIGGER new_turn ON runs;
CREATE TRIGGER new_turn AFTER INSERT ON runs FOR EACH ROW
    WHEN (NEW.parent_run IS NULL AND NEW.role_message IS NULL AND NEW.live_drive IS NULL) EXECUTE FUNCTION end_wait();

-- As in 0140: a live drive does not hide what stopped before it.
CREATE OR REPLACE VIEW check_in AS
    SELECT c.owner_login,c.project_id,c.id AS conversation_id,c.title,c.role,
           r.id,r.kind,r.status,r.progress,r.question,r.cancel_requested,
           coalesce(r.finished_at,r.started_at,r.created_at) AS updated_at
    FROM conversations c JOIN runs r ON r.conversation_id=c.id
    LEFT JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    WHERE (m.login IS NOT NULL OR (c.project_id IS NULL AND c.role='OPS' AND c.owner_login='local'))
      AND NOT EXISTS (SELECT FROM runs newer WHERE newer.conversation_id=c.id AND newer.live_drive IS NULL
              AND (newer.created_at,newer.id)>(r.created_at,r.id))
      AND NOT r.question_set_aside
      AND (r.status IN ('queued','running') OR r.question IS NOT NULL
           OR (r.status IN ('blocked','failed') AND NOT r.cancel_requested
               AND r.question IS NULL AND r.finished_at>now()-interval '24 hours'
               AND r.issue_dismissed IS DISTINCT FROM r.finished_at));
