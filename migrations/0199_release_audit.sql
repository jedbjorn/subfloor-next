-- The Release audit (src/audit.rs): after a public release, everything the
-- repository shows since the last finished audit is checked and read.

CREATE TABLE leak_audits (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    repository text NOT NULL,
    -- The release it follows. None for Audit now.
    release_id uuid REFERENCES releases ON DELETE SET NULL,
    -- Who it counts for: whoever made the release, or asked for it.
    login text NOT NULL,
    -- waiting: not begun; running: also while it pauses until retry_at.
    status text NOT NULL DEFAULT 'waiting' CHECK (status IN ('waiting','running','done','failed','stopped')),
    step text NOT NULL DEFAULT 'collect' CHECK (step IN ('collect','read')),
    -- Portions read, and how many there are.
    portion integer NOT NULL DEFAULT 0,
    portions integer NOT NULL DEFAULT 0,
    -- What the finished portions held, as hashes of eight bytes: Try again
    -- does not read it again. Of marked text only, so never of a value.
    given bytea NOT NULL DEFAULT '',
    -- {commits,texts,files,images}
    read jsonb NOT NULL DEFAULT '{}',
    -- {reason: {count, names}}
    skipped jsonb NOT NULL DEFAULT '{}',
    -- [{name, from, to}]: which model read which portions.
    models jsonb NOT NULL DEFAULT '[]',
    -- Where the next audit begins: the commits the refs pointed to, and when
    -- collecting began. Only a finished audit has them.
    refs jsonb,
    since timestamptz,
    problem text,
    -- Who opened the report.
    seen_by text[] NOT NULL DEFAULT '{}',
    tries integer NOT NULL DEFAULT 0,
    retry_at timestamptz,
    crashes integer NOT NULL DEFAULT 0,
    cancel_requested boolean NOT NULL DEFAULT false,
    created_at timestamptz NOT NULL DEFAULT now(),
    started_at timestamptz,
    finished_at timestamptz
);
CREATE UNIQUE INDEX leak_audits_waiting ON leak_audits(project_id) WHERE status='waiting';
CREATE UNIQUE INDEX leak_audits_running ON leak_audits(project_id) WHERE status='running';
CREATE INDEX leak_audits_project ON leak_audits(project_id,created_at DESC);
CREATE INDEX leak_audits_release ON leak_audits(release_id) WHERE release_id IS NOT NULL;

-- One value in one repository. Never the value: its place, its kind and a
-- keyed digest, or the vault entry it belongs to.
CREATE TABLE leak_findings (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    repository text NOT NULL,
    digest text,
    entry_id uuid,
    kind text NOT NULL,
    -- Up to 20 of {place, line, commit, url}.
    places jsonb NOT NULL DEFAULT '[]',
    -- Every place as a short hash: how many there are, and which are new.
    seen text[] NOT NULL DEFAULT '{}',
    why text,
    -- What the model made of it. None: not judged.
    real boolean,
    status text NOT NULL DEFAULT 'open' CHECK (status IN ('open','done','not_leak')),
    settled_by text,
    settled_at timestamptz,
    opened_at timestamptz NOT NULL DEFAULT now(),
    -- The audits that found it, oldest first.
    audits uuid[] NOT NULL,
    CHECK ((digest IS NULL)<>(entry_id IS NULL)),
    UNIQUE (project_id,repository,digest),
    UNIQUE (project_id,repository,entry_id)
);

-- Its project's admins, and whoever made a release that has it.
CREATE FUNCTION audit_visible(a leak_audits, reader text) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS(SELECT FROM members m WHERE m.project_id=a.project_id AND m.login=reader
        AND (m.role='admin' OR (a.release_id IS NOT NULL AND a.login=reader)))
$$;
CREATE FUNCTION leak_visible(f leak_findings, reader text) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS(SELECT FROM members m WHERE m.project_id=f.project_id AND m.login=reader
        AND (m.role='admin' OR EXISTS(SELECT FROM leak_audits a WHERE a.id=ANY(f.audits)
            AND a.release_id IS NOT NULL AND a.login=reader)))
$$;

-- What an audit found: not what was allowed, nor what was done with before.
CREATE FUNCTION audit_found(a leak_audits) RETURNS bigint LANGUAGE sql STABLE AS $$
    SELECT count(*) FROM leak_findings f WHERE a.id=ANY(f.audits) AND f.real IS NOT FALSE
        AND (f.status='open' OR (f.status='done' AND f.opened_at>=a.created_at))
$$;

-- A release that came out adds the audit in the same write. One that waits
-- already covers this release too.
CREATE FUNCTION release_audit() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO leak_audits(project_id,repository,release_id,login)
    VALUES (NEW.project_id,NEW.repository,NEW.id,NEW.login)
    ON CONFLICT (project_id) WHERE status='waiting'
    DO UPDATE SET repository=EXCLUDED.repository,release_id=EXCLUDED.release_id,login=EXCLUDED.login,
        tries=0,retry_at=NULL,problem=NULL,cancel_requested=false;
    RETURN NULL;
END $$;
CREATE TRIGGER release_audit AFTER UPDATE OF status ON releases FOR EACH ROW
    WHEN (NEW.status='published' AND OLD.status IS DISTINCT FROM NEW.status) EXECUTE FUNCTION release_audit();

-- Its findings wait beside everything else (0193). The branch goes at the end
-- of the view as it stands.
DO $$ BEGIN
    EXECUTE 'CREATE OR REPLACE VIEW waiting AS '||rtrim(pg_get_viewdef('waiting'::regclass),'; ')||$v$
    UNION ALL
    SELECT 'notice',m.login,f.project_id,NULL,NULL,NULL,'leak','leak',f.id::text,f.opened_at,false
    FROM leak_findings f JOIN members m ON m.project_id=f.project_id
    WHERE f.status='open' AND f.real IS NOT FALSE AND leak_visible(f,m.login)$v$;
END $$;

-- The model row of the audit (src/models/presets.rs). It is no role one can
-- chat with and has one size.
ALTER TABLE model_presets DROP CONSTRAINT model_presets_role_check,
    ADD CONSTRAINT model_presets_role_check CHECK (role IN ('DEV','ADM','REV','PLN') OR (role='AUD' AND workload='medium'));
ALTER TABLE global_presets DROP CONSTRAINT global_presets_role_check,
    ADD CONSTRAINT global_presets_role_check CHECK (role IN ('DEV','ADM','REV','PLN') OR (role='AUD' AND workload='medium'));
