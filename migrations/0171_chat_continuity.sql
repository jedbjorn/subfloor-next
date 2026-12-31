-- Old turns remain unclassified. Only a turn with a reported session can
-- supply marks; preparing an unsuccessful launch never advances them.
ALTER TABLE runs
    ADD COLUMN session_parts jsonb,
    ADD COLUMN session_reason text CHECK (session_reason IN (
        'new', 'continued', 'membership', 'model_switch', 'limit_continue',
        'limit_fallback', 'unavailable', 'independent_steps', 'compaction',
        'session_gone', 'opencode_scope')),
    ADD COLUMN session_compaction uuid REFERENCES chat_compactions ON DELETE SET NULL;

-- Before this update only ADM stored a separate grant mark. Allow existing
-- chats to adopt the current grant once, never a later invitation or role.
-- Do not update existing members: legacy_joined would mark imports shared.
ALTER TABLE members ADD COLUMN session_since timestamptz NOT NULL DEFAULT '-infinity';
ALTER TABLE members ALTER COLUMN session_since SET DEFAULT now();
CREATE OR REPLACE FUNCTION renew_member_grant() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.grant_id := gen_random_uuid();
    NEW.session_since := now();
    RETURN NEW;
END $$;

-- Even a turn cancelled in the queue, before context preparation, has an
-- outcome. It left the chat alone: no session yet, or continuity unbroken.
-- These rows have no parts and do not enter dispatch analytics.
CREATE FUNCTION undispatched_chat_turn() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    NEW.session_reason := CASE WHEN EXISTS (
        SELECT FROM runs r WHERE r.conversation_id=NEW.conversation_id
          AND (r.session_id IS NOT NULL OR r.live_session IS NOT NULL)
    ) THEN 'continued' ELSE 'new' END;
    RETURN NEW;
END $$;
CREATE TRIGGER undispatched_chat_turn BEFORE UPDATE OF status ON runs
    FOR EACH ROW WHEN (NEW.conversation_id IS NOT NULL AND NEW.session_reason IS NULL
        AND OLD.status IN ('queued','running') AND NEW.status NOT IN ('queued','running'))
    EXECUTE FUNCTION undispatched_chat_turn();
