-- v1's flag priority, back as a field. Medium is the plain case and is not
-- shown. An import kept the original value in its ledger: projects at work
-- get it back. One that can still be undone is left as it was imported.
ALTER TABLE flags ADD COLUMN priority text NOT NULL DEFAULT 'medium'
    CHECK (priority IN ('high','medium','low'));

UPDATE flags f SET priority=lower(l.details->>'priority')
FROM legacy_items l JOIN legacy_imports i ON i.id=l.import_id AND i.undone_at IS NULL
WHERE l.kind='flag' AND l.id=f.id AND i.project_id=f.project_id
  AND lower(l.details->>'priority') IN ('high','low')
  AND EXISTS(SELECT FROM conversations c WHERE c.project_id=f.project_id AND c.role IS DISTINCT FROM 'ADM');
