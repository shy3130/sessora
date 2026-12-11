use std::collections::{HashMap, HashSet};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use regex::Regex;
use serde_json::{json, Value};

use sessora_core::demand;
use sessora_core::error::{Result, SessoraError};
use sessora_core::types::{IngestEvent, Source};
use sessora_core::util::{id, real_within, stable_id, within};

use crate::io::{can_append, files, iso, json_lines, millis_to_iso, mtime_matches, mtime_ms, read_at, signature, text_blocks};
use crate::{meta_id, SessionWriter, Sink, Stats};

fn local_meta_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^local_[\da-f-]+\.json$").unwrap())
}

fn uuid36_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"(?i)^[\da-f-]{36}$").unwrap())
}

fn claude_ver_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^2\.1\.").unwrap())
}

static META_CACHE: OnceLock<Mutex<HashMap<String, (String, Value)>>> = OnceLock::new();

fn read_desktop_meta(source: &Source, file: &str, stats: &mut Stats) -> Result<Value> {
    real_within(&source.root_path, file)?;
    let st = fs::metadata(file).map_err(|e| SessoraError::new("IO", e.to_string()))?;
    let stamp = stable_id(&json!([st.ino(), st.len(), mtime_ms(&st)]));
    let cache = META_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some((cached_stamp, val)) = guard.get(file) {
            if cached_stamp == &stamp {
                return Ok(val.clone());
            }
        }
    }
    demand!(
        st.is_file() && st.len() <= 2 * 1024 * 1024,
        "SCHEMA_UNSUPPORTED",
        "Claude desktop metadata exceeds 2 MiB"
    );
    let bytes = read_at(file, 0, st.len() as usize + 1)?;
    stats.bytes_read += bytes.len();
    demand!(
        bytes.len() as u64 == st.len(),
        "SOURCE_CHANGED",
        "Claude desktop metadata changed during reading"
    );
    let row: Value = serde_json::from_slice(&bytes)
        .map_err(|_| SessoraError::new("SYNTAX", "Invalid source JSON; original content is not logged"))?;
    let mut picked = serde_json::Map::new();
    for key in ["sessionId", "cliSessionId", "cwd", "title", "createdAt", "lastActivityAt", "isArchived", "userSelectedFolders"] {
        if let Some(v) = row.get(key) {
            picked.insert(key.to_string(), v.clone());
        }
    }
    let val = Value::Object(picked);
    if let Ok(mut guard) = cache.lock() {
        if guard.len() >= 2048 {
            if let Some(first) = guard.keys().next().cloned() {
                guard.remove(&first);
            }
        }
        guard.insert(file.to_string(), (stamp, val.clone()));
    }
    Ok(val)
}

pub fn claude_cwd(root: &str, cwd: Option<&Value>) -> Option<String> {
    let s = cwd.and_then(|v| v.as_str())?;
    if Path::new(s).is_absolute()
        && !within(root, s)
        && !matches!(s, "/private/var/empty" | "/var/empty")
    {
        Some(s.to_string())
    } else {
        None
    }
}

struct ClaudeEntry {
    file: String,
    native: String,
    cli_id: String,
    parent: Option<String>,
    metadata: Option<Value>,
}

