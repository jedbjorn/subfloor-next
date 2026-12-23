-- What v1 held when it was last read: hashes, never text. A newer export
-- then tells a change in v1 from an edit made here.
ALTER TABLE legacy_items ADD COLUMN digest text,
    DROP CONSTRAINT legacy_items_kind_check,
    ADD CONSTRAINT legacy_items_kind_check
        CHECK (kind IN ('stream','feature','document','decision','flag','task','skill'));

-- 0099 gave v1's flag priority back where a work chat had begun. Do the same
-- for every import that can no longer be undone, on flags nobody touched. An
-- import still matching its saved stamp may be undone, so it stays as it is.
UPDATE flags f SET priority=lower(l.details->>'priority')
FROM legacy_items l JOIN legacy_imports i ON i.id=l.import_id AND i.undone_at IS NULL
WHERE l.kind='flag' AND l.id=f.id AND i.project_id=f.project_id
  AND f.revision=1 AND f.priority='medium' AND lower(l.details->>'priority') IN ('high','low')
  AND (i.shared
    OR EXISTS(SELECT FROM conversations c WHERE c.project_id=i.project_id AND c.role IS DISTINCT FROM 'ADM')
    OR NOT EXISTS(SELECT FROM projects p JOIN members m ON m.project_id=p.id AND m.login='local' AND m.role='admin'
        WHERE p.id=i.project_id
          AND i.project_stamp=sha256(convert_to(jsonb_build_array(p,p.xmin,m.xmin)::text,'UTF8'))));
