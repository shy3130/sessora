use std::collections::HashSet;
use std::path::Path;
use std::time::Instant;

use rusqlite::params;
use serde_json::{json, Value};

use sessora_core::demand;
use sessora_core::error::Result;
use sessora_core::types::Scope;
use sessora_core::util::{canonical_fallback, clamp_chars, now_iso, now_ms, sha256_hex, stable_id};

use crate::helpers::{i64_field, str_field};
use crate::{projects, Store};

pub fn store_object(store: &Store, text: &str, searchable: bool) -> Result<String> {
    demand!(
        text.len() <= 32 * 1024 * 1024,
        "CONTENT_TOO_LARGE",
        "Individual content exceeds the 32 MiB ingestion budget"
    );
    let reference = sha256_hex(text.as_bytes());
    let chars = text.chars().count() as i64;
    let inserted = store.exec(
        "INSERT OR IGNORE INTO content_objects(id,media_type,body,byte_length,created_at,char_length) VALUES (?,?,?,?,?,?)",
        params![&reference, "text/plain", text, text.len() as i64, now_iso(), chars],
    )?;
    if searchable
        && (inserted > 0
            || store
                .query_one("SELECT id FROM content_chunks WHERE content_ref=? LIMIT 1", [&reference])?
                .is_none())
    {
        // Overlap matches store.ts (step 7968 chars, window 8000 chars) on Unicode scalars.
        let char_indices: Vec<(usize, char)> = text.char_indices().collect();
        let total = char_indices.len();
        let mut offset = 0usize;
        let mut chunk_no = 0i64;
        while offset < total {
            let start_byte = char_indices[offset].0;
            let end_char = (offset + 8000).min(total);
            let slice = if end_char == total {
                &text[start_byte..]
            } else {
                &text[start_byte..char_indices[end_char].0]
            };
            store.exec(
                "INSERT OR IGNORE INTO content_chunks(content_ref,chunk_no,text) VALUES (?,?,?)",
                params![&reference, chunk_no, slice],
            )?;
            offset += 7968;
            chunk_no += 1;
        }
    }
    Ok(reference)
}

pub fn ingest_begin(store: &Store, p: &Value) -> Result<Value> {
    let mut n = p["session"].as_object().cloned().unwrap_or_default();
    if let Some(cwd_str) = n.get("cwd").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        let norm = canonical_fallback(Path::new(cwd_str))
            .to_string_lossy()
            .into_owned();
        n.insert("cwd".into(), Value::String(norm));
    }
    let sid = n.get("id").and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let previous = store.query_one(
        "SELECT title,cwd,source_state,updated_at FROM native_sessions WHERE id=?",
        [&sid],
    )?;
    let n_title = n.get("title").and_then(|v| v.as_str());
    let n_cwd = n.get("cwd").and_then(|v| v.as_str());
    let n_has_cwd = n.contains_key("cwd");
    let n_state = n.get("source_state").and_then(|v| v.as_str()).unwrap_or("present");
    let n_updated = n.get("updated_at").and_then(|v| v.as_str());

    let metadata_changed = if let Some(prev) = &previous {
        (n_title.is_some() && n_title != str_field(prev, "title"))
            || (n_has_cwd && n_cwd != str_field(prev, "cwd"))
            || n_state != str_field(prev, "source_state").unwrap_or("present")
            || (n_updated.is_some() && n_updated != str_field(prev, "updated_at"))
    } else {
        false
    };

    let created_at = n.get("created_at").and_then(|v| v.as_str());
    let updated_at_str = n_updated.map(str::to_string).unwrap_or_else(now_iso);
    store.exec(
        "INSERT INTO native_sessions(id,source_id,native_id,title,cwd,parent_native_id,source_ref,source_state,created_at,updated_at)
         VALUES (?,?,?,?,?,?,?,?,?,?) ON CONFLICT(id) DO NOTHING",
        params![
            &sid,
            n.get("source_id").and_then(|v| v.as_str()),
            n.get("native_id").and_then(|v| v.as_str()),
            n_title,
            n_cwd,
            n.get("parent_native_id").and_then(|v| v.as_str()),
            n.get("source_ref").and_then(|v| v.as_str()),
            n_state,
            created_at,
            updated_at_str
        ],
    )?;

    n.insert("metadata_changed".into(), Value::Bool(metadata_changed));
    let session_json = serde_json::to_string(&Value::Object(n)).unwrap_or_else(|_| "{}".into());
    let replace = if p["replace"].as_bool() == Some(true) { 1 } else { 0 };
    store.exec(
        "INSERT INTO ingest_sessions VALUES (?,?,?)",
        params![p["run"].as_str().unwrap_or_default(), session_json, replace],
    )?;
    Ok(json!({}))
}

