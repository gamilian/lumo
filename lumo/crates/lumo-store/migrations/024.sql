ALTER TABLE task_meta ADD COLUMN replies_hash TEXT;
ALTER TABLE feishu_connection ADD COLUMN replies INTEGER NOT NULL DEFAULT 0;
ALTER TABLE feishu_pending ADD COLUMN reply_allowed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE feishu_pending ADD COLUMN reply_admitted INTEGER NOT NULL DEFAULT 0;
-- One immutable text part per successful demo turn. Never reconstruct from history.
CREATE TABLE feishu_replies (
    seq INTEGER PRIMARY KEY,
    id TEXT NOT NULL UNIQUE,
    inbound INTEGER NOT NULL UNIQUE REFERENCES feishu_pending(seq),
    thread_id TEXT NOT NULL REFERENCES threads(id),
    run_id TEXT NOT NULL UNIQUE REFERENCES runs(id),
    owner INTEGER NOT NULL REFERENCES attempts(owner),
    body TEXT NOT NULL,
    state TEXT NOT NULL CHECK(state IN ('pending','sending','sent','rejected','unknown','blocked','changed')),
    generation TEXT,
    remote TEXT,
    CHECK((state='sent')=(remote IS NOT NULL))
) STRICT;
CREATE INDEX replies_waiting ON feishu_replies(seq) WHERE state='pending';
PRAGMA user_version=24;
