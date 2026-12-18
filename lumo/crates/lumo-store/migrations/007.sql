-- Queue and Run JSON can now carry versioned project references. Older writers
-- must not deserialize and resave those inputs without their references.
ALTER TABLE task_meta ADD COLUMN files_hash TEXT;
PRAGMA user_version=7;
