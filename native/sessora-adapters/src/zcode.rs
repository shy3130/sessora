use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;

use serde_json::{json, Value};

use sessora_core::demand;
use sessora_core::error::{Result, SessoraError};
use sessora_core::types::{IngestEvent, Source};
use sessora_core::util::{id, now_ms, sha256_hex, stable_id};

use crate::io::{iso, read_at, read_only_database};
use crate::{meta_id, SessionWriter, Sink, Stats};

struct ZCodeSessionMeta {
    id: String,
    time_updated: Option<Value>,
    title: Option<String>,
    revert: Option<String>,
    time_deleted: Option<Value>,
    time_archived: Option<Value>,
}

struct ZCodePartRow {
    id: String,
    message_id: String,
    sequence: i64,
    message_sequence: i64,
    message: String,
    ptype: String,
    text: Option<String>,
    tool: Option<String>,
    call_id: Option<String>,
    input: Option<String>,
    output: Option<String>,
    status: Option<String>,
    time_updated: Option<Value>,
}

fn col_to_val(row: &rusqlite::Row<'_>, idx: usize) -> Option<Value> {
    match row.get_ref(idx).ok()? {
        rusqlite::types::ValueRef::Null => None,
        rusqlite::types::ValueRef::Integer(n) => Some(json!(n)),
        rusqlite::types::ValueRef::Real(f) => serde_json::Number::from_f64(f).map(Value::Number),
        rusqlite::types::ValueRef::Text(b) => Some(Value::String(String::from_utf8_lossy(b).into_owned())),
        rusqlite::types::ValueRef::Blob(_) => None,
    }
}

