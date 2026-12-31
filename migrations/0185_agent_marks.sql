-- What the agent of this turn marked with `sc`, by command word (src/marks.rs).
ALTER TABLE runs ADD COLUMN marks jsonb;

-- What REV still wants in a round: its reason, or the findings that hold the work.
CREATE FUNCTION objections(round jsonb) RETURNS text LANGUAGE sql IMMUTABLE AS $$
    SELECT coalesce(nullif(trim(round->>'gaps'),''),(
        SELECT string_agg(concat_ws(' ',f->>'title',f->>'body'),E'\n' ORDER BY n)
        FROM jsonb_array_elements(round->'findings') WITH ORDINALITY AS findings(f,n)
        WHERE f->>'severity' IN ('high','medium')))
$$;

-- REV's word on the card was read from its reply: "None" meant nothing is left.
-- Now an empty text does. What was approved stays approved.
DO $$
DECLARE work record;
BEGIN
    FOR work IN SELECT r.id,r.review_fingerprint AS seal,r.review_fingerprint=reviewed_version(r) AS sealed
        FROM runs r WHERE jsonb_typeof(r.delivery->'rounds')='array'
          AND EXISTS(SELECT FROM jsonb_array_elements(r.delivery->'rounds') round
                     WHERE round->>'left' ~* '^\s*(none|nothing|n/a)\.*\s*$')
    LOOP
        UPDATE runs SET delivery=jsonb_set(delivery,'{rounds}',(
            SELECT jsonb_agg(CASE WHEN round->>'left' ~* '^\s*(none|nothing|n/a)\.*\s*$'
                THEN round||'{"left":""}' ELSE round END ORDER BY n)
            FROM jsonb_array_elements(delivery->'rounds') WITH ORDINALITY AS rounds(round,n)))
        WHERE id=work.id;
        IF work.sealed THEN
            UPDATE runs r SET review_fingerprint=reviewed_version(r) WHERE r.id=work.id;
            UPDATE github_receipts g SET fingerprint=r.review_fingerprint FROM runs r
            WHERE r.id=work.id AND g.run_id=r.id AND g.fingerprint=work.seal;
        END IF;
    END LOOP;
END $$;
