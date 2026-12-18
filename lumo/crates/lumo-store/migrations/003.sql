ALTER TABLE threads ADD COLUMN codex TEXT;
ALTER TABLE threads ADD COLUMN native TEXT;
ALTER TABLE task_meta ADD COLUMN native_hash TEXT;
PRAGMA user_version=3;
