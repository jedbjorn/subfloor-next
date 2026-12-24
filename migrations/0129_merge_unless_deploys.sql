-- A project where nobody has said yet whether merging deploys merges like one
-- where it does not. Sprints and mini-sprints whose merge waited for that
-- answer may merge now, as their owner's launch. Not work the person stopped
-- or paused, or whose pull request they took a merge back from: that still
-- waits for their word. Merges they kept or paused never waited for this
-- answer. The server looks at what may merge when it starts.
INSERT INTO merge_grants(project_id,kind,sprint_run_id,repository,granted_by,via)
    SELECT c.project_id,'sprint',r.id,g.repository,c.owner_login,'launch'
    FROM runs r JOIN conversations c ON c.id=r.conversation_id
    JOIN projects p ON p.id=c.project_id AND p.merge_deploys IS NULL
    JOIN github_projects g ON g.project_id=c.project_id AND g.repository<>''
    WHERE r.merge_asks AND NOT r.cancel_requested AND NOT r.on_hold
      AND NOT EXISTS(SELECT FROM merge_grants w JOIN pull_requests q ON q.id=w.pr_id
          WHERE w.revoked_at IS NOT NULL AND granting_sprint(q.run_id)=r.id)
    ON CONFLICT DO NOTHING;
ALTER TABLE runs DROP COLUMN merge_asks;
