ALTER TABLE task_meta ADD COLUMN activity_hash TEXT;
CREATE TABLE thread_activity (
 thread_id TEXT PRIMARY KEY REFERENCES threads(id),
 revision INTEGER NOT NULL DEFAULT 1,
 last_ms INTEGER NOT NULL,
 settled_ms INTEGER
) STRICT;
CREATE INDEX idle_threads ON thread_activity(last_ms) WHERE settled_ms IS NULL;
-- Older databases have no reliable wall clock for the last user action.
INSERT INTO thread_activity(thread_id,last_ms) SELECT id,CAST(unixepoch('subsec')*1000 AS INTEGER) FROM threads;
CREATE TRIGGER activity_created AFTER INSERT ON threads BEGIN
 INSERT INTO thread_activity(thread_id,last_ms) VALUES(NEW.id,CAST(unixepoch('subsec')*1000 AS INTEGER));
END;

-- Only the owning conversation is affected. Sharing a checkout is a separate
-- concern when authorizing removal. Merely viewing a snapshot never writes.
CREATE VIEW thread_status AS
 SELECT a.*, (
   EXISTS(SELECT 1 FROM runs WHERE thread_id=a.thread_id AND blocking=1)
   OR coalesce(json_array_length(t.queue,'$.items'),0)>0
   OR json_extract(t.queue,'$.pending') IS NOT NULL
   OR EXISTS(SELECT 1 FROM terminals WHERE thread_id=a.thread_id AND state IN ('live','unknown'))
   OR EXISTS(SELECT 1 FROM git_commits WHERE thread_id=a.thread_id AND phase!='done')
   OR EXISTS(SELECT 1 FROM checkout_edits WHERE thread_id=a.thread_id AND phase!='done')
   OR EXISTS(SELECT 1 FROM attempts JOIN resource_leases USING(owner) WHERE thread_id=a.thread_id)
 ) AS blocked
 FROM thread_activity a JOIN threads t ON t.id=a.thread_id;

CREATE TRIGGER activity_run AFTER UPDATE OF blocking ON runs WHEN OLD.blocking=1 AND NEW.blocking=0 BEGIN
 UPDATE thread_activity SET revision=revision+1,last_ms=CAST(unixepoch('subsec')*1000 AS INTEGER),settled_ms=NULL WHERE thread_id=NEW.thread_id;
END;
CREATE TRIGGER activity_terminals_open AFTER INSERT ON terminals BEGIN
 UPDATE thread_activity SET revision=revision+1,last_ms=CAST(unixepoch('subsec')*1000 AS INTEGER),settled_ms=NULL WHERE thread_id=NEW.thread_id;
END;
CREATE TRIGGER activity_terminals_finish AFTER UPDATE OF state ON terminals WHEN OLD.state='live' AND NEW.state!='live' BEGIN
 UPDATE thread_activity SET revision=revision+1,last_ms=CAST(unixepoch('subsec')*1000 AS INTEGER),settled_ms=NULL WHERE thread_id=NEW.thread_id;
END;
CREATE TRIGGER activity_git_commits_open AFTER INSERT ON git_commits BEGIN
 UPDATE thread_activity SET revision=revision+1,last_ms=CAST(unixepoch('subsec')*1000 AS INTEGER),settled_ms=NULL WHERE thread_id=NEW.thread_id;
END;
CREATE TRIGGER activity_git_commits_finish AFTER UPDATE OF phase ON git_commits WHEN NEW.phase IN ('done','unknown') AND OLD.phase != NEW.phase BEGIN
 UPDATE thread_activity SET revision=revision+1,last_ms=CAST(unixepoch('subsec')*1000 AS INTEGER),settled_ms=NULL WHERE thread_id=NEW.thread_id;
END;
CREATE TRIGGER activity_checkout_edits_open AFTER INSERT ON checkout_edits BEGIN
 UPDATE thread_activity SET revision=revision+1,last_ms=CAST(unixepoch('subsec')*1000 AS INTEGER),settled_ms=NULL WHERE thread_id=NEW.thread_id;
END;
CREATE TRIGGER activity_checkout_edits_finish AFTER UPDATE OF phase ON checkout_edits WHEN NEW.phase IN ('done','unknown') AND OLD.phase != NEW.phase BEGIN
 UPDATE thread_activity SET revision=revision+1,last_ms=CAST(unixepoch('subsec')*1000 AS INTEGER),settled_ms=NULL WHERE thread_id=NEW.thread_id;
END;
PRAGMA user_version=17;
