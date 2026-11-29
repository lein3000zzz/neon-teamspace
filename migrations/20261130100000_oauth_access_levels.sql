-- How far each OAuth grant reaches. Workspace access works inside the workspaces the person
-- chose, or in every workspace of theirs, now and later. Full access acts as the person
-- wherever they may, but for what only a browser session does. A grant made before this has
-- workspace access to its one workspace, as it had.
ALTER TABLE oauth_grants
    ADD COLUMN access text NOT NULL DEFAULT 'workspaces'
        CHECK (access IN ('workspaces', 'full')),
    ADD COLUMN all_workspaces boolean NOT NULL DEFAULT false,
    ALTER COLUMN workspace_id DROP NOT NULL;
ALTER TABLE oauth_grants
    ALTER COLUMN access DROP DEFAULT,
    ALTER COLUMN all_workspaces DROP DEFAULT;

-- workspace_id names the one workspace of a grant made for one: every agent's, and the
-- person's when they chose one. Full access and every workspace name none.
ALTER TABLE oauth_grants ADD CONSTRAINT oauth_grants_reach CHECK (
    (access = 'full' AND workspace_id IS NULL AND NOT all_workspaces)
    OR (access = 'workspaces' AND NOT (all_workspaces AND workspace_id IS NOT NULL))
);
-- An agent is a member of one workspace, so a grant acting as one reaches that one alone.
ALTER TABLE oauth_grants ADD CONSTRAINT oauth_grants_agent_reach CHECK (
    user_id = person_id OR (access = 'workspaces' AND workspace_id IS NOT NULL)
);

-- oauth_grants_consent keeps one grant per client, person, identity and workspace, as before.
-- It takes NULLs as distinct, so this keeps one wider grant per client, person and identity:
-- consenting again to it replaces its access and scopes.
CREATE UNIQUE INDEX oauth_grants_consent_wide ON oauth_grants (client_id, person_id, user_id)
    WHERE workspace_id IS NULL;

-- The workspaces of a grant of several, or of one narrowed from a wider grant.
CREATE TABLE oauth_grant_workspaces (
    grant_id     uuid NOT NULL REFERENCES oauth_grants (id) ON DELETE CASCADE,
    workspace_id uuid NOT NULL REFERENCES workspaces (id) ON DELETE CASCADE,
    PRIMARY KEY (grant_id, workspace_id)
);

CREATE INDEX oauth_grant_workspaces_workspace ON oauth_grant_workspaces (workspace_id);

-- What each code and token was given. A token works within what it was given that its
-- grant still has, so consenting to more later never widens a token issued before.
ALTER TABLE oauth_codes
    ADD COLUMN access text NOT NULL DEFAULT 'workspaces'
        CHECK (access IN ('workspaces', 'full')),
    ADD COLUMN all_workspaces boolean NOT NULL DEFAULT false,
    ADD COLUMN workspace_ids uuid[] NOT NULL DEFAULT '{}';
ALTER TABLE oauth_tokens
    ADD COLUMN access text NOT NULL DEFAULT 'workspaces'
        CHECK (access IN ('workspaces', 'full')),
    ADD COLUMN all_workspaces boolean NOT NULL DEFAULT false,
    ADD COLUMN workspace_ids uuid[] NOT NULL DEFAULT '{}';

-- Every grant names its one workspace until now.
UPDATE oauth_codes c SET workspace_ids = ARRAY[g.workspace_id]
    FROM oauth_grants g WHERE g.id = c.grant_id;
UPDATE oauth_tokens t SET workspace_ids = ARRAY[g.workspace_id]
    FROM oauth_grants g WHERE g.id = t.grant_id;

ALTER TABLE oauth_codes
    ALTER COLUMN access DROP DEFAULT,
    ALTER COLUMN all_workspaces DROP DEFAULT,
    ALTER COLUMN workspace_ids DROP DEFAULT,
    ADD CONSTRAINT oauth_codes_reach CHECK (
        (access = 'full' AND NOT all_workspaces AND cardinality(workspace_ids) = 0)
        OR (access = 'workspaces' AND all_workspaces AND cardinality(workspace_ids) = 0)
        OR (access = 'workspaces' AND NOT all_workspaces AND cardinality(workspace_ids) > 0)
    );
ALTER TABLE oauth_tokens
    ALTER COLUMN access DROP DEFAULT,
    ALTER COLUMN all_workspaces DROP DEFAULT,
    ALTER COLUMN workspace_ids DROP DEFAULT,
    ADD CONSTRAINT oauth_tokens_reach CHECK (
        (access = 'full' AND NOT all_workspaces AND cardinality(workspace_ids) = 0)
        OR (access = 'workspaces' AND all_workspaces AND cardinality(workspace_ids) = 0)
        OR (access = 'workspaces' AND NOT all_workspaces AND cardinality(workspace_ids) > 0)
    );
