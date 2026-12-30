-- Keep the calling convention for existing views and the broker. The
-- settings snapshot is not part of the authority granted to a borrower.
CREATE OR REPLACE FUNCTION box_authorized(pid uuid, actor text, caller_role text, run uuid,
    release uuid, membership uuid, settings bigint, waiting boolean)
RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS(SELECT FROM members a
        WHERE a.project_id=pid AND a.login=actor
        AND (membership IS NULL OR a.grant_id=membership))
    AND (EXISTS(SELECT FROM runs r JOIN conversations c ON c.id=r.conversation_id
        WHERE r.id=run AND c.project_id=pid AND c.owner_login=actor AND c.role=caller_role
        AND c.role IN ('DEV','REV','PLN','ADM') AND r.kind IN ('ask','build','sprint')
        AND (r.status='running' OR waiting AND r.status='queued') AND NOT r.cancel_requested)
    OR EXISTS(SELECT FROM releases v WHERE v.id=release AND v.project_id=pid
        AND v.login=actor AND (v.status='running' OR waiting AND v.status='waiting') AND NOT v.cancel_requested))
$$;

-- A pause closes admission immediately. Existing queue views (including
-- box_matches) stay bound to the original view by PostgreSQL object ID.
ALTER VIEW box_pool RENAME TO box_admission;

-- A run's exclusive loan drains before the pool reports the box paused.
-- Commands, their watchdog and image saves each still require that run's
-- own live lease. No loan, or a loan still preparing, gets no exemption.
CREATE VIEW box_pool AS
    SELECT p.machine_id,p.name,p.platform,p.reset,p.state,
        p.paused AND NOT EXISTS(SELECT FROM box_leases l
            WHERE l.machine_id=p.machine_id AND l.holder_kind='run'
              AND l.phase IN ('held','cleanup') AND l.until>statement_timestamp()
              AND l.heartbeat_until>statement_timestamp()) AS paused,
        p.live,p.online,p.capabilities
    FROM box_admission p;

-- Keep the cause separate from the operational ending (used for cleanup)
-- and the result of that cleanup. Old receipts have no recorded cause.
ALTER TABLE box_queue ADD COLUMN end_reason text;
ALTER TABLE box_leases ADD COLUMN end_reason text;

CREATE FUNCTION box_end_reason(pid uuid, actor text, membership uuid, run uuid,
    release uuid, request uuid, machine uuid, ending text)
RETURNS text LANGUAGE sql STABLE AS $$
    SELECT CASE
        WHEN ending='owner' THEN 'The person stopped or cancelled it'
        WHEN ending='heartbeat' THEN 'The server or holder was gone'
        WHEN ending='expired' THEN 'Its own result: time limit'
        WHEN actor IS NOT NULL AND NOT EXISTS(SELECT FROM members m
            WHERE m.project_id=pid AND m.login=actor AND (membership IS NULL OR m.grant_id=membership))
            THEN 'Access was taken away'
        WHEN EXISTS(SELECT FROM runs r WHERE r.id=run AND (r.cancel_requested OR r.status='cancelled'))
          OR EXISTS(SELECT FROM releases v WHERE v.id=release AND (v.cancel_requested OR v.status='cancelled'))
          OR EXISTS(SELECT FROM box_queue q WHERE q.id=request AND q.status='cancelled')
            THEN 'The person stopped or cancelled it'
        WHEN EXISTS(SELECT FROM test_boxes b WHERE b.machine_id=machine AND NOT b.live)
            THEN 'The machine identity or test tag changed'
        WHEN ending='released' THEN 'Its own result: returned what it held'
        WHEN EXISTS(SELECT FROM runs r WHERE r.id=run AND (r.interrupted OR r.status='queued'))
          OR ending='unknown' THEN 'The server or holder was gone'
        ELSE 'Its own result'
    END
$$;
