-- A card ships with its whole spec, not with each build (Decision #161).
-- built: the spec is built, and the next release with its merged work ships it.
ALTER TABLE delivery_cards DROP CONSTRAINT delivery_cards_state_check;
ALTER TABLE delivery_cards ADD CONSTRAINT delivery_cards_state_check
        CHECK (state IN ('shipped','asked','built','kept','left','settled')),
    -- The first release with this delivery's merged work in it.
    ADD COLUMN release_id uuid REFERENCES releases ON DELETE SET NULL;

-- Whether the app publishes this project's releases: then they ship its cards.
CREATE FUNCTION project_releases(project uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT EXISTS(SELECT FROM releases WHERE project_id=project AND (status='published' OR step='done'))
$$;

-- As in 0105. Work that was reopened and then cancelled no longer hides it.
CREATE OR REPLACE VIEW open_cards AS
    SELECT k.* FROM delivery_cards k JOIN runs r ON r.id=k.run_id AND r.status='verified'
    WHERE k.state IN ('asked','built','kept','left')
      AND NOT EXISTS (SELECT FROM delivery_cards newer JOIN runs n ON n.id=newer.run_id AND n.status<>'cancelled'
          WHERE newer.feature_id=k.feature_id AND (newer.created_at,newer.run_id)>(k.created_at,k.run_id));

-- The latest release with work of this card, and what of it is in there: the
-- titles of the specs that were frozen with that work.
CREATE FUNCTION card_release(feature uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_build_object('version',v.version,'parts',(
        SELECT coalesce(jsonb_agg(d.title ORDER BY p.created_at),'[]')
        FROM delivery_cards p JOIN delivery_documents x ON x.run_id=p.run_id JOIN documents d ON d.id=x.spec_id
        WHERE p.feature_id=feature AND p.release_id=v.id))
    FROM delivery_cards k JOIN features f ON f.id=k.feature_id JOIN releases v ON v.id=k.release_id
    WHERE k.feature_id=feature AND CASE f.status WHEN 'shipped' THEN k.state='shipped'
        ELSE k.state IN ('asked','built','kept','left') END
    ORDER BY k.created_at DESC,k.run_id DESC LIMIT 1
$$;

-- The pull requests of a delivery; of a sprint, those of its units too.
CREATE FUNCTION delivery_pulls(run uuid) RETURNS SETOF pull_requests LANGUAGE sql STABLE AS $$
    SELECT p.* FROM pull_requests p
    WHERE (p.run_id=$1 OR p.run_id IN (SELECT u.id FROM runs u WHERE u.sprint_run=$1)) AND granting_sprint(p.run_id)=$1
$$;

-- Whether a delivery without a pull request holds nothing up: later work in its
-- chat has it, or a person closed its pull request or its chat.
CREATE FUNCTION delivery_over(run uuid) RETURNS boolean LANGUAGE sql STABLE AS $$
    SELECT (c.closed_at IS NOT NULL AND NOT c.auto_close)
        OR EXISTS(SELECT FROM delivery_pulls(k.run_id) p WHERE p.state='closed')
        OR EXISTS(SELECT FROM delivery_cards n JOIN runs l ON l.id=n.run_id
            WHERE n.feature_id=k.feature_id AND l.conversation_id=r.conversation_id AND l.status='verified'
              AND (n.created_at,n.run_id)>(k.created_at,k.run_id))
    FROM delivery_cards k JOIN runs r ON r.id=k.run_id JOIN conversations c ON c.id=r.conversation_id
    WHERE k.run_id=$1
$$;

-- Work on a card that is not over. Work that waits at a limit or for an answer
-- counts; one whose question a later turn took over does not.
CREATE FUNCTION card_under_way(feature uuid) RETURNS uuid LANGUAGE sql STABLE AS $$
    SELECT r.id FROM runs r WHERE r.feature_id=$1 AND r.delivery IS NOT NULL AND r.sprint_run IS NULL
        AND (r.status IN ('queued','running')
            OR (r.status='blocked' AND NOT r.cancel_requested AND (r.resume_at IS NOT NULL
                OR (r.question IS NOT NULL AND NOT r.question_set_aside
                    AND (r.delivery->>'stage' IN ('limited','escalated')
                        OR EXISTS(SELECT FROM check_in i WHERE i.id=r.id))))))
    ORDER BY r.created_at DESC,r.id LIMIT 1
$$;

-- What keeps a built card out of the next release (releases::cards), as of now.
-- Null when nothing does. A chat is named only to its owner.
CREATE FUNCTION card_waits(feature uuid, viewer text) RETURNS jsonb LANGUAGE sql STABLE AS $$
    WITH parts AS (
        SELECT k.run_id,k.created_at,r.diff FROM delivery_cards k JOIN runs r ON r.id=k.run_id AND r.status='verified'
        WHERE k.feature_id=$1 AND k.state IN ('asked','built','kept','left') AND k.release_id IS NULL
    )
    SELECT jsonb_strip_nulls(jsonb_build_object('text',w.text,'url',w.url,
        'run_id',CASE WHEN c.owner_login=$2 THEN r.id END,'conversation_id',CASE WHEN c.owner_login=$2 THEN c.id END))
    FROM (
        SELECT 1 AS place,k.created_at,k.run_id,'Waits for PR #'||p.number||', not merged yet' AS text,
            'https://github.com/'||p.repository||'/pull/'||p.number AS url
        FROM parts k CROSS JOIN LATERAL delivery_pulls(k.run_id) p
        WHERE p.state='open' AND NOT EXISTS(SELECT FROM merges m WHERE m.pull_request=p.id AND m.state='merged')
        UNION ALL
        SELECT 2,k.created_at,k.run_id,'Waits for approved work in another chat that has no pull request',NULL
        FROM parts k WHERE k.diff<>'' AND NOT delivery_over(k.run_id)
            AND NOT EXISTS(SELECT FROM open_cards o WHERE o.run_id=k.run_id)
            AND NOT EXISTS(SELECT FROM delivery_pulls(k.run_id))
        UNION ALL
        SELECT 3,now(),card_under_way($1),'Waits for other work on it that is not finished',NULL
    ) w JOIN runs r ON r.id=w.run_id JOIN conversations c ON c.id=r.conversation_id
    ORDER BY w.place,w.created_at,w.url LIMIT 1
$$;

-- As in 0105, with the release and what a built card waits for. Only the
-- person whose work it was reads this.
CREATE OR REPLACE FUNCTION delivery_card_item(run uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_strip_nulls(jsonb_build_object('state',k.state,'left',CASE WHEN k.state='left' THEN k.remaining END,
        'release',(SELECT version FROM releases WHERE id=k.release_id),
        'waits',CASE WHEN k.state='built' THEN card_waits(f.id,(SELECT c.owner_login
            FROM runs r JOIN conversations c ON c.id=r.conversation_id WHERE r.id=run)) END,
        'feature',feature_reference(f.project_id,f.id),
        'pull_request',(SELECT jsonb_build_object('number',p.number,'url','https://github.com/'||p.repository||'/pull/'||p.number)
            FROM pull_requests p WHERE p.run_id=run AND p.state='open')))
    FROM delivery_cards k JOIN features f ON f.id=k.feature_id
    WHERE k.run_id=run AND CASE WHEN k.state='shipped' THEN f.status='shipped'
        ELSE EXISTS(SELECT FROM open_cards o WHERE o.run_id=run) END
$$;

-- Questions that no longer apply go. A build without PLN never said whether it
-- was the whole spec, so its row goes and the one before it speaks for the card
-- again. Where the app releases, the release answers the rest.
DELETE FROM delivery_cards k USING runs r
    WHERE r.id=k.run_id AND k.state='asked' AND r.delivery->>'conclusion' IS NULL;
UPDATE delivery_cards k SET state='built' FROM features f
    WHERE f.id=k.feature_id AND k.state='asked' AND project_releases(f.project_id);
