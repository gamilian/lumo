ALTER TABLE task_meta ADD COLUMN setup_hash TEXT;
CREATE TABLE project_setup (
 project TEXT NOT NULL REFERENCES projects(path),
 source TEXT NOT NULL,
 version INTEGER NOT NULL,
 config TEXT NOT NULL,
 PRIMARY KEY(project,source)
) STRICT;
CREATE TABLE setup_receipts (
 request_id TEXT PRIMARY KEY,
 digest TEXT NOT NULL,
 version INTEGER NOT NULL
) STRICT;
CREATE TABLE resource_leases (
 owner INTEGER NOT NULL REFERENCES attempts(owner),
 resource TEXT NOT NULL,
 identity TEXT NOT NULL,
 boot TEXT NOT NULL,
 uncertain INTEGER NOT NULL DEFAULT 0,
 PRIMARY KEY(owner,resource)
) STRICT;
CREATE INDEX lease_resource ON resource_leases(resource);
PRAGMA user_version=6;
