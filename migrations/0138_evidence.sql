-- Evidence: what shows that a feature does what its spec says. Media, the
-- files of work on a feature, stay while the work goes on and go seven days
-- after its spec freezes, unless a person moves them first. The numbers stay.

-- A benchmark is a Markdown file an agent left in its workspace's benchmarks
-- folder, known by the file's name. The newest run of a name is the current
-- result; earlier runs stay only as long as the work they belong to.
CREATE TABLE benchmarks (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    number integer NOT NULL CHECK (number > 0),
    name text NOT NULL CHECK (name <> '' AND octet_length(name) <= 240),
    UNIQUE (project_id, number)
);
CREATE UNIQUE INDEX benchmark_names ON benchmarks(project_id, lower(name));

CREATE TABLE benchmark_runs (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    benchmark_id uuid NOT NULL REFERENCES benchmarks ON DELETE CASCADE,
    seq bigint GENERATED ALWAYS AS IDENTITY,
    feature_id uuid REFERENCES features ON DELETE SET NULL,
    spec_id uuid REFERENCES documents ON DELETE SET NULL,
    body text NOT NULL CHECK (body <> '' AND octet_length(body) <= 16384),
    commit_id text,
    run_id uuid REFERENCES runs ON DELETE SET NULL,
    role text NOT NULL,
    added_by text NOT NULL,
    measured_at timestamptz NOT NULL DEFAULT now()
);
CREATE INDEX benchmark_newest ON benchmark_runs(benchmark_id, measured_at DESC, seq DESC);
CREATE INDEX feature_benchmarks ON benchmark_runs(feature_id);

CREATE VIEW benchmark_current AS
SELECT b.project_id, b.number, b.name, r.*
FROM benchmarks b CROSS JOIN LATERAL (
    SELECT * FROM benchmark_runs WHERE benchmark_id=b.id ORDER BY measured_at DESC, seq DESC LIMIT 1) r;

-- What a workspace's file held when it was last read: an unchanged one is not
-- a new run.
CREATE TABLE benchmark_read (
    workspace text NOT NULL,
    path text NOT NULL,
    sha256 bytea NOT NULL,
    PRIMARY KEY (workspace, path)
);

-- What the agent's next turn has to hear about files that were not taken.
CREATE TABLE benchmark_notes (
    conversation_id uuid NOT NULL REFERENCES conversations ON DELETE CASCADE,
    note text NOT NULL
);
CREATE INDEX benchmark_notes_chat ON benchmark_notes(conversation_id);

-- While the work goes on a file's expiry is 'infinity'; once its seven days
-- run it is a time, so everything that reads expires_at holds as it is. A
-- moved file is gone from here like an expired one, and says where it went.
ALTER TABLE outputs
    ADD COLUMN evidence boolean NOT NULL DEFAULT false,
    ADD COLUMN moved_to text,
    ADD CONSTRAINT outputs_evidence CHECK (NOT evidence OR kept_at IS NULL),
    ADD CONSTRAINT outputs_moved CHECK (moved_to IS NULL OR (evidence AND bytes IS NULL));

-- A feature whose seven days run. Not a column on features: undo of a v1
-- transfer compares every column of a card.
CREATE TABLE evidence_countdowns (
    feature_id uuid PRIMARY KEY REFERENCES features ON DELETE CASCADE,
    started_at timestamptz NOT NULL DEFAULT now(),
    -- The seven days are over and the earlier runs went with them.
    swept boolean NOT NULL DEFAULT false
);

CREATE FUNCTION evidence_start(feature uuid) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    INSERT INTO evidence_countdowns(feature_id) VALUES(feature) ON CONFLICT DO NOTHING;
    UPDATE outputs o SET expires_at=now()+interval '7 days' FROM runs r
    WHERE r.id=o.run_id AND r.feature_id=feature AND o.evidence AND o.expires_at='infinity';
END $$;

-- What is already gone stays gone.
CREATE FUNCTION evidence_hold(feature uuid) RETURNS void LANGUAGE plpgsql AS $$
BEGIN
    DELETE FROM evidence_countdowns WHERE feature_id=feature;
    UPDATE outputs o SET expires_at='infinity' FROM runs r
    WHERE r.id=o.run_id AND r.feature_id=feature AND o.evidence AND o.bytes IS NOT NULL
        AND o.expires_at>clock_timestamp();
