-- Keep recent question/answer reads independent of long tool-only tails.
-- This partial index stores identifiers and order, never another body copy.
CREATE INDEX native_messages_order ON native_events(native_session_id,native_order_major,native_order_minor,event_id)
WHERE is_active=1 AND shareable=1 AND kind IN ('message.user','message.assistant');
PRAGMA user_version=4;
