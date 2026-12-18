ALTER TABLE task_meta ADD COLUMN writes_hash TEXT;
ALTER TABLE git_stages RENAME TO checkout_edits;
ALTER TABLE checkout_edits ADD COLUMN kind TEXT NOT NULL DEFAULT 'stage' CHECK(kind IN ('stage','push'));
ALTER TABLE checkout_edits ADD COLUMN destination TEXT;
CREATE UNIQUE INDEX remote_writer ON checkout_edits(destination) WHERE phase!='done' AND destination IS NOT NULL;
PRAGMA user_version=14;
