use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use chrono::{DateTime, SecondsFormat, Utc};
use serde_json::{json, Value};

use sessora_core::error::{Result, SessoraError};
use sessora_core::types::{IngestEvent, Source};
use sessora_core::util::{id, real_within, stable_id};

use crate::io::{
    can_append, iso, json_lines, millis_to_iso, mtime_matches, mtime_ms, read_only_database, signature,
};
use crate::{meta_id, truncate_chars, SessionWriter, Sink, Stats};

const ANTIGRAVITY_PROJECTION: i64 = 1;

struct SummaryMeta {
    title: Option<String>,
    cwd: Option<String>,
    updated_at: Option<String>,
    parent_native_id: Option<String>,
    internal: bool,
}

fn normalize_ts(raw: Option<&str>) -> Option<String> {
    let s = raw?.trim();
    if s.is_empty() {
        return None;
    }
    let normalized = if s.len() >= 11 && s.as_bytes()[10] == b' ' {
        format!("{}T{}", &s[..10], &s[11..])
    } else {
        s.to_string()
    };
    DateTime::parse_from_rfc3339(&normalized)
        .ok()
        .map(|dt| dt.with_timezone(&Utc).to_rfc3339_opts(SecondsFormat::Millis, true))
        .or_else(|| iso(Some(&Value::String(s.to_string()))))
}

fn decode_file_uri(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Ok(hi), Ok(lo)) = (
                u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 2]).unwrap_or(""), 16),
                u8::from_str_radix(std::str::from_utf8(&bytes[i + 2..i + 3]).unwrap_or(""), 16),
            ) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    let decoded = String::from_utf8(out).ok()?;
    if Path::new(&decoded).is_absolute() {
        Some(decoded)
    } else {
        None
    }
}

fn parse_workspace_cwd(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(trimmed) {
        for item in arr {
            if let Some(s) = item.as_str() {
                if let Some(path) = decode_file_uri(s) {
                    return Some(path);
                }
            }
        }
    }
    decode_file_uri(trimmed)
}

fn extract_user_prompt(raw: &str) -> String {
    if let Some(start) = raw.find("<USER_REQUEST>") {
        let after = &raw[start + "<USER_REQUEST>".len()..];
        if let Some(end) = after.find("</USER_REQUEST>") {
            return after[..end].trim().to_string();
        }
    }
    let trimmed = if let Some(cut) = raw.find("\n<ADDITIONAL_METADATA>") {
        &raw[..cut]
    } else {
        raw
    };
    let trimmed2 = if let Some(cut) = trimmed.find("\n<USER_SETTINGS_CHANGE>") {
        &trimmed[..cut]
    } else {
        trimmed
    };
    trimmed2.trim().to_string()
}