END $$;

-- The seven days start when the feature's sprint freezes its spec. A spec
-- that arrives frozen by an import, or was frozen by hand, starts nothing.
CREATE FUNCTION evidence_frozen() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM evidence_start(feature_id) FROM runs WHERE id=NEW.run_id AND feature_id IS NOT NULL;
    RETURN NULL;
END $$;
CREATE TRIGGER evidence_frozen AFTER INSERT ON delivery_documents
    FOR EACH ROW EXECUTE FUNCTION evidence_frozen();

-- Or when the card is marked shipped or retired. A card reopened before the
-- files went holds them again.
CREATE FUNCTION evidence_card() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    -- Dropped after its seven days: its numbers get seven days of their own.
    IF NEW.status='retired' AND OLD.status NOT IN ('shipped','retired') THEN
        UPDATE evidence_countdowns SET started_at=now(),swept=false WHERE feature_id=NEW.id AND swept;
    END IF;
    IF NEW.status IN ('shipped','retired') AND OLD.status NOT IN ('shipped','retired') THEN
        PERFORM evidence_start(NEW.id);
    ELSIF OLD.status IN ('shipped','retired') AND NEW.status NOT IN ('shipped','retired') THEN
        PERFORM evidence_hold(NEW.id);
    END IF;
    RETURN NULL;
END $$;
CREATE TRIGGER evidence_card AFTER UPDATE OF status ON features
    FOR EACH ROW EXECUTE FUNCTION evidence_card();

-- New work on an open card holds its files again, until it freezes a spec or
-- the card closes. A job's follow-up is not new work.
CREATE FUNCTION evidence_work() RETURNS trigger LANGUAGE plpgsql AS $$
BEGIN
    PERFORM evidence_hold(id) FROM features WHERE id=NEW.feature_id AND status NOT IN ('shipped','retired');
    RETURN NULL;
END $$;
CREATE TRIGGER evidence_work AFTER INSERT ON runs
    FOR EACH ROW WHEN (NEW.feature_id IS NOT NULL AND NEW.kind IN ('build','sprint') AND NEW.job_parent IS NULL)
    EXECUTE FUNCTION evidence_work();

-- The files of a sprint, mini-sprint or Build on a feature are its evidence.
-- Added after the seven days began, a file has seven days of its own.
CREATE FUNCTION evidence_file() RETURNS trigger LANGUAGE plpgsql AS $$
DECLARE feature uuid;
BEGIN
    SELECT feature_id INTO feature FROM runs WHERE id=NEW.run_id AND kind IN ('build','sprint');
    IF feature IS NOT NULL THEN
        NEW.evidence := true;
        NEW.expires_at := CASE WHEN EXISTS(SELECT FROM evidence_countdowns WHERE feature_id=feature)
                OR EXISTS(SELECT FROM features WHERE id=feature AND status IN ('shipped','retired'))
            THEN now()+interval '7 days' ELSE 'infinity' END;
    END IF;
    RETURN NEW;
END $$;
CREATE TRIGGER evidence_file BEFORE INSERT ON outputs
    FOR EACH ROW EXECUTE FUNCTION evidence_file();

-- Evidence has no Keep, and a held file has no date to show.
CREATE OR REPLACE FUNCTION output_info(id uuid, name text, kind text, expires_at timestamptz,
    kept_at timestamptz, drive_round integer, size integer, finished boolean)
RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object(
        'id',id, 'name',name, 'kind',kind, 'url','/api/outputs/'||id,
        'expires_at',nullif(expires_at,'infinity'), 'kept_at',kept_at, 'drive_round',drive_round,
        'deadline_passed',expires_at<=statement_timestamp(), 'expired',NOT live,
        'size',CASE WHEN live THEN size ELSE 0 END,
        'evidence',file.evidence, 'moved_to',file.moved_to,
        'can_keep',live AND finished AND NOT file.evidence)
    FROM (SELECT size IS NOT NULL AND
        (kept_at IS NOT NULL OR expires_at>statement_timestamp()) AS live) availability,
        (SELECT o.evidence,o.moved_to FROM outputs o WHERE o.id=output_info.id) file
