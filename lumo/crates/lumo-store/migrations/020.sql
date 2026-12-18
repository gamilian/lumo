ALTER TABLE task_meta ADD COLUMN inbox_hash TEXT;
-- Replay bindings are local to this data root. Never use them for live traffic.
CREATE TABLE replay_bindings (
    scope TEXT PRIMARY KEY,
    location TEXT UNIQUE NOT NULL,
    owner TEXT,
    thread_id TEXT UNIQUE REFERENCES threads(id)
) STRICT;
CREATE TABLE replay_inbox (
    seq INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    app TEXT NOT NULL,
    tenant TEXT NOT NULL,
    message_id TEXT NOT NULL,
    scope TEXT NOT NULL REFERENCES replay_bindings(scope),
    event TEXT NOT NULL,
    received_boot TEXT NOT NULL,
    received_boundary INTEGER NOT NULL,
    request_id TEXT UNIQUE,
    digest TEXT,
    receipt TEXT,
    UNIQUE(app, tenant, message_id),
    CHECK ((request_id IS NULL) = (receipt IS NULL) AND (request_id IS NULL) = (digest IS NULL))
) STRICT;
CREATE INDEX replay_pending ON replay_inbox(scope,seq) WHERE request_id IS NULL;
CREATE INDEX replay_order ON replay_inbox(seq) WHERE request_id IS NULL;
PRAGMA user_version = 20;
