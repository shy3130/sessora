ALTER TABLE branches ADD COLUMN git_observed_at TEXT;
CREATE TABLE source_missing (
  native_session_id TEXT PRIMARY KEY REFERENCES native_sessions(id),
  first_missing_at TEXT NOT NULL,
  observations INTEGER NOT NULL DEFAULT 1
);
CREATE INDEX packets_expiry ON context_packets(expires_at);


CREATE INDEX objects_by_change ON shared_changes(body_ref);
CREATE INDEX objects_by_card ON shared_cards(body_ref);
CREATE INDEX objects_by_packet ON context_packets(body_ref);
ALTER TABLE shared_cards ADD COLUMN baseline_json TEXT NOT NULL DEFAULT '{}';

DROP INDEX branch_events_by_shared;
ALTER TABLE ingest_stage ADD COLUMN normalized_hash TEXT;
CREATE INDEX native_events_all_order ON native_events(native_session_id,native_order_major,native_order_minor,event_id);
UPDATE meta SET value='2' WHERE key='schema_version';
PRAGMA user_version=2;
ALTER TABLE content_objects ADD COLUMN char_length INTEGER;
UPDATE content_objects SET char_length=length(body);
