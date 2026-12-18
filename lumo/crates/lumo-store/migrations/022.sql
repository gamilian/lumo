ALTER TABLE task_meta ADD COLUMN connection_hash TEXT;
CREATE TABLE feishu_connection (
    singleton INTEGER PRIMARY KEY CHECK(singleton=1),
    version INTEGER NOT NULL,
    app TEXT NOT NULL, tenant TEXT NOT NULL, bot TEXT NOT NULL,
    generation TEXT
) STRICT;
INSERT INTO feishu_connection VALUES(1,0,'','','',NULL);
CREATE TABLE feishu_controls (
    request_id TEXT PRIMARY KEY, digest TEXT NOT NULL, version INTEGER NOT NULL
) STRICT;
-- These are observation records only. Never resolve them through replay bindings.
CREATE TABLE feishu_received (
    seq INTEGER PRIMARY KEY,
    app TEXT NOT NULL, tenant TEXT NOT NULL, message_id TEXT NOT NULL,
    generation TEXT NOT NULL, event TEXT NOT NULL,
    received_ms INTEGER NOT NULL,
    UNIQUE(app,tenant,message_id)
) STRICT;
CREATE INDEX feishu_by_time ON feishu_received(app,tenant,seq);
PRAGMA user_version = 22;
