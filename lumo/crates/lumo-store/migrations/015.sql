-- Older writers would discard uploaded file metadata when rewriting queue JSON.
ALTER TABLE task_meta ADD COLUMN attachments_hash TEXT;
PRAGMA user_version=15;