pub fn ingest_stage(store: &Store, p: &Value) -> Result<Value> {
    let run = p["run"].as_str().unwrap_or_default();
    let stage = store
        .query_one("SELECT session_json FROM ingest_sessions WHERE run_id=?", [run])?
        .ok_or_else(|| sessora_core::error::SessoraError::new("INGEST_GONE", "Ingestion session is no longer active"))?;
    let session_val: Value = serde_json::from_str(stage["session_json"].as_str().unwrap_or("{}"))
        .unwrap_or(Value::Null);
    let uid = session_val["id"].as_str().unwrap_or_default().to_string();
    let events = p["events"].as_array().cloned().unwrap_or_default();
    let staged_count = events.len();

    store.tx(|| {
        for input in &events {
            let key = &input["key"];
            let part = &input["part"];
            let record_id = stable_id(&json!([uid, key]));
            let event_id = stable_id(&json!([record_id, part]));
            let kind = input["kind"].as_str().unwrap_or_default();
            let text = input["text"].as_str().unwrap_or_default();
            let body_ref = store_object(store, text, kind.starts_with("message."))?;

            let mut ev = input.as_object().cloned().unwrap_or_default();
            ev.remove("text");
            ev.insert("event_id".into(), Value::String(event_id.clone()));
            ev.insert("record_id".into(), Value::String(record_id));
            ev.insert("body_ref".into(), Value::String(body_ref));
            ev.insert("preview".into(), Value::String(clamp_chars(text, 512)));
            if ev.get("complete").and_then(|v| v.as_bool()) == Some(false) {
                ev.insert("original_length".into(), Value::Null);
            } else {
                ev.insert(
                    "original_length".into(),
                    Value::Number((text.chars().count() as i64).into()),
                );
            }
            let payload = serde_json::to_string(&Value::Object(ev)).unwrap_or_default();
            let nhash = sha256_hex(payload.as_bytes());
            store.exec(
                "INSERT INTO ingest_stage(run_id,event_id,payload_json,normalized_hash) VALUES (?,?,?,?)
                 ON CONFLICT(run_id,event_id) DO UPDATE SET payload_json=excluded.payload_json,normalized_hash=excluded.normalized_hash",
                params![run, event_id, payload, nhash],
            )?;
        }
        Ok(json!({ "staged": staged_count }))
    })
}

