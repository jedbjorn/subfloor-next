-- What an approved delivery meant for its Roadmap card (src/delivery/card.rs).
-- One row per delivery, written with its ending: the person is asked once,
-- whatever happens to the server or the page. Deliveries that ended before
-- this have no row, so nobody is asked about them.
CREATE TABLE delivery_cards (
    run_id uuid PRIMARY KEY REFERENCES runs ON DELETE CASCADE,
    feature_id uuid NOT NULL REFERENCES features ON DELETE CASCADE,
    -- shipped: the card moved. asked: no Live drive, the person decides.
    -- kept: they keep it open to verify. left: PLN said what is missing.
    -- settled: the card was shipped or retired some other way first.
    state text NOT NULL CHECK (state IN ('shipped','asked','kept','left','settled')),
    remaining text CHECK (length(remaining) BETWEEN 1 AND 400),
    CHECK (state<>'left' OR remaining IS NOT NULL),
    -- Where the card stood when the server shipped it by itself.
    moved_from text,
    created_at timestamptz NOT NULL DEFAULT clock_timestamp()
);
CREATE INDEX delivery_cards_feature ON delivery_cards(feature_id,created_at DESC);

-- The latest delivery of a card speaks for it, while its approval stands.
CREATE VIEW open_cards AS
    SELECT k.* FROM delivery_cards k JOIN runs r ON r.id=k.run_id AND r.status='verified'
    WHERE k.state IN ('asked','kept','left')
      AND NOT EXISTS (SELECT FROM delivery_cards newer WHERE newer.feature_id=k.feature_id
          AND (newer.created_at,newer.run_id)>(k.created_at,k.run_id));

-- The question, for the person whose work it was.
CREATE VIEW waiting_cards AS
    SELECT k.run_id,k.feature_id,k.created_at,c.id AS conversation_id,c.project_id,c.owner_login AS login
    FROM open_cards k JOIN runs r ON r.id=k.run_id JOIN conversations c ON c.id=r.conversation_id
    JOIN members m ON m.project_id=c.project_id AND m.login=c.owner_login
    WHERE k.state='asked';

-- What the conclusion says about the card. Nothing once it no longer holds.
CREATE FUNCTION delivery_card_item(run uuid) RETURNS jsonb LANGUAGE sql STABLE AS $$
    SELECT jsonb_strip_nulls(jsonb_build_object('state',k.state,'left',CASE WHEN k.state='left' THEN k.remaining END,
        'feature',feature_reference(f.project_id,f.id),
        'pull_request',(SELECT jsonb_build_object('number',p.number,'url','https://github.com/'||p.repository||'/pull/'||p.number)
            FROM pull_requests p WHERE p.run_id=run AND p.state='open')))
    FROM delivery_cards k JOIN features f ON f.id=k.feature_id
    WHERE k.run_id=run AND CASE WHEN k.state='shipped' THEN f.status='shipped'
        ELSE EXISTS(SELECT FROM open_cards o WHERE o.run_id=run) END
$$;
