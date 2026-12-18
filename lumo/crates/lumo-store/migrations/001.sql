CREATE TABLE host (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    server_id TEXT NOT NULL,
    epoch TEXT NOT NULL,
    version INTEGER NOT NULL DEFAULT 0,
    schema_hash TEXT NOT NULL
) STRICT;

CREATE TABLE projects (
    path TEXT PRIMARY KEY,
    version INTEGER NOT NULL UNIQUE
) STRICT;

CREATE TABLE receipts (
    request_id TEXT PRIMARY KEY,
    original_path TEXT NOT NULL,
    expected_version INTEGER NOT NULL,
    version INTEGER NOT NULL REFERENCES projects(version)
) STRICT;
PRAGMA user_version = 1;