pub fn ingest_finish(store: &Store, p: &Value) -> Result<Value> {
    let run = p["run"].as_str().unwrap_or_default();
    let job = store
        .query_one("SELECT * FROM ingest_sessions WHERE run_id=?", [run])?
        .ok_or_else(|| sessora_core::error::SessoraError::new("INGEST_GONE", "Ingestion session is no longer active"))?;
    let native: Value = serde_json::from_str(job["session_json"].as_str().unwrap_or("{}")).unwrap_or(Value::Null);
    let uid = native["id"].as_str().unwrap_or_default().to_string();
    let replace_mode = i64_field(&job, "replace_mode").unwrap_or(0) != 0;

    store.tx(|| {
        let version = store
            .query_one("SELECT projection_version FROM native_sessions WHERE id=?", [&uid])?
            .and_then(|r| i64_field(&r, "projection_version"))
            .unwrap_or(0)
            + 1;
        let started = Instant::now();
        let has_cwd = native.as_object().map_or(false, |o| o.contains_key("cwd"));
        let updated_at = str_field(&native, "updated_at")
            .map(str::to_string)
            .unwrap_or_else(now_iso);
        store.exec(
            "UPDATE native_sessions SET title=coalesce(?,title),cwd=CASE WHEN ? THEN ? ELSE cwd END,source_ref=?,source_state=?,updated_at=? WHERE id=?",
            params![
                str_field(&native, "title"),
                if has_cwd { 1i64 } else { 0i64 },
                str_field(&native, "cwd"),
                str_field(&native, "source_ref"),
                str_field(&native, "source_state").unwrap_or("present"),
                updated_at,
                &uid
            ],
        )?;
        projects::before_publish(store, &uid, run)?;
        store.exec(
            "INSERT INTO source_records(id,native_session_id,source_record_key,source_hash)
             SELECT json_extract(s.payload_json,'$.record_id'),?,json_extract(s.payload_json,'$.key'),s.normalized_hash FROM ingest_stage s
             LEFT JOIN native_events e ON e.event_id=s.event_id WHERE s.run_id=? AND (e.event_id IS NULL OR e.is_active=0 OR e.normalized_hash<>s.normalized_hash)
             ON CONFLICT(id) DO UPDATE SET source_hash=excluded.source_hash",
            params![&uid, run],
        )?;
        let records_ms = started.elapsed().as_millis() as i64;
        let native_start = Instant::now();
        let mut updated = 0usize;
        let mut last = String::new();
        loop {
            let keys = store.query_all(
                "SELECT event_id FROM ingest_stage WHERE run_id=? AND event_id>? ORDER BY event_id LIMIT 512",
                params![run, &last],
            )?;
            if keys.is_empty() {
                break;
            }
            let through = keys.last().and_then(|r| r["event_id"].as_str()).unwrap_or_default().to_string();
            let now_ts = now_iso();
            updated += store.exec(
                "WITH input AS MATERIALIZED (SELECT event_id,normalized_hash,jsonb(payload_json) AS j FROM ingest_stage WHERE run_id=? AND event_id>? AND event_id<=?)
                 INSERT INTO native_events(event_id,native_session_id,is_active,source_record_id,derivation_key,native_order_major,native_order_minor,kind,role,channel,source_ts,observed_at,
                 turn_id,tool_call_id,body_ref,preview,origin_class,shareable,content_complete,search_coverage,original_length,event_revision,projection_version,normalized_hash,refs_json)
                 SELECT s.event_id,?,1,json_extract(j,'$.record_id'),json_extract(j,'$.part'),json_extract(j,'$.order'),coalesce(json_extract(j,'$.suborder'),0),
                 json_extract(j,'$.kind'),json_extract(j,'$.role'),json_extract(j,'$.channel'),json_extract(j,'$.ts'),?,json_extract(j,'$.turn_id'),json_extract(j,'$.call_id'),
                 json_extract(j,'$.body_ref'),json_extract(j,'$.preview'),coalesce(json_extract(j,'$.origin'),'native'),coalesce(json_extract(j,'$.shareable'),1),
                 coalesce(json_extract(j,'$.complete'),1),coalesce(json_extract(j,'$.coverage'),'full'),json_extract(j,'$.original_length'),coalesce(e.event_revision,0)+1,?,s.normalized_hash,coalesce(json_extract(j,'$.refs'),'{}')
                 FROM input s LEFT JOIN native_events e ON e.event_id=s.event_id
                 WHERE e.event_id IS NULL OR e.is_active=0 OR e.normalized_hash<>s.normalized_hash
                 ON CONFLICT(event_id) DO UPDATE SET is_active=1,native_order_major=excluded.native_order_major,native_order_minor=excluded.native_order_minor,
                 kind=excluded.kind,role=excluded.role,channel=excluded.channel,source_ts=excluded.source_ts,observed_at=excluded.observed_at,turn_id=excluded.turn_id,tool_call_id=excluded.tool_call_id,
                 body_ref=excluded.body_ref,preview=excluded.preview,origin_class=excluded.origin_class,shareable=excluded.shareable,content_complete=excluded.content_complete,
                 search_coverage=excluded.search_coverage,original_length=excluded.original_length,event_revision=excluded.event_revision,projection_version=excluded.projection_version,normalized_hash=excluded.normalized_hash,refs_json=excluded.refs_json",
                params![run, &last, &through, &uid, now_ts, version],
            )?;
            last = through;
        }
        let mut retracted = 0usize;
        if replace_mode {
            retracted = store.exec(
                "UPDATE native_events SET is_active=0,event_revision=event_revision+1,projection_version=?
                 WHERE native_session_id=? AND is_active=1 AND NOT EXISTS(SELECT 1 FROM ingest_stage s WHERE s.run_id=? AND s.event_id=native_events.event_id)",
                params![version, &uid, run],
            )?;
        }
        let native_ms = native_start.elapsed().as_millis() as i64;
        let pub_start = Instant::now();
        let bumped = if updated + retracted > 0 { 1i64 } else { 0i64 };
        store.exec(
            "UPDATE native_sessions SET projection_version=projection_version+?,completeness='projected',last_ingested_at=? WHERE id=?",
            params![bumped, now_iso(), &uid],
        )?;
        if updated + retracted > 0 {
            projects::publish(store, &uid, version)?;
        } else {
            projects::membership(store, &uid, true)?;
        }
        if native["metadata_changed"].as_bool() == Some(true) {
            if let Some(row) = store.query_one(
                "SELECT project_id FROM project_memberships WHERE native_session_id=?",
                [&uid],
            )? {
                if let Some(pid) = str_field(&row, "project_id") {
                    projects::append(store, pid, "session.updated", &uid)?;
                }
            }
            store.catalog_changed()?;
        }
        if let (Some(sid), Some(stream)) = (str_field(p, "source_id"), str_field(p, "stream")) {
            let cursor_json = serde_json::to_string(&p["cursor"]).unwrap_or_else(|_| "{}".into());
            store.exec(
                "INSERT INTO source_cursors VALUES (?,?,?,?) ON CONFLICT(source_id,stream_key) DO UPDATE SET cursor_json=excluded.cursor_json,updated_at=excluded.updated_at",
                params![sid, stream, cursor_json, now_iso()],
            )?;
        }
        store.exec("DELETE FROM ingest_sessions WHERE run_id=?", [run])?;
        let publish_ms = pub_start.elapsed().as_millis() as i64;
        Ok(json!({
            "updated": updated,
            "retracted": retracted,
            "timing_ms": { "records": records_ms, "native": native_ms, "publish": publish_ms }
        }))
    })
}