fn claude_catalog(source: &Source, stats: &mut Stats) -> Vec<ClaudeEntry> {
    let mut entries = Vec::new();
    let projects_dir = format!("{}/projects", source.root_path);
    for file in files(&projects_dir, 3, |n| n.ends_with(".jsonl")) {
        let p = Path::new(&file);
        let native = p
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let parent_dir = p.parent();
        let subagent = parent_dir
            .and_then(|d| d.file_name())
            .map(|s| s == "subagents")
            .unwrap_or(false);
        let owner_dir = parent_dir
            .and_then(|d| d.parent())
            .and_then(|d| d.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        entries.push(ClaudeEntry {
            file,
            cli_id: if subagent { owner_dir.clone() } else { native.clone() },
            parent: if subagent { Some(owner_dir) } else { None },
            native,
            metadata: None,
        });
    }

    for directory in ["local-agent-mode-sessions", "claude-code-sessions"] {
        let base_dir = format!("{}/{directory}", source.root_path);
        for path in files(&base_dir, 2, |n| local_meta_re().is_match(n)) {
            let step: Result<()> = (|| {
                let meta = read_desktop_meta(source, &path, stats)?;
                let local = Path::new(&path)
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let cli_sid = meta.get("cliSessionId").and_then(|v| v.as_str()).unwrap_or("");
                demand!(
                    meta.get("sessionId").and_then(|v| v.as_str()) == Some(&local)
                        && uuid36_re().is_match(cli_sid),
                    "SCHEMA_UNSUPPORTED",
                    "Unsupported Claude desktop session identity"
                );
                let uuid = &local[6..];
                let folders = meta.get("userSelectedFolders").and_then(|v| v.as_array());
                let cwd = if directory == "local-agent-mode-sessions" {
                    if folders.map(|f| f.len()) == Some(1) {
                        claude_cwd(&source.root_path, folders.and_then(|f| f.first()))
                    } else {
                        None
                    }
                } else {
                    claude_cwd(&source.root_path, meta.get("cwd"))
                };
                let archived = meta.get("isArchived").and_then(|v| v.as_bool()) == Some(true);
                let display = json!({
                    "title": meta.get("title").and_then(|v| v.as_str()),
                    "cwd": cwd,
                    "created_at": meta.get("createdAt"),
                    "updated_at": meta.get("lastActivityAt"),
                    "archived": archived,
                });
                let meta_parent = Path::new(&path)
                    .parent()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let short_u: String = uuid.chars().take(8).collect();
                let target_name = format!("{cli_sid}.jsonl");
                let mut transcripts = Vec::new();
                for sub in [&short_u, uuid, &local] {
                    let candidate_root = format!("{meta_parent}/{sub}/.claude/projects");
                    if Path::new(&candidate_root).exists() {
                        transcripts.extend(files(&candidate_root, 2, |n| n == target_name));
                    }
                }
                demand!(
                    transcripts.len() <= 1,
                    "SCHEMA_UNSUPPORTED",
                    "Ambiguous Claude desktop transcript; previous history preserved"
                );
                if let Some(tfile) = transcripts.into_iter().next() {
                    entries.push(ClaudeEntry {
                        file: tfile,
                        native: local,
                        cli_id: cli_sid.to_string(),
                        parent: None,
                        metadata: Some(display),
                    });
                }
                Ok(())
            })();
            if let Err(e) = step {
                let bname = Path::new(&path)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or(path);
                stats.errors.push(format!("{bname}: {}", e.message));
            }
        }
    }
    entries
}

fn claude_header(file: &str) -> Result<Option<Value>> {
    let mut found: Option<Value> = None;
    json_lines(file, 0, u64::MAX, |row, _| {
        if found.is_some() {
            return Ok(());
        }
        let rtype = row.get("type").and_then(|v| v.as_str()).unwrap_or("");
        let is_meta = row.get("isMeta").and_then(|v| v.as_bool()) == Some(true);
        if !matches!(rtype, "user" | "assistant") || is_meta {
            return Ok(());
        }
        let msg = row.get("message").filter(|v| v.is_object());
        let uuid_str = row.get("uuid").and_then(|v| v.as_str());
        demand!(
            msg.is_some() && uuid_str.is_some(),
            "SCHEMA_UNSUPPORTED",
            "Unsupported Claude message envelope"
        );
        let title = if rtype == "user" {
            let txt = text_blocks(msg.unwrap().get("content").unwrap_or(&Value::Null));
            let collapsed: String = txt.split_whitespace().collect::<Vec<_>>().join(" ");
            let sliced: String = collapsed.chars().take(100).collect();
            Some(sliced)
        } else {
            None
        };
        found = Some(json!({
            "cwd": row.get("cwd"),
            "created_at": row.get("timestamp"),
            "version": row.get("version"),
            "title": title,
        }));
        Ok(())
    })?;
    Ok(found)
}

pub fn claude_events(row: &Value, key: &str, order: i64) -> Result<Vec<IngestEvent>> {
    let rtype = row.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let is_meta = row.get("isMeta").and_then(|v| v.as_bool()) == Some(true);
    if !matches!(rtype, "user" | "assistant") || is_meta {
        return Ok(Vec::new());
    }
    let msg = row.get("message").filter(|v| v.is_object());
    let uuid_str = row.get("uuid").and_then(|v| v.as_str());
    let role_ok = msg
        .and_then(|m| m.get("role"))
        .map_or(true, |r| r.as_str() == Some(rtype));
    let raw_content = msg.and_then(|m| m.get("content"));
    let content_ok = raw_content.map_or(false, |c| c.is_string() || c.is_array());
    demand!(
        msg.is_some() && role_ok && uuid_str.is_some() && content_ok,
        "SCHEMA_UNSUPPORTED",
        "Unsupported Claude message envelope"
    );
    let ver = row.get("version").and_then(|v| v.as_str()).unwrap_or("");
    demand!(
        claude_ver_re().is_match(ver),
        "SCHEMA_UNSUPPORTED",
        "Unverified Claude transcript version; previous history preserved"
    );

    let ts = row.get("timestamp").and_then(|v| v.as_str()).map(str::to_string);
    let turn_id = row.get("promptId").and_then(|v| v.as_str()).map(str::to_string);
    let blocks: Vec<Value> = if let Some(s) = raw_content.unwrap().as_str() {
        vec![json!({ "type": "text", "text": s })]
    } else {
        raw_content.unwrap().as_array().cloned().unwrap_or_default()
    };

    let mut out = Vec::new();
    for (idx, block) in blocks.iter().enumerate() {
        let Some(obj) = block.as_object() else {
            continue;
        };
        let btype = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
        if btype == "text" {
            if let Some(txt) = obj.get("text").and_then(|v| v.as_str()) {
                if !txt.is_empty() {
                    out.push(IngestEvent {
                        key: key.to_string(),
                        part: format!("text:{idx}"),
                        order,
                        suborder: Some(idx as i64),
                        kind: format!("message.{rtype}"),
                        role: Some(rtype.to_string()),
                        channel: None,
                        ts: ts.clone(),
                        turn_id: turn_id.clone(),
                        call_id: None,
                        text: txt.to_string(),
                        origin: None,
                        shareable: None,
                        complete: None,
                        coverage: None,
                        refs: None,
                    });
                }
            }
        } else if btype == "tool_use" && rtype == "assistant" {
            if let (Some(bid), Some(name)) = (
                obj.get("id").and_then(|v| v.as_str()),
                obj.get("name").and_then(|v| v.as_str()),
            ) {
                let own = name.contains("sessora");
                let inp = serde_json::to_string(obj.get("input").unwrap_or(&json!({}))).unwrap_or_default();
                let combined: String = format!("{name}\n{inp}").chars().take(4096).collect();
                out.push(IngestEvent {
                    key: key.to_string(),
                    part: format!("call:{idx}"),
                    order,
                    suborder: Some(idx as i64),
                    kind: "tool.call".into(),
                    role: None,
                    channel: None,
                    ts: ts.clone(),
                    turn_id: turn_id.clone(),
                    call_id: Some(bid.to_string()),
                    text: combined,
                    origin: Some(if own { "sessora_delivery" } else { "native" }.into()),
                    shareable: Some(!own),
                    complete: Some(false),
                    coverage: Some("summary".into()),
                    refs: None,
                });
            }
        } else if btype == "tool_result" && rtype == "user" {
            if let Some(tid) = obj.get("tool_use_id").and_then(|v| v.as_str()) {
                let text = text_blocks(obj.get("content").unwrap_or(&Value::Null));
                let trimmed: String = text.chars().take(4096).collect();
                let shareable = !text.contains("\"packet_id\"");
                out.push(IngestEvent {
                    key: key.to_string(),
                    part: format!("result:{idx}"),
                    order,
                    suborder: Some(idx as i64),
                    kind: "tool.result".into(),
                    role: None,
                    channel: None,
                    ts: ts.clone(),
                    turn_id: turn_id.clone(),
                    call_id: Some(tid.to_string()),
                    text: trimmed,
                    origin: None,
                    shareable: Some(shareable),
                    complete: Some(false),
                    coverage: Some("summary".into()),
                    refs: None,
                });
            }
        }
    }
    Ok(out)
}

pub fn sync_claude(
    source: &Source,
    cursors: &HashMap<String, Value>,
    sink: &mut dyn Sink,
    stats: &mut Stats,
    full: bool,
) -> Result<()> {
    let entries = claude_catalog(source, stats);
    stats.files = entries.len();
    let seen_native: Vec<String> = entries.iter().map(|e| e.native.clone()).collect();

    for entry in entries {
        let run = id("ingest");
        let step: Result<()> = (|| {
            let file = real_within(&source.root_path, &entry.file)?;
            let stream = format!("session:{}", entry.native);
            let previous = cursors.get(&stream);
            let st = fs::metadata(&file)
                .map_err(|e| sessora_core::error::SessoraError::new("IO", e.to_string()))?;
            let meta_hash = stable_id(&entry.metadata.as_ref().cloned().unwrap_or(Value::Null));

            if !full {
                if let Some(prev) = previous {
                    if prev.get("projection").and_then(|v| v.as_i64()) == Some(1)
                        && prev.get("file").and_then(|v| v.as_str()) == Some(&file)
                        && prev.get("size").and_then(|v| v.as_u64()) == Some(st.len())
                        && mtime_matches(&st, prev.get("mtime"))
                        && prev.get("ino").and_then(|v| v.as_u64()) == Some(st.ino())
                        && prev.get("metadata_hash").and_then(|v| v.as_str()) == Some(&meta_hash)
                    {
                        stats.skipped += 1;
                        return Ok(());
                    }
                }
            }

            let append = !full
                && previous.and_then(|p| p.get("projection")).and_then(|v| v.as_i64()) == Some(1)
                && previous.and_then(|p| p.get("file")).and_then(|v| v.as_str()) == Some(&file)
                && can_append(&file, previous)?;
            let header = if append {
                previous.and_then(|p| p.get("header")).cloned()
            } else {
                claude_header(&file)?
            };
            let Some(header) = header else {
                return Ok(());
            };
            let h_ver = header.get("version").and_then(|v| v.as_str()).unwrap_or("");
            demand!(
                claude_ver_re().is_match(h_ver),
                "SCHEMA_UNSUPPORTED",
                "Unverified Claude transcript version; previous history preserved"
            );

            let mut title = entry
                .metadata
                .as_ref()
                .and_then(|m| m.get("title"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
                .or_else(|| {
                    if append {
                        previous.and_then(|p| p.get("title")).and_then(|v| v.as_str()).map(str::to_string)
                    } else {
                        header.get("title").and_then(|v| v.as_str()).map(str::to_string)
                    }
                });

            let cwd = if let Some(ref meta) = entry.metadata {
                meta.get("cwd").cloned().unwrap_or(Value::Null)
            } else {
                claude_cwd(&source.root_path, header.get("cwd"))
                    .map(Value::String)
                    .unwrap_or(Value::Null)
            };
            let archived = entry
                .metadata
                .as_ref()
                .and_then(|m| m.get("archived"))
                .and_then(|v| v.as_bool())
                == Some(true);
            let created_at = iso(entry
                .metadata
                .as_ref()
                .and_then(|m| m.get("created_at"))
                .or_else(|| header.get("created_at")));
            let updated_at = iso(entry.metadata.as_ref().and_then(|m| m.get("updated_at")))
                .or_else(|| millis_to_iso(mtime_ms(&st) as i64));

            let uid = meta_id(source, &entry.native);
            sink.call(
                "ingest.begin",
                json!({
                    "run": run,
                    "replace": !append,
                    "session": {
                        "id": uid,
                        "source_id": source.id,
                        "native_id": entry.native,
                        "parent_native_id": entry.parent,
                        "title": title,
                        "cwd": cwd,
                        "source_ref": file,
                        "created_at": created_at,
                        "updated_at": updated_at,
                        "source_state": if archived { "archived" } else { "present" },
                    }
                }),
            )?;

            let mut hidden_calls: HashSet<String> = if append {
                previous
                    .and_then(|p| p.get("hidden_calls"))
                    .and_then(|v| v.as_array())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                HashSet::new()
            };
            let mut offset = if append {
                previous.and_then(|p| p.get("offset")).and_then(|v| v.as_u64()).unwrap_or(0)
            } else {
                0
            };

            {
                let mut writer = SessionWriter::new(sink, run.clone(), stats);
                json_lines(&file, offset, u64::MAX, |row, end| {
                    writer.stats.bytes_read += (end - offset) as usize;
                    offset = end;
                    let rtype = row.get("type").and_then(|v| v.as_str()).unwrap_or("");
                    if rtype == "custom-title" {
                        if let Some(ct) = row.get("customTitle").and_then(|v| v.as_str()) {
                            title = Some(ct.chars().take(512).collect());
                        }
                    }
                    if matches!(rtype, "user" | "assistant") {
                        demand!(
                            row.get("sessionId").and_then(|v| v.as_str()) == Some(&entry.cli_id),
                            "SCHEMA_UNSUPPORTED",
                            "Claude transcript session identity mismatch"
                        );
                        let uuid_str = row.get("uuid").and_then(|v| v.as_str()).unwrap_or("");
                        for mut ev in claude_events(&row, uuid_str, offset as i64)? {
                            if ev.kind == "tool.call" && ev.shareable == Some(false) {
                                if let Some(cid) = &ev.call_id {
                                    hidden_calls.insert(cid.clone());
                                }
                            }
                            if ev.kind == "tool.result" {
                                if let Some(cid) = &ev.call_id {
                                    if hidden_calls.remove(cid) {
                                        ev.shareable = Some(false);
                                        ev.origin = Some("sessora_delivery".into());
                                    }
                                }
                            }
                            writer.push(ev)?;
                        }
                    }
                    Ok(())
                })?;

                let mut cur = signature(&file, offset)?;
                let obj = cur.as_object_mut().unwrap();
                obj.insert("offset".into(), json!(offset));
                obj.insert("file".into(), json!(file));
                obj.insert("header".into(), header);
                obj.insert("title".into(), title.as_deref().map(|s| Value::String(s.to_string())).unwrap_or(Value::Null));
                let hidden_vec: Vec<String> = hidden_calls.into_iter().collect();
                obj.insert("hidden_calls".into(), json!(hidden_vec));
                obj.insert("metadata_hash".into(), json!(meta_hash));
                obj.insert("projection".into(), json!(1));
                writer.finish(source, &stream, cur)?;
            }

            if let Some(t) = title {
                sink.call("native.title", json!({ "uid": uid, "title": t }))?;
            }
            Ok(())
        })();

        if let Err(err) = step {
            let _ = sink.call("ingest.abort", json!({ "run": run }));
            stats.errors.push(format!("{}: {}", entry.native, err.message));
        }
    }

    if stats.errors.is_empty() {
        sink.call(
            "source.reconcile",
            json!({ "source_id": source.id, "native_ids": seen_native }),
        )?;
    }
    Ok(())
}