pub fn antigravity_events(row: &Value) -> Vec<IngestEvent> {
    let rtype = row.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let order = row.get("step_index").and_then(|v| v.as_i64()).unwrap_or(0);
    let key = order.to_string();
    let ts = normalize_ts(row.get("created_at").and_then(|v| v.as_str()));

    match rtype {
        "USER_INPUT" => {
            let content = row.get("content").and_then(|v| v.as_str()).unwrap_or("");
            let cleaned = extract_user_prompt(content);
            if cleaned.is_empty() {
                return Vec::new();
            }
            vec![IngestEvent {
                key,
                part: "message".into(),
                order,
                suborder: Some(0),
                kind: "message.user".into(),
                role: Some("user".into()),
                channel: None,
                ts,
                turn_id: None,
                call_id: None,
                text: cleaned,
                origin: None,
                shareable: None,
                complete: None,
                coverage: None,
                refs: None,
            }]
        }
        "PLANNER_RESPONSE" => {
            let mut out = Vec::new();
            if let Some(calls) = row.get("tool_calls").and_then(|v| v.as_array()) {
                for (idx, call) in calls.iter().enumerate() {
                    let Some(name) = call.get("name").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let own = name.contains("sessora");
                    let args_val = call.get("args").unwrap_or(&Value::Null);
                    let args_str = serde_json::to_string(args_val).unwrap_or_default();
                    out.push(IngestEvent {
                        key: key.clone(),
                        part: format!("call:{idx}"),
                        order,
                        suborder: Some(idx as i64),
                        kind: "tool.call".into(),
                        role: None,
                        channel: None,
                        ts: ts.clone(),
                        turn_id: None,
                        call_id: None,
                        text: truncate_chars(&format!("{name}\n{args_str}"), 4096),
                        origin: Some(if own { "sessora_delivery" } else { "native" }.into()),
                        shareable: Some(!own),
                        complete: Some(false),
                        coverage: Some("summary".into()),
                        refs: None,
                    });
                }
            }
            if let Some(content) = row.get("content").and_then(|v| v.as_str()) {
                let text = content.trim();
                if !text.is_empty() {
                    out.push(IngestEvent {
                        key,
                        part: "message".into(),
                        order,
                        suborder: Some(1000),
                        kind: "message.assistant".into(),
                        role: Some("assistant".into()),
                        channel: None,
                        ts,
                        turn_id: None,
                        call_id: None,
                        text: text.to_string(),
                        origin: None,
                        shareable: None,
                        complete: None,
                        coverage: None,
                        refs: None,
                    });
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

fn load_summaries(source: &Source) -> HashMap<String, SummaryMeta> {
    let mut map = HashMap::new();
    let db_path = format!("{}/conversation_summaries.db", source.root_path);
    if !Path::new(&db_path).exists() {
        return map;
    }
    let Ok(db) = read_only_database(source, &db_path) else {
        return map;
    };
    let mut cols = HashSet::new();
    if let Ok(mut stmt) = db.prepare("PRAGMA table_info(conversation_summaries)") {
        if let Ok(mut rows) = stmt.query([]) {
            while let Ok(Some(r)) = rows.next() {
                if let Ok(name) = r.get::<_, String>(1) {
                    cols.insert(name);
                }
            }
        }
    }
    if !cols.contains("conversation_id") {
        return map;
    }
    let sel_title = if cols.contains("title") { "title" } else { "''" };
    let sel_ws = if cols.contains("workspace_uris") { "workspace_uris" } else { "''" };
    let sel_ts = if cols.contains("last_modified_time") { "last_modified_time" } else { "''" };
    let sel_parent = if cols.contains("parent_conversation_id") { "parent_conversation_id" } else { "''" };
    let sel_depth = if cols.contains("nesting_depth") { "nesting_depth" } else { "0" };
    let sql = format!(
        "SELECT conversation_id, {sel_title}, {sel_ws}, {sel_ts}, {sel_parent}, {sel_depth} FROM conversation_summaries"
    );
    if let Ok(mut stmt) = db.prepare(&sql) {
        if let Ok(mut rows) = stmt.query([]) {
            while let Ok(Some(r)) = rows.next() {
                let Ok(cid) = r.get::<_, String>(0) else { continue; };
                if cid.is_empty() {
                    continue;
                }
                let title = r.get::<_, String>(1).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
                let ws_raw = r.get::<_, String>(2).unwrap_or_default();
                let ts_raw = r.get::<_, String>(3).unwrap_or_default();
                let parent_raw = r.get::<_, String>(4).unwrap_or_default();
                let depth = r.get::<_, i64>(5).unwrap_or(0);
                let has_parent = !parent_raw.trim().is_empty();
                map.insert(
                    cid,
                    SummaryMeta {
                        title,
                        cwd: parse_workspace_cwd(&ws_raw),
                        updated_at: normalize_ts(Some(&ts_raw)),
                        parent_native_id: if !has_parent { None } else { Some(parent_raw) },
                        internal: depth > 0 || has_parent,
                    },
                );
            }
        }
    }
    map
}

pub fn sync_antigravity(
    source: &Source,
    cursors: &HashMap<String, Value>,
    sink: &mut dyn Sink,
    stats: &mut Stats,
    full: bool,
) -> Result<()> {
    let summaries = load_summaries(source);
    let brain_dir = format!("{}/brain", source.root_path);
    let mut sessions: Vec<(String, String, Option<&SummaryMeta>)> = Vec::new();
    let mut seen_ids = Vec::new();
    let mut found_dirs = HashSet::new();

    if let Ok(entries) = fs::read_dir(&brain_dir) {
        for entry in entries.flatten() {
            let Ok(ft) = entry.file_type() else { continue; };
            if !ft.is_dir() || ft.is_symlink() {
                continue;
            }
            let cid = entry.file_name().to_string_lossy().into_owned();
            if cid.is_empty() || cid.starts_with('.') {
                continue;
            }
            let log_path = entry
                .path()
                .join(".system_generated/logs/transcript.jsonl")
                .to_string_lossy()
                .into_owned();
            if !Path::new(&log_path).is_file() {
                continue;
            }
            found_dirs.insert(cid.clone());
            seen_ids.push(cid.clone());
            sessions.push((cid.clone(), log_path, summaries.get(&cid)));
        }
    }

    stats.files = sessions.len();
    for (cid, file, meta_opt) in sessions {
        let run = id("ingest");
        let stream = format!("session:{cid}");
        let step: Result<()> = (|| {
            let safe = real_within(&source.root_path, &file)?;
            let st = fs::metadata(&safe).map_err(|e| SessoraError::new("IO", e.to_string()))?;
            let previous = cursors.get(&stream);
            let title = meta_opt.and_then(|m| m.title.clone());
            let cwd = meta_opt.and_then(|m| m.cwd.clone());
            let parent = meta_opt.and_then(|m| m.parent_native_id.clone());
            let internal = meta_opt.map_or(false, |m| m.internal);
            let visibility = if internal { "internal" } else { "user" };
            let metadata_hash = stable_id(&json!([title, cwd, parent, visibility]));

            if !full {
                if let Some(prev) = previous {
                    if prev.get("projection").and_then(|v| v.as_i64()) == Some(ANTIGRAVITY_PROJECTION)
                        && prev.get("visibility").and_then(|v| v.as_str()).unwrap_or("user") == visibility
                        && prev.get("metadata_hash").and_then(|v| v.as_str()) == Some(&metadata_hash)
                        && prev.get("size").and_then(|v| v.as_u64()) == Some(st.len())
                        && mtime_matches(&st, prev.get("mtime"))
                        && prev.get("ino").and_then(|v| v.as_u64()) == Some(st.ino())
                    {
                        stats.skipped += 1;
                        return Ok(());
                    }
                }
            }

            let append = !full
                && previous.and_then(|p| p.get("projection")).and_then(|v| v.as_i64())
                    == Some(ANTIGRAVITY_PROJECTION)
                && previous
                    .and_then(|p| p.get("visibility"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("user")
                    == visibility
                && can_append(&safe, previous)?;

            let mut offset = if append {
                previous.and_then(|p| p.get("offset")).and_then(|v| v.as_u64()).unwrap_or(0)
            } else {
                0
            };

            let updated_at = meta_opt
                .and_then(|m| m.updated_at.clone())
                .or_else(|| millis_to_iso(mtime_ms(&st) as i64));

            sink.call(
                "ingest.begin",
                json!({
                    "run": run,
                    "replace": !append,
                    "session": {
                        "id": meta_id(source, &cid),
                        "source_id": source.id,
                        "native_id": cid,
                        "title": title,
                        "cwd": cwd,
                        "parent_native_id": parent,
                        "source_ref": safe,
                        "updated_at": updated_at,
                        "source_state": "present",
                    }
                }),
            )?;

            {
                let mut writer = SessionWriter::new(sink, run.clone(), stats);
                json_lines(&safe, offset, st.len(), |row, end| {
                    writer.stats.bytes_read += (end - offset) as usize;
                    offset = end;
                    for mut ev in antigravity_events(&row) {
                        if internal {
                            ev.shareable = Some(false);
                        }
                        writer.push(ev)?;
                    }
                    Ok(())
                })?;
                let mut sig = signature(&safe, offset)?;
                let obj = sig.as_object_mut().unwrap();
                obj.insert("offset".into(), json!(offset));
                obj.insert("metadata_hash".into(), json!(metadata_hash));
                obj.insert("projection".into(), json!(ANTIGRAVITY_PROJECTION));
                obj.insert("visibility".into(), json!(visibility));
                writer.finish(source, &stream, sig)?;
            }

            Ok(())
        })();

        if let Err(err) = step {
            let _ = sink.call("ingest.abort", json!({ "run": run }));
            stats.errors.push(format!("{cid}: {}", err.message));
        }
    }

    if stats.errors.is_empty() && Path::new(&brain_dir).exists() {
        sink.call(
            "source.reconcile",
            json!({ "source_id": source.id, "native_ids": seen_ids }),
        )?;
    }
    Ok(())
}