$$;

-- Work holds its earlier runs until its seven days are over and swept.
CREATE FUNCTION evidence_pending(feature uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT coalesce(
        (SELECT NOT swept FROM evidence_countdowns WHERE feature_id=feature),
        (SELECT status NOT IN ('shipped','retired') FROM features WHERE id=feature),
        false)
$$;

-- Whether a run that is not the current result still stays: the work that made
-- it goes on, or later work that could yet be dropped would fall back to it.
CREATE FUNCTION benchmark_held(run uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS(SELECT FROM benchmark_runs r
    CROSS JOIN LATERAL (
        SELECT r.feature_id AS feature
        UNION ALL
        -- Work whose fallback this run is: the last one by anyone else.
        SELECT p.feature_id FROM benchmark_runs p
        WHERE p.benchmark_id=r.benchmark_id AND p.feature_id IS DISTINCT FROM r.feature_id
            AND NOT EXISTS(SELECT FROM benchmark_runs n WHERE n.benchmark_id=r.benchmark_id
                AND n.feature_id IS DISTINCT FROM p.feature_id
                AND (n.measured_at,n.seq)>(r.measured_at,r.seq))
    ) holder
    WHERE r.id=run AND evidence_pending(holder.feature))
$$;

-- Earlier runs nothing holds are deleted.
CREATE FUNCTION benchmark_prune(project uuid) RETURNS void LANGUAGE sql AS $$
    DELETE FROM benchmark_runs r USING benchmarks b
    WHERE b.id=r.benchmark_id AND b.project_id=project
        AND r.id<>(SELECT id FROM benchmark_runs WHERE benchmark_id=b.id
            ORDER BY measured_at DESC,seq DESC LIMIT 1)
        AND NOT benchmark_held(r.id);
    DELETE FROM benchmarks b WHERE b.project_id=project
        AND NOT EXISTS(SELECT FROM benchmark_runs WHERE benchmark_id=b.id);
$$;

-- Seven days are over. A dropped feature's runs all go, current ones too, and
-- those benchmarks fall back to what other work measured last.
CREATE FUNCTION evidence_sweep() RETURNS void LANGUAGE plpgsql AS $$
DECLARE ended uuid[];
BEGIN
    WITH due AS (
        UPDATE evidence_countdowns SET swept=true
        WHERE NOT swept AND started_at+interval '7 days'<=now() RETURNING feature_id)
    SELECT array_agg(feature_id) INTO ended FROM due;
    IF ended IS NULL THEN
        RETURN;
    END IF;
    DELETE FROM benchmark_runs r USING features f
    WHERE f.id=r.feature_id AND f.status='retired' AND r.feature_id=ANY(ended);
    PERFORM benchmark_prune(p.project_id)
    FROM (SELECT DISTINCT project_id FROM features WHERE id=ANY(ended)) p;
END $$;

-- The upgrade. Files there before keep the expiry they have, but for those of
-- a feature still in work: they follow the new rule.
UPDATE outputs o SET evidence=true
FROM runs r JOIN features f ON f.id=r.feature_id
WHERE r.id=o.run_id AND r.kind IN ('build','sprint') AND f.status NOT IN ('shipped','retired')
    AND o.kept_at IS NULL AND o.bytes IS NOT NULL AND o.expires_at>now();

-- An open card whose spec froze after its last work already counts from then.
INSERT INTO evidence_countdowns(feature_id,started_at)
SELECT f.id,max(s.updated_at) FROM features f
JOIN runs r ON r.feature_id=f.id
JOIN delivery_documents d ON d.run_id=r.id
JOIN documents s ON s.id=d.spec_id
WHERE f.status NOT IN ('shipped','retired')
GROUP BY f.id
HAVING max(s.updated_at)>(SELECT max(w.created_at) FROM runs w
    WHERE w.feature_id=f.id AND w.kind IN ('build','sprint') AND w.job_parent IS NULL);

UPDATE outputs o SET expires_at=coalesce(c.started_at+interval '7 days','infinity')
FROM runs r LEFT JOIN evidence_countdowns c ON c.feature_id=r.feature_id
WHERE r.id=o.run_id AND o.evidence;
