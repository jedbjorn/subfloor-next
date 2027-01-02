    SELECT jsonb_build_object('id',id,'delivered',delivered,'release',release)
    FROM (SELECT f.id,
        (SELECT jsonb_strip_nulls(jsonb_build_object('left',CASE WHEN k.state='left' THEN k.remaining END,
            'built',CASE WHEN k.state='built' THEN true END,
            'waits',CASE WHEN k.state='built' THEN card_waits(f.id,$2) END))
         FROM open_cards k WHERE k.feature_id=f.id) AS delivered, card_release(f.id) AS release
        FROM features f WHERE project_id=$1 AND ($5::uuid IS NULL OR f.id=$5)
          AND EXISTS(SELECT FROM delivery_cards k WHERE k.feature_id=f.id)) d
    WHERE delivered IS NOT NULL OR release IS NOT NULL
