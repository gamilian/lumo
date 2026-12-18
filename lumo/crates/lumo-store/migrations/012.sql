-- Older writers cannot validate the provider pin or read refused openings.
ALTER TABLE task_meta ADD COLUMN provider_hash TEXT;
PRAGMA user_version=12;
