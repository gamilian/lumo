ALTER TABLE threads ADD COLUMN queue TEXT;
ALTER TABLE task_meta ADD COLUMN queue_hash TEXT;
CREATE TABLE attempts (
    owner INTEGER PRIMARY KEY,
    thread_id TEXT NOT NULL REFERENCES threads(id),
    run_id TEXT NOT NULL,
    prep TEXT UNIQUE NOT NULL,
    effect TEXT UNIQUE,
    evidence TEXT NOT NULL CHECK (evidence IN ('preparing','marked','started','unsent')),
    archived TEXT
) STRICT;
CREATE INDEX successors ON attempts(thread_id,owner);
PRAGMA user_version=4;