pub fn reconcile(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    store.admin(scope)?;
    let source_id = str_field(p, "source_id").unwrap_or_default();
    let present: HashSet<String> = p["native_ids"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let now_str = now_iso();
    let now_epoch_ms = now_ms();
    let mut deleted = 0i64;
    let mut restored = 0i64;
    store.tx(|| {
        for native in store.query_all(
            "SELECT id,native_id,source_state FROM native_sessions WHERE source_id=?",
            [source_id],
        )? {
            let nid = str_field(&native, "id").unwrap_or_default();
            let raw_id = str_field(&native, "native_id").unwrap_or_default();
            let state = str_field(&native, "source_state").unwrap_or("present");
            if present.contains(raw_id) {
                let was_missing = store
                    .query_one("SELECT 1 FROM source_missing WHERE native_session_id=?", [nid])?
                    .is_some();
                store.exec("DELETE FROM source_missing WHERE native_session_id=?", [nid])?;
                if state == "source_deleted" && was_missing {
                    store.exec("UPDATE native_sessions SET source_state='present' WHERE id=?", [nid])?;
                    restored += 1;
                }
                continue;
            }
            if let Some(prior) = store.query_one("SELECT * FROM source_missing WHERE native_session_id=?", [nid])? {
                store.exec("UPDATE source_missing SET observations=observations+1 WHERE native_session_id=?", [nid])?;
                let first_ms = chrono::DateTime::parse_from_rfc3339(str_field(&prior, "first_missing_at").unwrap_or(""))
                    .map(|dt| dt.timestamp_millis())
                    .unwrap_or(now_epoch_ms);
                if state != "source_deleted" && now_epoch_ms - first_ms >= 30_000 {
                    store.exec("UPDATE native_sessions SET source_state='source_deleted' WHERE id=?", [nid])?;
                    deleted += 1;
                }
            } else {
                store.exec("INSERT INTO source_missing VALUES (?,?,1)", params![nid, &now_str])?;
            }
        }
        if deleted > 0 || restored > 0 {
            store.catalog_changed()?;
        }
        Ok(json!({ "deleted": deleted }))
    })
}

pub fn source_status(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    store.admin(scope)?;
    let source_id = str_field(p, "source_id").unwrap_or_default();
    let err = str_field(p, "error");
    let health = if err.is_some() { "degraded" } else { "ok" };
    let previous = store.query_one("SELECT * FROM sources WHERE id=?", [source_id])?;
    let prev_health = previous.as_ref().and_then(|r| str_field(r, "health"));
    let prev_err = previous.as_ref().and_then(|r| str_field(r, "last_error"));
    let prev_obs_ms = previous
        .as_ref()
        .and_then(|r| str_field(r, "observed_at"))
        .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or(0);
    if p.get("changed").and_then(|v| v.as_bool()) == Some(true)
        || prev_health != Some(health)
        || prev_err != err
        || now_ms() - prev_obs_ms > 30_000
    {
        let now_str = now_iso();
        let success_at = if err.is_some() { None } else { Some(now_str.as_str()) };
        store.exec(
            "UPDATE sources SET health=?,observed_at=?,last_success_at=coalesce(?,last_success_at),last_error=? WHERE id=?",
            params![health, &now_str, success_at, err, source_id],
        )?;
    }
    Ok(json!({}))
}
