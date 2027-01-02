-- A paused run, unit or sprint holds merges it was already granted, with the
-- grant left live until the work is resumed or Pause merges revokes it.
ALTER TABLE pull_requests DROP CONSTRAINT pull_requests_merge_wait_check,
    ADD CONSTRAINT pull_requests_merge_wait_check CHECK (merge_wait IN ('checks_running',
        'checks_failed','approval','blocked','rule','behind','conflicted','head_moved','github',
        'closed','binding','authority','approval_changed','refused','review','overlaps','answered','paused'));
