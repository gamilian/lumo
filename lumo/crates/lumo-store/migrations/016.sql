ALTER TABLE task_meta ADD COLUMN revisions_hash TEXT;
CREATE TABLE input_revisions (
  thread_id TEXT NOT NULL REFERENCES threads(id),
  item_id TEXT NOT NULL,
  version INTEGER NOT NULL,
  body TEXT NOT NULL,
  PRIMARY KEY(thread_id,item_id,version)
) STRICT;
CREATE TABLE terminals(
 id TEXT PRIMARY KEY, thread_id TEXT NOT NULL REFERENCES threads(id), boot TEXT NOT NULL,
 repository TEXT, resource TEXT NOT NULL, identity TEXT NOT NULL,
 state TEXT NOT NULL CHECK(state IN ('live','ended','unknown','failed'))
) STRICT;
CREATE UNIQUE INDEX terminal_owner ON terminals(thread_id) WHERE state IN ('live','unknown');
CREATE INDEX terminal_resource ON terminals(resource,state);
PRAGMA user_version=16;
