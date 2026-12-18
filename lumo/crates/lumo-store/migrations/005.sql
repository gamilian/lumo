ALTER TABLE task_meta ADD COLUMN checkout_hash TEXT;
ALTER TABLE attempts ADD COLUMN workspace TEXT;
PRAGMA user_version=5;