pub fn sync_zcode(
    source: &Source,
    cursors: &HashMap<String, Value>,
    sink: &mut dyn Sink,
    stats: &mut Stats,
    full: bool,
) -> Result<()> {
    let path = format!("{}/cli/db/db.sqlite", source.root_path);
    let wal_path = format!("{path}-wal");
    let fp_items: Vec<Value> = [path.as_str(), wal_path.as_str()]
        .iter()
        .map(|f| {
            if !Path::new(f).exists() {
                return Value::Null;
            }
            let Ok(st) = fs::metadata(f) else {
                return Value::Null;
            };
            let head = read_at(f, 0, 32).unwrap_or_default();
            json!([
                st.ino().to_string(),
                st.len().to_string(),
                (st.mtime_nsec() as i128 + (st.mtime() as i128) * 1_000_000_000).to_string(),
                sha256_hex(&head),
            ])
        })
        .collect();
    let fingerprint = sha256_hex(serde_json::to_string(&fp_items).unwrap_or_default().as_bytes());
    let now_epoch = now_ms();
    if !full {
        if let Some(scan) = cursors.get("catalog") {
            let checked_at = scan.get("checked_at").and_then(|v| v.as_i64()).unwrap_or(0);
            if scan.get("fingerprint").and_then(|v| v.as_str()) == Some(&fingerprint)
                && now_epoch - checked_at < 3_600_000
            {
                stats.skipped = scan.get("sessions").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                return Ok(());
            }
        }
    }

    let db = read_only_database(source, &path)?;
    let mut cols = HashSet::new();
    {
        let mut stmt = db
            .prepare("PRAGMA table_info(part)")
            .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
        let mut rows = stmt
            .query([])
            .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
        while let Some(r) = rows.next().map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))? {
            if let Ok(name) = r.get::<_, String>(1) {
                cols.insert(name);
            }
        }
    }
    demand!(
        ["id", "session_id", "message_id", "sequence", "data"]
            .iter()
            .all(|c| cols.contains(*c)),
        "SCHEMA_UNSUPPORTED",
        "Unsupported ZCode part schema"
    );

    let mut sessions = Vec::new();
    {
        let mut stmt = db
            .prepare("SELECT id,time_updated,title,revert,time_deleted,time_archived FROM session")
            .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
        let mut rows = stmt
            .query([])
            .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
        while let Some(r) = rows.next().map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))? {
            let sid: String = r.get(0).map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
            sessions.push(ZCodeSessionMeta {
                id: sid,
                time_updated: col_to_val(r, 1),
                title: r.get::<_, Option<String>>(2).ok().flatten(),
                revert: r.get::<_, Option<String>>(3).ok().flatten(),
                time_deleted: col_to_val(r, 4),
                time_archived: col_to_val(r, 5),
            });
        }
    }

    let parts_sql = "SELECT p.id,p.message_id,p.sequence,m.sequence AS message_sequence,m.data AS message,
      json_extract(p.data,'$.type') AS type,json_extract(p.data,'$.text') AS text,
      json_extract(p.data,'$.tool') AS tool,json_extract(p.data,'$.callID') AS call_id,
      substr(json_extract(p.data,'$.state.input'),1,2048) AS input,
      substr(coalesce(json_extract(p.data,'$.state.output'),json_extract(p.data,'$.state.error')),1,4096) AS output,
      json_extract(p.data,'$.state.status') AS status,p.time_updated
      FROM part p JOIN message m ON m.id=p.message_id WHERE p.session_id=? AND json_extract(p.data,'$.type') IN ('text','tool','file','compaction') ORDER BY m.sequence,p.sequence";

    let total_sessions = sessions.len();
    let seen_ids: Vec<String> = sessions.iter().map(|s| s.id.clone()).collect();

    for discovered in sessions {
        let run = id("ingest");
        let stream = format!("session:{}", discovered.id);
        let step: Result<()> = (|| {
            let previous = cursors.get(&stream);
            let mark = stable_id(&json!([
                discovered.time_updated,
                discovered.title,
                discovered.revert,
                discovered.time_deleted,
                discovered.time_archived
            ]));
            let prev_checked = previous.and_then(|p| p.get("checked_at")).and_then(|v| v.as_i64()).unwrap_or(0);
            let reconciliation = full || previous.is_none() || now_epoch - prev_checked > 3_600_000;
            let disc_updated = discovered.time_updated.as_ref().and_then(|v| v.as_i64()).unwrap_or(0);
            let overlap = disc_updated >= now_epoch - 2000;
            if !reconciliation
                && !overlap
                && previous.and_then(|p| p.get("mark")).and_then(|v| v.as_str()) == Some(&mark)
            {
                stats.skipped += 1;
                return Ok(());
            }

            db.execute_batch("BEGIN")
                .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
            let read_res: Result<(HashMap<String, Value>, Vec<ZCodePartRow>)> = (|| {
                let mut sess_stmt = db
                    .prepare("SELECT * FROM session WHERE id=?")
                    .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
                let col_names: Vec<String> = sess_stmt
                    .column_names()
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                let mut srows = sess_stmt
                    .query([&discovered.id])
                    .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
                let srow = srows
                    .next()
                    .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?
                    .ok_or_else(|| SessoraError::new("NOT_FOUND", "ZCode session disappeared"))?;
                let mut sess_map = HashMap::new();
                for (i, cname) in col_names.iter().enumerate() {
                    sess_map.insert(cname.clone(), col_to_val(srow, i).unwrap_or(Value::Null));
                }

                let mut pstmt = db
                    .prepare(parts_sql)
                    .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
                let mut prows = pstmt
                    .query([&discovered.id])
                    .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
                let mut out_parts = Vec::new();
                let mut bytes = 0usize;
                while let Some(r) = prows
                    .next()
                    .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?
                {
                    let row = ZCodePartRow {
                        id: r.get(0).map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?,
                        message_id: r.get(1).map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?,
                        sequence: r.get(2).unwrap_or(0),
                        message_sequence: r.get(3).unwrap_or(0),
                        message: r.get::<_, String>(4).unwrap_or_else(|_| "{}".into()),
                        ptype: r.get::<_, String>(5).unwrap_or_default(),
                        text: r.get::<_, Option<String>>(6).ok().flatten(),
                        tool: r.get::<_, Option<String>>(7).ok().flatten(),
                        call_id: r.get::<_, Option<String>>(8).ok().flatten(),
                        input: r.get::<_, Option<String>>(9).ok().flatten(),
                        output: r.get::<_, Option<String>>(10).ok().flatten(),
                        status: r.get::<_, Option<String>>(11).ok().flatten(),
                        time_updated: col_to_val(r, 12),
                    };
                    bytes += row.id.len()
                        + row.message.len()
                        + row.text.as_deref().map_or(0, str::len)
                        + row.input.as_deref().map_or(0, str::len)
                        + row.output.as_deref().map_or(0, str::len)
                        + 64;
                    demand!(
                        bytes <= 64 * 1024 * 1024,
                        "SESSION_TOO_LARGE",
                        "ZCode session exceeds the bounded snapshot budget"
                    );
                    out_parts.push(row);
                }
                stats.bytes_read += bytes;
                Ok((sess_map, out_parts))
            })();

            let (session, rows) = match read_res {
                Ok(v) => {
                    db.execute_batch("COMMIT")
                        .map_err(|e| SessoraError::new("DB_ERROR", e.to_string()))?;
                    v
                }
                Err(e) => {
                    let _ = db.execute_batch("ROLLBACK");
                    return Err(e);
                }
            };

            let sid = session.get("id").and_then(|v| v.as_str()).unwrap_or(&discovered.id);
            let deleted = session.get("time_deleted").map_or(false, |v| !v.is_null());
            let archived = session.get("time_archived").map_or(false, |v| !v.is_null());
            let source_state = if deleted {
                "source_deleted"
            } else if archived {
                "archived"
            } else {
                "present"
            };

            sink.call(
                "ingest.begin",
                json!({
                    "run": run,
                    "replace": true,
                    "session": {
                        "id": meta_id(source, sid),
                        "source_id": source.id,
                        "native_id": sid,
                        "title": session.get("title"),
                        "cwd": session.get("directory"),
                        "parent_native_id": session.get("parent_id"),
                        "source_ref": path,
                        "created_at": iso(session.get("time_created")),
                        "updated_at": iso(session.get("time_updated")),
                        "source_state": source_state,
                    }
                }),
            )?;

            let revert: Option<Value> = session
                .get("revert")
                .and_then(|v| v.as_str())
                .and_then(|s| serde_json::from_str(s).ok());
            let kept: Option<HashSet<String>> = revert
                .as_ref()
                .and_then(|r| r.get("keptMessageIDs"))
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                });
            let cut_after = revert
                .as_ref()
                .and_then(|r| r.get("branchCutAfterMessageID"))
                .map_or(false, |v| !v.is_null());

            {
                let mut writer = SessionWriter::new(sink, run.clone(), stats);
                for row in rows {
                    let message: Value = serde_json::from_str(&row.message).map_err(|_| {
                        sessora_core::error::SessoraError::new("SYNTAX", "Invalid source JSON; original content is not logged")
                    })?;
                    if message.get("synthetic").and_then(|v| v.as_bool()) == Some(true)
                        || message.get("uiVisibility").and_then(|v| v.as_str()) == Some("hidden")
                        || message
                            .get("semantics")
                            .and_then(|s| s.get("uiVisibility"))
                            .and_then(|v| v.as_str())
                            == Some("hidden")
                    {
                        continue;
                    }
                    if let Some(ref kset) = kept {
                        if !kset.contains(&row.message_id) {
                            continue;
                        }
                    }
                    demand!(
                        !cut_after || kept.is_some(),
                        "REVERT_UNSUPPORTED",
                        "Revert without keptMessageIDs requires additional source format support"
                    );

                    let ts = iso(row.time_updated.as_ref());
                    let turn_id = message
                        .get("anchor")
                        .and_then(|a| a.get("turnId"))
                        .and_then(|v| v.as_str())
                        .map(str::to_string);
                    let role = message.get("role").and_then(|v| v.as_str()).unwrap_or("");
                    let sem_kind = message
                        .get("semantics")
                        .and_then(|s| s.get("kind"))
                        .and_then(|v| v.as_str());

                    if row.ptype == "text"
                        && (role == "assistant" || (role == "user" && (sem_kind.is_none() || sem_kind == Some("user_prompt"))))
                    {
                        writer.push(IngestEvent {
                            key: row.id.clone(),
                            part: "text".into(),
                            order: row.message_sequence,
                            suborder: Some(row.sequence),
                            kind: format!("message.{role}"),
                            role: Some(role.to_string()),
                            channel: None,
                            ts,
                            turn_id,
                            call_id: None,
                            text: row.text.clone().unwrap_or_default(),
                            origin: None,
                            shareable: None,
                            complete: None,
                            coverage: None,
                            refs: None,
                        })?;
                    } else if row.ptype == "tool" {
                        let tool_name = row.tool.as_deref().unwrap_or("");
                        let own = tool_name.contains("sessora");
                        let inp = row.input.as_deref().unwrap_or("");
                        writer.push(IngestEvent {
                            key: row.id.clone(),
                            part: "call".into(),
                            order: row.message_sequence,
                            suborder: Some(row.sequence),
                            kind: "tool.call".into(),
                            role: None,
                            channel: None,
                            ts: ts.clone(),
                            turn_id: turn_id.clone(),
                            call_id: row.call_id.clone(),
                            text: format!("{tool_name}\n{inp}"),
                            origin: Some(if own { "sessora_delivery" } else { "native" }.into()),
                            shareable: Some(!own),
                            complete: Some(false),
                            coverage: Some("summary".into()),
                            refs: None,
                        })?;
                        if matches!(row.status.as_deref(), Some("completed" | "error")) {
                            let out = row.output.as_deref().unwrap_or("");
                            writer.push(IngestEvent {
                                key: row.id.clone(),
                                part: "result".into(),
                                order: row.message_sequence,
                                suborder: Some(row.sequence),
                                kind: "tool.result".into(),
                                role: None,
                                channel: None,
                                ts,
                                turn_id,
                                call_id: row.call_id.clone(),
                                text: out.to_string(),
                                origin: None,
                                shareable: Some(!own && !out.contains("\"packet_id\"")),
                                complete: Some(false),
                                coverage: Some("summary".into()),
                                refs: None,
                            })?;
                        }
                    }
                }

                let final_mark = stable_id(&json!([
                    session.get("time_updated"),
                    session.get("title"),
                    session.get("revert"),
                    session.get("time_deleted"),
                    session.get("time_archived")
                ]));
                writer.finish(
                    source,
                    &stream,
                    json!({ "mark": final_mark, "checked_at": now_ms() }),
                )?;
            }
            Ok(())
        })();

        if let Err(err) = step {
            let _ = sink.call("ingest.abort", json!({ "run": run }));
            stats.errors.push(format!("{}: {}", discovered.id, err.message));
        }
    }

    if stats.errors.is_empty() {
        sink.call(
            "source.reconcile",
            json!({ "source_id": source.id, "native_ids": seen_ids }),
        )?;
        sink.call(
            "source.checkpoint",
            json!({
                "source_id": source.id,
                "stream": "catalog",
                "cursor": { "fingerprint": fingerprint, "checked_at": now_ms(), "sessions": total_sessions },
            }),
        )?;
    }
    Ok(())
}
