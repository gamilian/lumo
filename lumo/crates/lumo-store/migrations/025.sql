ALTER TABLE threads ADD COLUMN title TEXT NOT NULL DEFAULT '';
ALTER TABLE threads ADD COLUMN pinned INTEGER NOT NULL DEFAULT 0;
ALTER TABLE threads ADD COLUMN archived INTEGER NOT NULL DEFAULT 0;
ALTER TABLE threads ADD COLUMN library_version INTEGER NOT NULL DEFAULT 0;
ALTER TABLE task_meta ADD COLUMN cards_hash TEXT;
ALTER TABLE feishu_connection ADD COLUMN cards INTEGER NOT NULL DEFAULT 0;
ALTER TABLE feishu_pending ADD COLUMN card_allowed INTEGER NOT NULL DEFAULT 0;
CREATE TABLE feishu_cards (
    seq INTEGER PRIMARY KEY REFERENCES feishu_pending(seq),
    id TEXT NOT NULL UNIQUE,
    thread_id TEXT NOT NULL REFERENCES threads(id),
    state TEXT NOT NULL CHECK(state IN ('pending','sending','active','closed','unknown','blocked','rejected')),
    generation TEXT,
    remote TEXT,
    revision TEXT,
    snapshot TEXT,
    page INTEGER NOT NULL DEFAULT 0,
    terminal INTEGER NOT NULL DEFAULT 0,
    modified INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX cards_active ON feishu_cards(modified,seq) WHERE state IN ('pending','active');
CREATE UNIQUE INDEX card_revision ON feishu_cards(revision);
CREATE INDEX cards_thread ON feishu_cards(thread_id,seq);
CREATE TABLE feishu_clicks (
    app TEXT NOT NULL, tenant TEXT NOT NULL, event TEXT NOT NULL, digest TEXT NOT NULL,
    card TEXT NOT NULL REFERENCES feishu_cards(id), actor TEXT NOT NULL, operation TEXT NOT NULL,
    PRIMARY KEY(app,tenant,event)
) STRICT;
CREATE TABLE bridge_imports (
    key TEXT PRIMARY KEY, kind TEXT NOT NULL, content TEXT NOT NULL, batch TEXT NOT NULL
) STRICT;
CREATE TRIGGER card_refresh AFTER UPDATE OF version,queue,boundary ON threads
WHEN OLD.version<>NEW.version OR OLD.queue IS NOT NEW.queue OR OLD.boundary<>NEW.boundary
BEGIN
    UPDATE feishu_cards SET modified=0 WHERE thread_id=NEW.id AND state IN ('active','sending');
END;
ALTER TABLE threads ADD COLUMN history_version INTEGER NOT NULL DEFAULT 0;
ALTER TABLE threads ADD COLUMN needs_session INTEGER NOT NULL DEFAULT 0;
ALTER TABLE runs ADD COLUMN removed_in INTEGER;
ALTER TABLE attempts ADD COLUMN maintenance INTEGER NOT NULL DEFAULT 0;
CREATE INDEX effective_runs ON runs(thread_id,seq) WHERE removed_in IS NULL;
CREATE TABLE rewinds (
    thread_id TEXT NOT NULL REFERENCES threads(id), version INTEGER NOT NULL,
    first_run TEXT NOT NULL REFERENCES runs(id), previous_native TEXT, previous_config TEXT,
    PRIMARY KEY(thread_id,version)
) STRICT;
CREATE TABLE retired_routes (
    thread_id TEXT NOT NULL, version INTEGER NOT NULL, instance TEXT NOT NULL,
    config TEXT NOT NULL, native TEXT NOT NULL, seen INTEGER NOT NULL,
    PRIMARY KEY(thread_id,version,instance),
    FOREIGN KEY(thread_id,version) REFERENCES rewinds(thread_id,version)
) STRICT;
ALTER TABLE replay_inbox ADD COLUMN frozen_history INTEGER NOT NULL DEFAULT 0;
ALTER TABLE feishu_pending ADD COLUMN frozen_history INTEGER NOT NULL DEFAULT 0;
CREATE TABLE handoff_routes (
    thread_id TEXT NOT NULL REFERENCES threads(id), instance TEXT NOT NULL,
    config TEXT NOT NULL, native TEXT NOT NULL, seen INTEGER NOT NULL,
    granted INTEGER NOT NULL CHECK(granted IN (0,1)),
    PRIMARY KEY(thread_id,instance)
) STRICT;
-- Retain identities even after a rewind or a failed attempt. Ambiguous
-- legacy ownership must never be resolved by choosing one row arbitrarily.
CREATE TABLE native_sessions (
    instance TEXT NOT NULL, session TEXT NOT NULL,
    thread_id TEXT REFERENCES threads(id),
    PRIMARY KEY(instance,session)
) STRICT;
INSERT INTO native_sessions(instance,session,thread_id)
 SELECT 'codex',json_extract(native,'$.thread'),CASE WHEN count(*)=1 THEN min(id) END
 FROM threads WHERE json_extract(native,'$.thread') IS NOT NULL GROUP BY json_extract(native,'$.thread');
CREATE TABLE forks (
    thread_id TEXT PRIMARY KEY REFERENCES threads(id),
    parent TEXT NOT NULL REFERENCES threads(id),
    origin TEXT NOT NULL, history TEXT NOT NULL
) STRICT;
CREATE INDEX fork_parent ON forks(parent);
DROP VIEW replay_workbench;
CREATE VIEW replay_workbench AS
 SELECT t.id FROM threads t WHERE t.codex IS NULL AND t.project IS NULL
 AND NOT EXISTS(SELECT 1 FROM replay_bindings b WHERE b.thread_id=t.id)
 AND NOT EXISTS(SELECT 1 FROM feishu_scopes s WHERE s.thread_id=t.id)
 AND NOT EXISTS(SELECT 1 FROM forks f WHERE f.thread_id=t.id AND json_extract(f.origin,'$.point.side'));
CREATE TABLE skill_choices (
    selection TEXT PRIMARY KEY, thread_id TEXT NOT NULL REFERENCES threads(id),
    history INTEGER NOT NULL, instance TEXT NOT NULL, body TEXT NOT NULL,
    claimed_by TEXT
) STRICT;
CREATE INDEX skill_choices_by_thread ON skill_choices(thread_id);
ALTER TABLE threads ADD COLUMN objective TEXT;
ALTER TABLE threads ADD COLUMN goal_version INTEGER NOT NULL DEFAULT 0;
CREATE TABLE native_imports (
    thread_id TEXT PRIMARY KEY REFERENCES threads(id),
    instance TEXT NOT NULL, session TEXT NOT NULL, history TEXT NOT NULL,
    source_digest TEXT NOT NULL, UNIQUE(instance,session),
    FOREIGN KEY(instance,session) REFERENCES native_sessions(instance,session)
) STRICT;
PRAGMA user_version=25;
