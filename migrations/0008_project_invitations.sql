-- An invitation permits only viewing and responding to that invitation.
-- All existing authorization checks continue to require an accepted membership.
CREATE TABLE project_invitations (
    id uuid PRIMARY KEY DEFAULT gen_random_uuid(),
    project_id uuid NOT NULL REFERENCES projects ON DELETE CASCADE,
    login text NOT NULL REFERENCES operators ON DELETE CASCADE,
    role text NOT NULL CHECK (role IN ('admin','user')),
    invited_by text NOT NULL REFERENCES operators,
    invited_at timestamptz NOT NULL DEFAULT now(),
    UNIQUE (project_id, login)
);
CREATE INDEX invitation_inbox ON project_invitations(login, invited_at DESC);
