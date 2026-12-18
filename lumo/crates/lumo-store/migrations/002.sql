CREATE TABLE task_meta (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    schema_hash TEXT NOT NULL,
    cursor INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE threads (
    id TEXT PRIMARY KEY,
    project TEXT REFERENCES projects(path),
    workspace TEXT NOT NULL,
    version INTEGER NOT NULL,
    boundary INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE TABLE runs (
    seq INTEGER PRIMARY KEY,
    id TEXT UNIQUE NOT NULL,
    thread_id TEXT NOT NULL REFERENCES threads(id),
    state TEXT NOT NULL,
    blocking INTEGER NOT NULL CHECK (blocking IN (0,1))
) STRICT;
CREATE UNIQUE INDEX one_owner ON runs(thread_id) WHERE blocking=1;
CREATE INDEX run_history ON runs(thread_id,seq);
CREATE TABLE task_receipts (
    request_id TEXT PRIMARY KEY,
    digest TEXT NOT NULL,
    receipt TEXT NOT NULL
) STRICT;
PRAGMA user_version=2;
