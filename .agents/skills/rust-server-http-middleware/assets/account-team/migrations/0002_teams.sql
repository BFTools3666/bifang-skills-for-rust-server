CREATE TABLE organizations (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    owner_id TEXT NOT NULL UNIQUE REFERENCES accounts(id)
);

CREATE TABLE team_members (
    id TEXT PRIMARY KEY NOT NULL,
    organization_id TEXT NOT NULL REFERENCES organizations(id),
    account_id TEXT NOT NULL REFERENCES accounts(id),
    nickname TEXT NOT NULL DEFAULT '',
    active INTEGER NOT NULL DEFAULT 1 CHECK (active IN (0, 1)),
    version INTEGER NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, account_id),
    UNIQUE (organization_id, id)
);
CREATE INDEX team_members_account ON team_members(account_id, active);

CREATE TABLE team_roles (
    id TEXT PRIMARY KEY NOT NULL,
    organization_id TEXT NOT NULL REFERENCES organizations(id),
    code TEXT NOT NULL,
    name TEXT NOT NULL,
    protected INTEGER NOT NULL DEFAULT 0 CHECK (protected IN (0, 1)),
    version INTEGER NOT NULL DEFAULT 1 CHECK (version > 0),
    UNIQUE (organization_id, code),
    UNIQUE (organization_id, id)
);

CREATE TABLE team_role_permissions (
    role_id TEXT NOT NULL REFERENCES team_roles(id) ON DELETE CASCADE,
    code TEXT NOT NULL,
    PRIMARY KEY (role_id, code)
);

CREATE TABLE team_member_roles (
    organization_id TEXT NOT NULL,
    member_id TEXT NOT NULL,
    role_id TEXT NOT NULL,
    PRIMARY KEY (member_id, role_id),
    FOREIGN KEY (organization_id, member_id) REFERENCES team_members(organization_id, id),
    FOREIGN KEY (organization_id, role_id) REFERENCES team_roles(organization_id, id) ON DELETE CASCADE
);
CREATE INDEX team_member_roles_role ON team_member_roles(organization_id, role_id);

CREATE TABLE team_selections (
    account_id TEXT PRIMARY KEY NOT NULL,
    organization_id TEXT NOT NULL,
    FOREIGN KEY (organization_id, account_id) REFERENCES team_members(organization_id, account_id)
);

CREATE TABLE team_invitations (
    id TEXT PRIMARY KEY NOT NULL,
    organization_id TEXT NOT NULL REFERENCES organizations(id),
    account_id TEXT NOT NULL REFERENCES accounts(id),
    status TEXT NOT NULL CHECK (status IN ('pending', 'accepted', 'rejected', 'revoked')),
    version INTEGER NOT NULL DEFAULT 1 CHECK (version > 0),
    expires_at INTEGER NOT NULL,
    UNIQUE (organization_id, account_id)
);
CREATE INDEX team_invitations_account ON team_invitations(account_id, id);

CREATE VIEW active_team_members AS
SELECT m.id, m.account_id, m.organization_id, COALESCE(NULLIF(m.nickname, ''), a.display_name) AS display_name,
       (m.account_id = o.owner_id) AS owner, m.version
FROM team_members m
JOIN accounts a ON a.id = m.account_id AND a.enabled = 1
JOIN organizations o ON o.id = m.organization_id
WHERE m.active = 1;
