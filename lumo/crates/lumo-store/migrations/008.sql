-- A v7 writer would silently turn a patch range into a whole-file reference.
ALTER TABLE task_meta ADD COLUMN ranges_hash TEXT;
PRAGMA user_version=8;
