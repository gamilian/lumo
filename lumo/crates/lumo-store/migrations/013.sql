ALTER TABLE task_meta ADD COLUMN stages_hash TEXT;
CREATE TABLE git_stages (
 request_id TEXT PRIMARY KEY,
 thread_id TEXT NOT NULL REFERENCES threads(id),
 resource TEXT NOT NULL,
 boot TEXT NOT NULL,
 work TEXT NOT NULL,
 phase TEXT NOT NULL CHECK(phase IN ('accepted','claimed','marked','done','unknown')),
 result TEXT NOT NULL,
 cursor INTEGER NOT NULL
) STRICT;
CREATE UNIQUE INDEX stage_writer ON git_stages(resource) WHERE phase!='done';
CREATE INDEX stage_history ON git_stages(thread_id,cursor);
CREATE VIEW checkout_writers AS
 SELECT resource,phase FROM git_commits WHERE phase!='done'
 UNION ALL SELECT resource,phase FROM git_stages WHERE phase!='done';
PRAGMA user_version=13;
