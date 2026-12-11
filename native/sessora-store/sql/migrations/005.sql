-- Schema v5: single-session sharing exclusion, sharing state inside sessora.db,
-- retirement of legacy branch/shared-task tables, and message-only FTS index.

CREATE INDEX IF NOT EXISTS native_sessions_excluded ON native_sessions(share_excluded);

CREATE TABLE IF NOT EXISTS sharing_policies (
  project_id TEXT PRIMARY KEY REFERENCES projects(id) ON DELETE CASCADE,
  enabled INTEGER NOT NULL CHECK(enabled IN (0, 1)),
  revision INTEGER NOT NULL DEFAULT 1,
  updated_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS sharing_settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS sharing_clients (
  harness TEXT NOT NULL,
  session_id TEXT NOT NULL,
  project_id TEXT NOT NULL,
  adapter_version TEXT NOT NULL,
  checked_revision INTEGER NOT NULL,
  checked_at INTEGER NOT NULL,
  prepared_revision INTEGER,
  cursor TEXT,
  activity_hash TEXT,
  provided_at INTEGER,
  provided_revision INTEGER,
  PRIMARY KEY(harness, session_id, project_id)
);

CREATE TABLE IF NOT EXISTS injection_receipts (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL,
  harness TEXT NOT NULL,
  session_id TEXT NOT NULL,
  chars_sent INTEGER NOT NULL CHECK(chars_sent >= 0),
  cursor TEXT,
  created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS injection_receipts_recent ON injection_receipts(project_id, created_at DESC);

DROP TABLE IF EXISTS context_packets;
DROP TABLE IF EXISTS consumers;
DROP TABLE IF EXISTS shared_cards;
DROP TABLE IF EXISTS branch_events;
DROP TABLE IF EXISTS shared_changes;
DROP TABLE IF EXISTS branches;
DROP TABLE IF EXISTS shared_sessions;
DROP TABLE IF EXISTS request_dedup;

DROP TRIGGER IF EXISTS chunks_delete;
DELETE FROM content_chunks
WHERE content_ref NOT IN (
  SELECT DISTINCT body_ref FROM native_events
  WHERE is_active = 1 AND body_ref IS NOT NULL AND kind LIKE 'message.%'
);
CREATE TRIGGER chunks_delete AFTER DELETE ON content_chunks BEGIN
  INSERT INTO events_fts(events_fts, rowid, text) VALUES('delete', old.id, old.text);
END;
INSERT INTO events_fts(events_fts) VALUES('rebuild');
INSERT INTO events_fts(events_fts) VALUES('optimize');

UPDATE meta SET value = '5' WHERE key = 'schema_version';
UPDATE meta SET value = '0.5' WHERE key = 'design_version';
PRAGMA user_version = 5;
