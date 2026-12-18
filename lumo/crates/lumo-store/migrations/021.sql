ALTER TABLE task_meta ADD COLUMN links_hash TEXT;
CREATE TABLE replay_links (
 singleton INTEGER PRIMARY KEY CHECK(singleton=1),
 version INTEGER NOT NULL CHECK(version>=0),
 active TEXT REFERENCES replay_bindings(scope)
) STRICT;
INSERT INTO replay_links VALUES(1,0,NULL);
-- thread_id always identifies the conversation created by this chat.
ALTER TABLE replay_bindings ADD COLUMN selected TEXT REFERENCES threads(id);
ALTER TABLE replay_bindings ADD COLUMN binding INTEGER NOT NULL DEFAULT 0;
ALTER TABLE replay_inbox ADD COLUMN work_target TEXT REFERENCES threads(id);
ALTER TABLE replay_inbox ADD COLUMN link_version INTEGER;
ALTER TABLE replay_inbox ADD COLUMN binding INTEGER NOT NULL DEFAULT 0;
ALTER TABLE replay_inbox ADD COLUMN is_link INTEGER NOT NULL DEFAULT 0;
CREATE TABLE replay_tickets (
 scope TEXT PRIMARY KEY REFERENCES replay_bindings(scope),
 id TEXT NOT NULL UNIQUE REFERENCES replay_inbox(id),
 version INTEGER NOT NULL,
 issued INTEGER NOT NULL,
 deadline INTEGER NOT NULL,
 expires INTEGER NOT NULL
) STRICT;
CREATE TABLE replay_link_receipts (
 request_id TEXT PRIMARY KEY, digest TEXT NOT NULL, receipt TEXT NOT NULL
) STRICT;
CREATE INDEX replay_messages ON replay_inbox(seq) WHERE is_link=0 AND request_id IS NULL;
CREATE INDEX replay_messages_scope ON replay_inbox(scope,seq) WHERE is_link=0 AND request_id IS NULL;
CREATE VIEW replay_workbench AS
 SELECT t.id FROM threads t WHERE t.codex IS NULL AND t.project IS NULL
 AND NOT EXISTS(SELECT 1 FROM replay_bindings b WHERE b.thread_id=t.id);
PRAGMA user_version = 21;
