use std::collections::HashMap;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::{json, Value};

use sessora_core::demand;
use sessora_core::error::Result;
use sessora_core::types::{IngestEvent, Source};
use sessora_core::util::{id, real_within};

use crate::io::{can_append, files, iso, millis_to_iso, mtime_matches, mtime_ms, signature, text_blocks};
use crate::zstd_frames::for_each_frame;
use crate::{meta_id, truncate_chars, SessionWriter, Sink, Stats};

fn session_file_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^session(?:\.v(\d+))?\.jsonl\.zstd$").unwrap())
}

pub fn dsh_events(row: &Value) -> Vec<IngestEvent> {
    if let Some(op) = row.get("surfaceOp").and_then(|v| v.as_str()) {
        if op != "append" {
            return Vec::new();
        }
    }
    let seq = row.get("seq").and_then(|v| v.as_i64()).unwrap_or(0);
    let key = seq.to_string();
    let ts = iso(row.get("time"));
    let p = row.get("data").unwrap_or(&Value::Null);
    let turn_id = p.get("turn").and_then(|v| {
        if let Some(s) = v.as_str() {
            Some(s.to_string())
        } else if let Some(n) = v.as_i64() {
            Some(n.to_string())
        } else {
            None
        }
    });
    let rtype = row.get("type").and_then(|v| v.as_str()).unwrap_or("");
    match rtype {
        "user/message" => {
            if let Some(kind) = p.get("source").and_then(|s| s.get("kind")).and_then(|k| k.as_str()) {
                if kind != "user" {
                    return Vec::new();
                }
            }
            vec![IngestEvent {
                key,
                part: "message".into(),
                order: seq,
                suborder: None,
                kind: "message.user".into(),
                role: Some("user".into()),
                channel: None,
                ts,
                turn_id,
                call_id: None,
                text: text_blocks(p.get("content").unwrap_or(&Value::Null)),
                origin: None,
                shareable: None,
                complete: None,
                coverage: None,
                refs: None,
            }]
        }
        "assistant/message" => {
            let text = text_blocks(
                p.get("message")
                    .and_then(|m| m.get("content"))
                    .unwrap_or(&Value::Null),
            );
            if text.is_empty() {
                Vec::new()
            } else {
                vec![IngestEvent {
                    key,
                    part: "message".into(),
                    order: seq,
                    suborder: None,
                    kind: "message.assistant".into(),
                    role: Some("assistant".into()),
                    channel: None,
                    ts,
                    turn_id,
                    call_id: None,
                    text,
                    origin: None,
                    shareable: None,
                    complete: None,
                    coverage: None,
                    refs: None,
                }]
            }
        }
        "tool/call" => {
            let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let own = name.contains("sessora");
            let args = p.get("arguments").and_then(|v| v.as_str()).unwrap_or("");
            vec![IngestEvent {
                key,
                part: "call".into(),
                order: seq,
                suborder: None,
                kind: "tool.call".into(),
                role: None,
                channel: None,
                ts,
                turn_id,
                call_id: p.get("callId").and_then(|v| v.as_str()).map(str::to_string),
                text: truncate_chars(&format!("{name}\n{args}"), 4096),
                origin: Some(if own { "sessora_delivery" } else { "native" }.into()),
                shareable: Some(!own),
                complete: Some(false),
                coverage: Some("summary".into()),
                refs: None,
            }]
        }
        "tool/result" => {
            let text = text_blocks(
                p.get("message")
                    .and_then(|m| m.get("content"))
                    .unwrap_or(&Value::Null),
            );
            let shareable = !text.contains("\"packet_id\"");
            vec![IngestEvent {
                key,
                part: "result".into(),
                order: seq,
                suborder: None,
                kind: "tool.result".into(),
                role: None,
                channel: None,
                ts,
                turn_id,
                call_id: p
                    .get("message")
                    .and_then(|m| m.get("toolCallId"))
                    .and_then(|v| v.as_str())
                    .map(str::to_string),
                text: truncate_chars(&text, 4096),
                origin: None,
                shareable: Some(shareable),
                complete: Some(false),
                coverage: Some("summary".into()),
                refs: None,
            }]
        }
        _ => Vec::new(),
    }
}

