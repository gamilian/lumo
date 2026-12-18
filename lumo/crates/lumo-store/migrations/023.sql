ALTER TABLE task_meta ADD COLUMN admission_hash TEXT;
ALTER TABLE feishu_connection ADD COLUMN review INTEGER NOT NULL DEFAULT 0;
-- No backfill. A v22 observation never grants task admission, even on redelivery.
CREATE TABLE feishu_scopes (
    scope TEXT PRIMARY KEY,
    location TEXT NOT NULL UNIQUE,
    owner TEXT,
    thread_id TEXT UNIQUE REFERENCES threads(id)
) STRICT;
CREATE TABLE feishu_pending (
    seq INTEGER PRIMARY KEY REFERENCES feishu_received(seq),
    id TEXT NOT NULL UNIQUE,
    scope TEXT NOT NULL REFERENCES feishu_scopes(scope),
    app TEXT NOT NULL, tenant TEXT NOT NULL, bot TEXT NOT NULL,
    received_boot TEXT NOT NULL, received_boundary INTEGER NOT NULL,
    request_id TEXT UNIQUE, digest TEXT, receipt TEXT,
    CHECK((request_id IS NULL) = (digest IS NULL) AND (digest IS NULL) = (receipt IS NULL))
) STRICT;
CREATE INDEX feishu_pending_app ON feishu_pending(app,tenant,bot,seq) WHERE request_id IS NULL;
CREATE INDEX feishu_pending_scope ON feishu_pending(scope,seq) WHERE request_id IS NULL;
DROP VIEW replay_workbench;
CREATE VIEW replay_workbench AS
 SELECT t.id FROM threads t WHERE t.codex IS NULL AND t.project IS NULL
 AND NOT EXISTS(SELECT 1 FROM replay_bindings b WHERE b.thread_id=t.id)
 AND NOT EXISTS(SELECT 1 FROM feishu_scopes s WHERE s.thread_id=t.id);
PRAGMA user_version = 23;
