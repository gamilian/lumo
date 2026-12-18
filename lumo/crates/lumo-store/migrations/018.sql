ALTER TABLE task_meta ADD COLUMN cleanup_hash TEXT;
CREATE TABLE cleanups (
 request_id TEXT PRIMARY KEY, resource TEXT NOT NULL, boot TEXT NOT NULL,
 work TEXT NOT NULL, phase TEXT NOT NULL CHECK(phase IN ('accepted','claimed','marked','rejected','removed','unknown'))
) STRICT;
CREATE INDEX cleanup_history ON cleanups(resource);
CREATE UNIQUE INDEX cleanup_owner ON cleanups(resource) WHERE phase NOT IN ('removed','rejected');
DROP VIEW checkout_writers;
CREATE VIEW checkout_writers AS
 SELECT resource,phase FROM git_commits WHERE phase!='done'
 UNION ALL SELECT resource,phase FROM checkout_edits WHERE phase!='done'
 UNION ALL SELECT resource,phase FROM cleanups WHERE phase NOT IN ('removed','rejected');
PRAGMA user_version=18;
