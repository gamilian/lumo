ALTER TABLE task_meta ADD COLUMN commits_hash TEXT;
CREATE TABLE git_commits (
 request_id TEXT PRIMARY KEY,
 thread_id TEXT NOT NULL REFERENCES threads(id),
 resource TEXT NOT NULL,
 boot TEXT NOT NULL,
 work TEXT NOT NULL,
 phase TEXT NOT NULL CHECK (phase IN ('accepted','claimed','building','candidate','publishing','done','unknown')),
 candidate TEXT,
 result TEXT NOT NULL,
 cursor INTEGER NOT NULL
) STRICT;
CREATE UNIQUE INDEX commit_writer ON git_commits(resource) WHERE phase!='done';
CREATE INDEX commit_history ON git_commits(thread_id,cursor);
PRAGMA user_version=9;
