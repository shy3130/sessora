CREATE TABLE project_heads (
  project_id TEXT PRIMARY KEY REFERENCES projects(id),
  head_seq INTEGER NOT NULL DEFAULT 0,
  scope_revision INTEGER NOT NULL DEFAULT 1
);
INSERT INTO project_heads(project_id) SELECT id FROM projects;
CREATE TABLE project_memberships (
  native_session_id TEXT PRIMARY KEY REFERENCES native_sessions(id),
  project_id TEXT NOT NULL REFERENCES projects(id)
);
CREATE INDEX memberships_by_project ON project_memberships(project_id,native_session_id);
-- A compact, conservative prefilter for FTS posting lists. Exact current
-- session ownership is still checked before returning any evidence.
CREATE TABLE project_chunks (
  project_id TEXT NOT NULL REFERENCES projects(id),
  chunk_id INTEGER NOT NULL REFERENCES content_chunks(id) ON DELETE CASCADE,
  PRIMARY KEY(project_id,chunk_id)
) WITHOUT ROWID;
CREATE TABLE project_changes (
  project_id TEXT NOT NULL REFERENCES projects(id),
  seq INTEGER NOT NULL,
  operation TEXT NOT NULL,
  uid TEXT NOT NULL,
  event_id TEXT,
  event_revision INTEGER,
  committed_at TEXT NOT NULL,
  PRIMARY KEY(project_id,seq)
);
CREATE INDEX native_events_by_version ON native_events(native_session_id,projection_version,event_id);
UPDATE meta SET value='3' WHERE key='schema_version';
UPDATE meta SET value='0.3' WHERE key='design_version';
PRAGMA user_version=3;