pub fn sync_dsh(
    source: &Source,
    cursors: &HashMap<String, Value>,
    sink: &mut dyn Sink,
    stats: &mut Stats,
    full: bool,
) -> Result<()> {
    let sessions_dir = format!("{}/sessions", source.root_path);
    let candidates = files(&sessions_dir, 6, |n| session_file_regex().is_match(n));
    let mut selected: HashMap<String, (u64, String)> = HashMap::new();
    for path in candidates {
        let dir = Path::new(&path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = Path::new(&path)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let ver: u64 = session_file_regex()
            .captures(&name)
            .and_then(|c| c.get(1))
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);
        match selected.get(&dir) {
            Some((old_v, _)) if *old_v >= ver => {}
            _ => {
                selected.insert(dir, (ver, path));
            }
        }
    }
    stats.files = selected.len();
    let mut seen: Vec<String> = Vec::new();

    for (_, file) in selected.into_values() {
        let run = id("ingest");
        let step: Result<()> = (|| {
            real_within(&source.root_path, &file)?;
            let previous = cursors.get(&file);
            let st = fs::metadata(&file)
                .map_err(|e| sessora_core::error::SessoraError::new("IO", e.to_string()))?;
            if !full {
                if let Some(prev) = previous {
                    if prev.get("size").and_then(|v| v.as_u64()) == Some(st.len())
                        && mtime_matches(&st, prev.get("mtime"))
                        && prev.get("ino").and_then(|v| v.as_u64()) == Some(st.ino())
                    {
                        if let Some(hid) = prev.get("header").and_then(|h| h.get("id")).and_then(|v| v.as_str()) {
                            seen.push(hid.to_string());
                        }
                        stats.skipped += 1;
                        return Ok(());
                    }
                }
            }

            let append = !full && can_append(&file, previous)?;
            let header: Value = if append {
                if let Some(h) = previous.and_then(|p| p.get("header")) {
                    h.clone()
                } else {
                    read_first_header(&file)?
                }
            } else {
                read_first_header(&file)?
            };

            let hid = header
                .get("id")
                .and_then(|v| v.as_str())
                .ok_or_else(|| sessora_core::error::SessoraError::new("SCHEMA_UNSUPPORTED", "Missing DSH session id"))?
                .to_string();
            seen.push(hid.clone());
            demand!(
                header.get("version").and_then(|v| v.as_i64()) == Some(4),
                "SCHEMA_UNSUPPORTED",
                format!("Unsupported DSH generation {}", header["version"])
            );

            let uid = meta_id(source, &hid);
            let mut title = previous
                .and_then(|p| p.get("title"))
                .and_then(|v| v.as_str())
                .map(str::to_string);

            sink.call(
                "ingest.begin",
                json!({
                    "run": run,
                    "replace": !append,
                    "session": {
                        "id": uid,
                        "source_id": source.id,
                        "native_id": hid,
                        "cwd": header.get("cwd"),
                        "parent_native_id": header.get("parentSession"),
                        "title": title,
                        "created_at": iso(header.get("createdAt")),
                        "updated_at": millis_to_iso(mtime_ms(&st) as i64),
                        "source_ref": file,
                    }
                }),
            )?;

            let mut offset = if append {
                previous.and_then(|p| p.get("offset")).and_then(|v| v.as_u64()).unwrap_or(0)
            } else {
                0
            };
            let mut last_seq = if append {
                previous.and_then(|p| p.get("last_seq")).and_then(|v| v.as_i64()).unwrap_or(-1)
            } else {
                -1
            };

            {
                let mut writer = SessionWriter::new(sink, run.clone(), stats);
                for_each_frame(&file, offset, |frame| {
                    demand!(
                        frame.text.ends_with('\n'),
                        "ZSTD_CORRUPT",
                        "Complete DSH frame does not end at a JSONL boundary"
                    );
                    for line in frame.text.split('\n') {
                        if line.is_empty() {
                            continue;
                        }
                        let row: Value = serde_json::from_str(line).map_err(|_| {
                            sessora_core::error::SessoraError::new("SYNTAX", "Invalid source JSON; original content is not logged")
                        })?;
                        if row.get("type").and_then(|v| v.as_str()) == Some("session") {
                            continue;
                        }
                        let seq = row.get("seq").and_then(|v| v.as_i64()).unwrap_or(-999999);
                        demand!(
                            seq == last_seq + 1,
                            "SEQUENCE_GAP",
                            "DSH event sequence is not contiguous"
                        );
                        last_seq = seq;
                        if row.get("type").and_then(|v| v.as_str()) == Some("session/title") {
                            if let Some(t) = row.get("data").and_then(|d| d.get("title")).and_then(|v| v.as_str()) {
                                title = Some(t.to_string());
                            }
                        }
                        for ev in dsh_events(&row) {
                            writer.push(ev)?;
                        }
                    }
                    offset = frame.end;
                    writer.stats.bytes_read += frame.bytes;
                    Ok(())
                })?;

                let mut cur = signature(&file, offset)?;
                let obj = cur.as_object_mut().unwrap();
                obj.insert("offset".into(), json!(offset));
                obj.insert("last_seq".into(), json!(last_seq));
                obj.insert("title".into(), title.as_deref().map(|s| Value::String(s.to_string())).unwrap_or(Value::Null));
                obj.insert("header".into(), header.clone());
                writer.finish(source, &file, cur)?;
            }

            if let Some(t) = title {
                sink.call("native.title", json!({ "uid": uid, "title": t }))?;
            }
            Ok(())
        })();

        if let Err(err) = step {
            let _ = sink.call("ingest.abort", json!({ "run": run }));
            let base = Path::new(&file)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| file.clone());
            stats.errors.push(format!("{base}: {}", err.message));
        }
    }

    if stats.errors.is_empty() && Path::new(&sessions_dir).exists() {
        sink.call(
            "source.reconcile",
            json!({ "source_id": source.id, "native_ids": seen }),
        )?;
    }
    Ok(())
}

fn read_first_header(file: &str) -> Result<Value> {
    let mut found: Option<Value> = None;
    for_each_frame(file, 0, |frame| {
        if found.is_none() {
            let row: Value = serde_json::from_str(frame.text.trim()).map_err(|_| {
                sessora_core::error::SessoraError::new("SYNTAX", "Invalid source JSON; original content is not logged")
            })?;
            found = Some(row);
        }
        Ok(())
    })?;
    found.ok_or_else(|| sessora_core::error::SessoraError::new("INCOMPLETE_SOURCE", "DSH header frame incomplete"))
}
