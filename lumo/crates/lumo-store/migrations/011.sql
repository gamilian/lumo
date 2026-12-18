-- Old writers must not dispatch a queue without checking its recipient.
ALTER TABLE task_meta ADD COLUMN native_guard_hash TEXT;
PRAGMA user_version=11;
