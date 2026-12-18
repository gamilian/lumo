ALTER TABLE task_meta ADD COLUMN defaults_hash TEXT;
CREATE TABLE codex_defaults (
    project TEXT PRIMARY KEY,
    version INTEGER NOT NULL CHECK (version > 0),
    model TEXT NOT NULL,
    supervised INTEGER NOT NULL CHECK (supervised IN (0,1)),
    prefer_queue INTEGER NOT NULL CHECK (prefer_queue IN (0,1))
) STRICT;
CREATE TABLE defaults_receipts (
    request_id TEXT PRIMARY KEY,
    digest TEXT NOT NULL,
    version INTEGER NOT NULL
) STRICT;
PRAGMA user_version = 19;
