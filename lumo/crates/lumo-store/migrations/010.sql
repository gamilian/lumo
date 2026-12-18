ALTER TABLE task_meta ADD COLUMN closures_hash TEXT;
CREATE TABLE closed_requests (request_id TEXT PRIMARY KEY NOT NULL) STRICT;
PRAGMA user_version=10;
