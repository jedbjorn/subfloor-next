-- The same text-free receipts feed private progress, learning and reports.
-- One indexed lookup per selected assignment, at most 16 batches. A reply
-- stops the human clock on submission, even if sending it takes longer.
CREATE FUNCTION operator_waits(assignment uuid, thread uuid) RETURNS jsonb
LANGUAGE sql STABLE STRICT AS $$
    SELECT jsonb_agg(jsonb_build_array(
        run_ms(q.created_at),
        run_ms(least(q.submitted_at, q.closed_at, q.expires_at, statement_timestamp())),
        CASE WHEN q.status='pending' AND q.expires_at>statement_timestamp()
            THEN run_ms(q.expires_at) END
    ) ORDER BY q.created_at)
    FROM run_questions q
    WHERE q.run_id=assignment AND q.conversation_id=thread
      AND q.created_at BETWEEN 'epoch' AND statement_timestamp()
      AND q.expires_at<=q.created_at+interval '5 minutes'
      AND CASE q.status
          WHEN 'pending' THEN q.submitted_at IS NULL AND EXISTS (SELECT FROM active_questions a WHERE a.id=q.id)
          WHEN 'expired' THEN q.submitted_at IS NULL
          WHEN 'interrupted' THEN true
          ELSE q.submitted_at IS NOT NULL END
$$;
