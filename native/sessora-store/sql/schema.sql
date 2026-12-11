-- Sessora runtime base schema v1. Apply numbered migrations afterward.
-- Current runtime schema is defined by this file and migrations/*.sql.
PRAGMA foreign_keys = ON;

CREATE TABLE meta (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
INSERT INTO meta VALUES ('design_version', '0.2');

CREATE TABLE projects (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  repo_common_dir TEXT,
  allowed_roots_json TEXT NOT NULL DEFAULT '[]',
  created_at TEXT NOT NULL
);

CREATE TABLE sources (
  id TEXT PRIMARY KEY, -- A source INSTANCE, e.g. codex-local, not just harness.
  harness TEXT NOT NULL,
  root_path TEXT,
  read_mode TEXT NOT NULL DEFAULT 'business_readonly'
    CHECK(read_mode IN ('business_readonly', 'strict')),
  capabilities_json TEXT NOT NULL DEFAULT '{}',
  source_version TEXT,
  health TEXT NOT NULL DEFAULT 'unknown',
  observed_at TEXT,
  last_success_at TEXT,
  last_error TEXT
);

CREATE TABLE native_sessions (
  id TEXT PRIMARY KEY,
  source_id TEXT NOT NULL REFERENCES sources(id),
  native_id TEXT NOT NULL,
  title TEXT,
  cwd TEXT,
  parent_native_id TEXT,
  source_ref TEXT,
  source_state TEXT NOT NULL DEFAULT 'present'
    CHECK(source_state IN ('present', 'archived', 'source_deleted', 'unavailable')),
  projection_version INTEGER NOT NULL DEFAULT 0 CHECK(projection_version >= 0),
  completeness TEXT NOT NULL DEFAULT 'unknown',
  created_at TEXT,
  updated_at TEXT,
  last_ingested_at TEXT,
  UNIQUE(source_id, native_id)
);

CREATE TABLE shared_sessions (
  id TEXT PRIMARY KEY,
  project_id TEXT NOT NULL REFERENCES projects(id),
  title TEXT NOT NULL,
  objective TEXT NOT NULL DEFAULT '',
  state TEXT NOT NULL DEFAULT 'active' CHECK(state IN ('active', 'archived')),
  revision INTEGER NOT NULL DEFAULT 1 CHECK(revision > 0),
  policy_version INTEGER NOT NULL DEFAULT 1 CHECK(policy_version > 0),
  policy_json TEXT NOT NULL DEFAULT '{}',
  head_seq INTEGER NOT NULL DEFAULT 0 CHECK(head_seq >= 0),
  created_at TEXT NOT NULL,
  updated_at TEXT NOT NULL
);

CREATE TABLE branches (
  id TEXT PRIMARY KEY,
  shared_session_id TEXT NOT NULL REFERENCES shared_sessions(id),
  native_session_id TEXT NOT NULL REFERENCES native_sessions(id),
  label TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'active' CHECK(state IN ('active', 'detached', 'archived')),
  history_mode TEXT NOT NULL DEFAULT 'follow' CHECK(history_mode IN ('follow', 'delivery_only')),
  parent_branch_id TEXT,
  base_hub_seq INTEGER NOT NULL DEFAULT 0 CHECK(base_hub_seq >= 0),
  worktree_path TEXT,
  git_branch TEXT,
  base_commit TEXT,
  observed_head TEXT,
  dirty_state TEXT NOT NULL DEFAULT 'unknown',
  bound_at TEXT NOT NULL,
  UNIQUE(id, shared_session_id),
  FOREIGN KEY(parent_branch_id, shared_session_id)
    REFERENCES branches(id, shared_session_id)
);
CREATE UNIQUE INDEX one_active_binding
  ON branches(native_session_id) WHERE state = 'active';
CREATE INDEX branches_by_shared ON branches(shared_session_id, state);

-- Immutable text objects. Shared history/packets can reference older revisions
-- even after native_events is replaced. GC must account for JSON refs too.
CREATE TABLE content_objects (
  id TEXT PRIMARY KEY, -- sha256 of canonical bytes, not a native event identity.
  media_type TEXT NOT NULL DEFAULT 'text/plain',
  body TEXT NOT NULL,
  byte_length INTEGER NOT NULL CHECK(byte_length >= 0),
  created_at TEXT NOT NULL
);

CREATE TABLE source_records (
  id TEXT PRIMARY KEY,
  native_session_id TEXT NOT NULL REFERENCES native_sessions(id),
  source_record_key TEXT NOT NULL,
  source_hash TEXT NOT NULL,
  raw_json TEXT, -- Optional retention; never assume ZCode raw is retained.
  locator_json TEXT NOT NULL DEFAULT '{}',
  UNIQUE(native_session_id, source_record_key)
);

-- This table is the CURRENT native projection. Source state and ordering are
-- separate from identity; changes to multiple derived events commit together.
CREATE TABLE native_events (
  event_rowid INTEGER PRIMARY KEY,
  event_id TEXT NOT NULL UNIQUE,
  native_session_id TEXT NOT NULL REFERENCES native_sessions(id),
  is_active INTEGER NOT NULL DEFAULT 1 CHECK(is_active IN (0,1)),
  source_record_id TEXT NOT NULL REFERENCES source_records(id),
  derivation_key TEXT NOT NULL,
  native_order_major INTEGER NOT NULL,
  native_order_minor INTEGER NOT NULL DEFAULT 0,
  kind TEXT NOT NULL,
  role TEXT,
  channel TEXT,
  source_ts TEXT,
  observed_at TEXT NOT NULL,
  turn_id TEXT,
  tool_call_id TEXT,
  body_ref TEXT REFERENCES content_objects(id),
  preview TEXT NOT NULL DEFAULT '',
  origin_class TEXT NOT NULL DEFAULT 'native'
    CHECK(origin_class IN ('native', 'sessora_delivery', 'synthetic')),
  shareable INTEGER NOT NULL DEFAULT 1 CHECK(shareable IN (0, 1)),
  content_complete INTEGER NOT NULL DEFAULT 1 CHECK(content_complete IN (0, 1)),
  search_coverage TEXT NOT NULL DEFAULT 'full'
    CHECK(search_coverage IN ('full', 'summary', 'prefix', 'none')),
  original_length INTEGER,
  event_revision INTEGER NOT NULL CHECK(event_revision > 0),
  projection_version INTEGER NOT NULL CHECK(projection_version > 0),
  normalized_hash TEXT NOT NULL,
  refs_json TEXT NOT NULL DEFAULT '[]',
  UNIQUE(source_record_id, derivation_key)
);
CREATE INDEX events_by_record ON native_events(source_record_id);

CREATE TABLE content_chunks (
  id INTEGER PRIMARY KEY,
  content_ref TEXT NOT NULL REFERENCES content_objects(id) ON DELETE CASCADE,
  chunk_no INTEGER NOT NULL CHECK(chunk_no >= 0),
  text TEXT NOT NULL,
  UNIQUE(content_ref, chunk_no)
);
CREATE VIRTUAL TABLE events_fts USING fts5(
  text, content='content_chunks', content_rowid='id', tokenize='trigram'
);
CREATE TRIGGER chunks_insert AFTER INSERT ON content_chunks BEGIN
  INSERT INTO events_fts(rowid, text) VALUES(new.id, new.text);
END;
CREATE TRIGGER chunks_delete AFTER DELETE ON content_chunks BEGIN
  INSERT INTO events_fts(events_fts, rowid, text) VALUES('delete', old.id, old.text);
END;
CREATE TRIGGER chunks_update AFTER UPDATE ON content_chunks BEGIN
  INSERT INTO events_fts(events_fts, rowid, text) VALUES('delete', old.id, old.text);
  INSERT INTO events_fts(rowid, text) VALUES(new.id, new.text);
END;

-- Append-only replay journal; event_id is deliberately NOT an FK to the
-- mutable current projection. payload_json preserves versioned metadata.
-- origin_id is per branch+source-event+revision+operation, not just event_id.
CREATE TABLE shared_changes (
  shared_session_id TEXT NOT NULL REFERENCES shared_sessions(id),
  hub_seq INTEGER NOT NULL CHECK(hub_seq > 0),
  branch_id TEXT,
  operation TEXT NOT NULL,
  origin_id TEXT NOT NULL,
  event_id TEXT,
  event_revision INTEGER,
  body_ref TEXT REFERENCES content_objects(id),
  payload_json TEXT NOT NULL DEFAULT '{}',
  source_ts TEXT,
  committed_at TEXT NOT NULL,
  PRIMARY KEY(shared_session_id, hub_seq),
  UNIQUE(shared_session_id, origin_id),
  FOREIGN KEY(branch_id, shared_session_id) REFERENCES branches(id, shared_session_id)
);

CREATE TABLE shared_cards (
  id TEXT PRIMARY KEY,
  shared_session_id TEXT NOT NULL REFERENCES shared_sessions(id),
  branch_id TEXT,
  kind TEXT NOT NULL CHECK(kind IN ('progress', 'proposal', 'decision', 'todo', 'question', 'handoff')),
  state TEXT NOT NULL DEFAULT 'proposed'
    CHECK(state IN ('proposed', 'accepted', 'superseded', 'closed', 'retracted')),
  revision INTEGER NOT NULL DEFAULT 1 CHECK(revision > 0),
  body_ref TEXT NOT NULL REFERENCES content_objects(id),
  author_id TEXT NOT NULL,
  evidence_json TEXT NOT NULL DEFAULT '[]',
  updated_at TEXT NOT NULL,
  FOREIGN KEY(branch_id, shared_session_id) REFERENCES branches(id, shared_session_id)
);

-- The CURRENT shared projection, distinct from the changing source projection.
-- A detached branch remains frozen until an explicit resume/reconciliation.
-- event_id is not an FK to native_events; retained shared history survives a
-- source rewrite/deletion. History and search JOIN this authorized projection.
CREATE TABLE branch_events (
  branch_id TEXT NOT NULL,
  shared_session_id TEXT NOT NULL,
  event_id TEXT NOT NULL,
  event_revision INTEGER NOT NULL CHECK(event_revision > 0),
  native_order_major INTEGER NOT NULL,
  native_order_minor INTEGER NOT NULL DEFAULT 0,
  source_ts TEXT,
  kind TEXT NOT NULL,
  body_ref TEXT REFERENCES content_objects(id),
  metadata_json TEXT NOT NULL DEFAULT '{}',
  is_visible INTEGER NOT NULL DEFAULT 1 CHECK(is_visible IN (0, 1)),
  applied_hub_seq INTEGER NOT NULL,
  PRIMARY KEY(branch_id, event_id),
  FOREIGN KEY(branch_id, shared_session_id) REFERENCES branches(id, shared_session_id),
  FOREIGN KEY(shared_session_id, applied_hub_seq)
    REFERENCES shared_changes(shared_session_id, hub_seq)
);
CREATE INDEX branch_events_by_shared ON branch_events(shared_session_id, is_visible);

CREATE TABLE consumers (
  id TEXT PRIMARY KEY,
  shared_session_id TEXT NOT NULL,
  branch_id TEXT NOT NULL,
  policy_version INTEGER NOT NULL CHECK(policy_version > 0),
  ack_seq INTEGER NOT NULL DEFAULT 0 CHECK(ack_seq >= 0),
  delivered_seq INTEGER NOT NULL DEFAULT 0 CHECK(delivered_seq >= ack_seq),
  baseline_established INTEGER NOT NULL DEFAULT 0 CHECK(baseline_established IN (0, 1)),
  created_at TEXT NOT NULL,
  UNIQUE(id, shared_session_id, branch_id),
  FOREIGN KEY(branch_id, shared_session_id) REFERENCES branches(id, shared_session_id)
);

CREATE TABLE context_packets (
  id TEXT PRIMARY KEY,
  consumer_id TEXT NOT NULL,
  shared_session_id TEXT NOT NULL,
  branch_id TEXT NOT NULL,
  policy_version INTEGER NOT NULL CHECK(policy_version > 0),
  coverage_kind TEXT NOT NULL CHECK(coverage_kind IN ('snapshot', 'delta')),
  from_seq INTEGER NOT NULL CHECK(from_seq >= 0),
  through_seq INTEGER NOT NULL CHECK(through_seq >= from_seq),
  head_seq INTEGER NOT NULL CHECK(head_seq >= through_seq),
  body_ref TEXT NOT NULL REFERENCES content_objects(id),
  packet_hash TEXT NOT NULL,
  coverage_json TEXT NOT NULL,
  state TEXT NOT NULL DEFAULT 'delivered' CHECK(state IN ('delivered', 'acked', 'expired')),
  created_at TEXT NOT NULL,
  expires_at TEXT NOT NULL,
  acked_at TEXT,
  FOREIGN KEY(consumer_id, shared_session_id, branch_id)
    REFERENCES consumers(id, shared_session_id, branch_id)
);

CREATE TABLE source_cursors (
  source_id TEXT NOT NULL REFERENCES sources(id),
  stream_key TEXT NOT NULL,
  cursor_json TEXT NOT NULL,
  updated_at TEXT NOT NULL,
  PRIMARY KEY(source_id, stream_key)
);

CREATE TABLE ingest_runs (
  id TEXT PRIMARY KEY,
  source_id TEXT REFERENCES sources(id),
  state TEXT NOT NULL CHECK(state IN ('queued', 'running', 'ok', 'partial', 'error', 'cancelled')),
  started_at TEXT,
  finished_at TEXT,
  stats_json TEXT NOT NULL DEFAULT '{}',
  error TEXT
);

-- actor_id comes from the server's installation/user identity, not a trusted
-- caller-supplied role. A key reused for different request_hash is a conflict.
CREATE TABLE request_dedup (
  scope_id TEXT NOT NULL,
  actor_id TEXT NOT NULL,
  request_key TEXT NOT NULL,
  request_hash TEXT NOT NULL,
  response_json TEXT NOT NULL,
  created_at TEXT NOT NULL,
  PRIMARY KEY(scope_id, actor_id, request_key)
);

CREATE INDEX native_sessions_recent ON native_sessions(updated_at DESC, id);
CREATE INDEX native_sessions_page ON native_sessions(coalesce(updated_at,'') DESC, id);
CREATE INDEX native_sessions_source ON native_sessions(source_id, updated_at DESC, id);
CREATE INDEX native_events_session_order ON native_events(native_session_id, is_active, native_order_major, native_order_minor, event_id);
CREATE INDEX native_events_content ON native_events(body_ref);
CREATE INDEX content_chunks_lookup ON content_chunks(content_ref,id);
CREATE INDEX branch_events_content ON branch_events(body_ref);
CREATE INDEX branch_events_recent ON branch_events(shared_session_id,is_visible,applied_hub_seq DESC);
CREATE INDEX shared_cards_recent ON shared_cards(shared_session_id,updated_at DESC);
CREATE INDEX branch_events_order ON branch_events(branch_id,is_visible,native_order_major,native_order_minor,event_id);
CREATE INDEX shared_sessions_recent ON shared_sessions(project_id,updated_at DESC,id);
CREATE INDEX consumers_branch ON consumers(branch_id);
CREATE INDEX packets_consumer ON context_packets(consumer_id,state,created_at DESC);
CREATE INDEX ingest_runs_recent ON ingest_runs(started_at DESC,id);
CREATE TABLE ingest_sessions (run_id TEXT PRIMARY KEY, session_json TEXT NOT NULL, replace_mode INTEGER NOT NULL);
CREATE TABLE ingest_stage (run_id TEXT NOT NULL REFERENCES ingest_sessions(run_id) ON DELETE CASCADE, event_id TEXT NOT NULL, payload_json TEXT NOT NULL, PRIMARY KEY(run_id,event_id));
INSERT INTO meta VALUES ('schema_version','1');
PRAGMA user_version=1;
