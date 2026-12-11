use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde_json::{json, Value};

use sessora_core::demand;
use sessora_core::error::Result;
use sessora_core::types::{IngestEvent, Source};
use sessora_core::util::{id, real_within, sha256_hex, stable_id};

use crate::io::{
    can_append, compressed_first_line, compressed_json_lines, files, first_line, iso,
    json_lines, mtime_matches, mtime_ms, read_only_database, signature, text_blocks,
};
use crate::{meta_id, truncate_chars, SessionWriter, Sink, Stats};

const CODEX_PROJECTION: i64 = 2;

fn uuid_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}").unwrap()
    })
}

// The newer releases listed here were checked against their on-disk session logs.
fn supported_version(version: &str) -> bool {
    static LEGACY: OnceLock<Regex> = OnceLock::new();
    LEGACY
        .get_or_init(|| Regex::new(r"^0\.(164|165|166)\.").unwrap())
        .is_match(version)
        || matches!(
            version,
            "0.167.0-alpha.3.2"
                | "0.167.0-alpha.4.1"
                | "0.169.0-alpha.11.1"
                | "0.169.1"
                | "0.171.0"
                | "0.171.0-alpha.13"
                | "0.171.0-alpha.13.2"
                | "0.173.0-alpha.4.1"
                | "0.174.0-alpha.17"
                | "0.174.0"
        )
}

pub fn codex_events(row: &Value, key: &str, order: i64) -> Vec<IngestEvent> {
    let p = row.get("payload").unwrap_or(&Value::Null);
    let ts = row.get("timestamp").and_then(|v| v.as_str()).map(str::to_string);
    let turn_id = p.get("turn_id").and_then(|v| v.as_str()).map(str::to_string);
    let row_type = row.get("type").and_then(|v| v.as_str()).unwrap_or("");
    let p_type = p.get("type").and_then(|v| v.as_str()).unwrap_or("");

    if row_type == "event_msg" && p_type == "item_completed" {
        let item = p.get("item").unwrap_or(&Value::Null);
        let t = item.get("type").and_then(|v| v.as_str()).unwrap_or("").to_ascii_lowercase();
        if t == "usermessage" || t == "agentmessage" {
            let mut text = text_blocks(item.get("content").unwrap_or(&Value::Null));
            if text.is_empty() {
                text = item
                    .get("message")
                    .or_else(|| item.get("text"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
            }
            if text.is_empty() {
                return Vec::new();
            }
            let is_user = t == "usermessage";
            return vec![IngestEvent {
                key: key.to_string(),
                part: "message".into(),
                order,
                suborder: None,
                kind: if is_user { "message.user" } else { "message.assistant" }.into(),
                role: Some(if is_user { "user" } else { "assistant" }.into()),
                channel: item.get("phase").and_then(|v| v.as_str()).map(str::to_string),
                ts,
                turn_id,
                call_id: None,
                text,
                origin: None,
                shareable: None,
                complete: None,
                coverage: None,
                refs: None,
            }];
        }
        if t == "filechange" {
            let changes = serde_json::to_string(item.get("changes").unwrap_or(&json!({}))).unwrap_or_default();
            return vec![IngestEvent {
                key: key.to_string(),
                part: "files".into(),
                order,
                suborder: None,
                kind: "file.change".into(),
                role: None,
                channel: None,
                ts,
                turn_id,
                call_id: None,
                text: truncate_chars(&changes, 4096),
                origin: None,
                shareable: None,
                complete: Some(false),
                coverage: Some("summary".into()),
                refs: None,
            }];
        }
    }

    if row_type == "event_msg" && matches!(p_type, "user_message" | "agent_message") {
        let is_user = p_type == "user_message";
        let text = p.get("message").and_then(|v| v.as_str()).unwrap_or("").to_string();
        return vec![IngestEvent {
            key: key.to_string(),
            part: "message".into(),
            order,
            suborder: None,
            kind: if is_user { "message.user" } else { "message.assistant" }.into(),
            role: Some(if is_user { "user" } else { "assistant" }.into()),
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
        }];
    }

    if row_type == "response_item" {
        if matches!(p_type, "function_call" | "custom_tool_call") {
            let name = p.get("name").and_then(|v| v.as_str()).unwrap_or("tool");
            let own = name.contains("sessora");
            let arg = p
                .get("arguments")
                .or_else(|| p.get("input"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            return vec![IngestEvent {
                key: key.to_string(),
                part: "call".into(),
                order,
                suborder: None,
                kind: "tool.call".into(),
                role: None,
                channel: None,
                ts,
                turn_id,
                call_id: p.get("call_id").and_then(|v| v.as_str()).map(str::to_string),
                text: truncate_chars(&format!("{name}\n{arg}"), 4096),
                origin: Some(if own { "sessora_delivery" } else { "native" }.into()),
                shareable: Some(!own),
                complete: Some(false),
                coverage: Some("summary".into()),
                refs: None,
            }];
        }
        if matches!(p_type, "function_call_output" | "custom_tool_call_output") {
            let text = text_blocks(p.get("output").unwrap_or(&Value::Null));
            let shareable = !text.contains("\"packet_id\"");
            return vec![IngestEvent {
                key: key.to_string(),
                part: "result".into(),
                order,
                suborder: None,
                kind: "tool.result".into(),
                role: None,
                channel: None,
                ts,
                turn_id,
                call_id: p.get("call_id").and_then(|v| v.as_str()).map(str::to_string),
                text: truncate_chars(&text, 4096),
                origin: None,
                shareable: Some(shareable),
                complete: Some(false),
                coverage: Some("summary".into()),
                refs: None,
            }];
        }
    }
    Vec::new()
}

struct CodexCatalogEntry {
    id: String,
    rollout_path: String,
    cwd: Option<String>,
    title: Option<String>,
    name: Option<String>,
    created_at: Option<Value>,
    updated_at: Option<Value>,
    archived: bool,
}

struct ChainSegment {
    path: String,
    limit: u64,
    segment: String,
    meta: Value,
    compressed: bool,
    archive: Option<Value>,
}

fn compressed_rollout(path: &str) -> bool {
    path.ends_with(".jsonl.zst")
}

fn rollout_file(name: &str) -> bool {
    name.ends_with(".jsonl") || compressed_rollout(name)
}

fn codex_tail(root: &str, path: &str) -> Result<String> {
    if path.ends_with(".jsonl")
        && matches!(fs::symlink_metadata(path), Err(e) if e.kind() == ErrorKind::NotFound)
    {
        let packed = format!("{path}.zst");
        if Path::new(&packed).exists() {
            return real_within(root, &packed);
        }
    }
    real_within(root, path)
}

fn codex_header(path: &str) -> Result<Value> {
    if compressed_rollout(path) {
        compressed_first_line(path)
    } else {
        first_line(path)
    }
}

fn same_rollout(path: &str, part: &Value) -> bool {
    fs::metadata(path).is_ok_and(|meta| {
        part.get("size").and_then(Value::as_u64) == Some(meta.len())
            && mtime_matches(&meta, part.get("mtime"))
    })
}

pub fn sync_codex(
    source: &Source,
    cursors: &HashMap<String, Value>,
    sink: &mut dyn Sink,
    stats: &mut Stats,
    full: bool,
) -> Result<()> {
    let sessions_dir = format!("{}/sessions", source.root_path);
    let archived_dir = format!("{}/archived_sessions", source.root_path);
    let mut discovered = files(&sessions_dir, 6, |n| n.starts_with("rollout-") && rollout_file(n));
    discovered.extend(files(&archived_dir, 6, rollout_file));
    let paths: HashSet<&str> = discovered.iter().map(String::as_str).collect();
    // A plain and compressed file with the same name are one segment.
    let all: Vec<&String> = discovered
        .iter()
        .filter(|path| {
            !compressed_rollout(path)
                || !paths.contains(path.strip_suffix(".zst").unwrap_or(path))
        })
        .collect();
    stats.files = all.len();

    let mut by_identity: HashMap<String, String> = HashMap::new();
    let mut metas: HashMap<String, Value> = HashMap::new();
    for &file in &all {
        real_within(&source.root_path, file)?;
        let base = Path::new(file)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let tokens: Vec<String> = uuid_regex()
            .find_iter(&base)
            .map(|m| m.as_str().to_string())
            .collect();
        if let Some(last_tok) = tokens.last() {
            by_identity.insert(last_tok.clone(), file.clone());
            by_identity.insert(tokens.join("_"), file.clone());
        }
    }

    let mut catalog: Vec<CodexCatalogEntry> = Vec::new();
    let db_path = format!("{}/state_5.sqlite", source.root_path);
    if Path::new(&db_path).exists() && source.read_mode.as_deref() != Some("strict") {
        let db = read_only_database(source, &db_path)?;
        let mut pragma_stmt = db
            .prepare("PRAGMA table_info(threads)")
            .map_err(|e| sessora_core::error::SessoraError::new("DB_ERROR", e.to_string()))?;
        let mut cols = HashSet::new();
        let mut rows = pragma_stmt
            .query([])
            .map_err(|e| sessora_core::error::SessoraError::new("DB_ERROR", e.to_string()))?;
        while let Some(row) = rows
            .next()
            .map_err(|e| sessora_core::error::SessoraError::new("DB_ERROR", e.to_string()))?
        {
            if let Ok(name) = row.get::<_, String>(1) {
                cols.insert(name);
            }
        }
        demand!(
            cols.contains("id") && cols.contains("rollout_path"),
            "SCHEMA_UNSUPPORTED",
            "Codex threads schema is unsupported"
        );
        let wanted = ["id", "rollout_path", "cwd", "title", "name", "created_at", "updated_at", "archived"];
        let selected: Vec<&str> = wanted.iter().copied().filter(|c| cols.contains(*c)).collect();
        let sql = format!("SELECT {} FROM threads", selected.join(","));
        let mut stmt = db
            .prepare(&sql)
            .map_err(|e| sessora_core::error::SessoraError::new("DB_ERROR", e.to_string()))?;
        let mut qrows = stmt
            .query([])
            .map_err(|e| sessora_core::error::SessoraError::new("DB_ERROR", e.to_string()))?;
        while let Some(r) = qrows
            .next()
            .map_err(|e| sessora_core::error::SessoraError::new("DB_ERROR", e.to_string()))?
        {
            let mut map = HashMap::<String, Value>::new();
            for (i, col) in selected.iter().enumerate() {
                let v = r
                    .get_ref(i)
                    .map_err(|e| sessora_core::error::SessoraError::new("DB_ERROR", e.to_string()))?;
                let jv = match v {
                    rusqlite::types::ValueRef::Null => Value::Null,
                    rusqlite::types::ValueRef::Integer(n) => Value::Number(n.into()),
                    rusqlite::types::ValueRef::Real(f) => serde_json::Number::from_f64(f)
                        .map(Value::Number)
                        .unwrap_or(Value::Null),
                    rusqlite::types::ValueRef::Text(b) => {
                        Value::String(String::from_utf8_lossy(b).into_owned())
                    }
                    rusqlite::types::ValueRef::Blob(_) => Value::Null,
                };
                map.insert((*col).to_string(), jv);
            }
            let entry_id = map.get("id").and_then(|v| v.as_str()).unwrap_or_default().to_string();
            let rollout_path = map
                .get("rollout_path")
                .and_then(|v| v.as_str())
                .unwrap_or_default()
                .to_string();
            if entry_id.is_empty() || rollout_path.is_empty() {
                continue;
            }
            catalog.push(CodexCatalogEntry {
                id: entry_id,
                rollout_path,
                cwd: map.get("cwd").and_then(|v| v.as_str()).map(str::to_string),
                title: map.get("title").and_then(|v| v.as_str()).map(str::to_string),
                name: map.get("name").and_then(|v| v.as_str()).map(str::to_string),
                created_at: map.get("created_at").cloned(),
                updated_at: map.get("updated_at").cloned(),
                archived: map.get("archived").and_then(|v| v.as_i64()).unwrap_or(0) != 0
                    || map.get("archived").and_then(|v| v.as_bool()) == Some(true),
            });
        }
    } else {
        let mut groups: HashMap<String, Vec<String>> = HashMap::new();
        let mut parents: HashSet<String> = HashSet::new();
        for &file in &all {
            let h = match codex_header(file) {
                Ok(h) => h,
                Err(error) => {
                    stats.errors.push(format!("{file}: {}", error.message));
                    continue;
                }
            };
            let m = h.get("payload").cloned().unwrap_or(Value::Null);
            metas.insert(file.clone(), h);
            let Some(native) = m
                .get("session_id")
                .or_else(|| m.get("id"))
                .and_then(|v| v.as_str())
                .map(str::to_string)
            else {
                continue;
            };
            groups.entry(native).or_default().push(file.clone());
            if let Some(parent_tid) = m
                .get("history_base")
                .and_then(|hb| hb.get("thread_id"))
                .and_then(|v| v.as_str())
            {
                let suffix = parent_tid.rsplit('_').next().unwrap_or(parent_tid);
                if let Some(target) = by_identity.get(parent_tid).or_else(|| by_identity.get(suffix)) {
                    parents.insert(target.clone());
                }
            }
        }
        for (native, paths) in groups {
            let tails: Vec<String> = paths
                .into_iter()
                .filter(|p| !parents.contains(p))
                .collect();
            if tails.len() != 1 {
                stats.errors.push(format!(
                    "{native}: ambiguous Codex history tail; enable business_readonly catalog access"
                ));
                continue;
            }
            catalog.push(CodexCatalogEntry {
                id: native,
                rollout_path: tails[0].clone(),
                cwd: None,
                title: None,
                name: None,
                created_at: None,
                updated_at: None,
                archived: false,
            });
        }
    }

    let catalog_ids: Vec<String> = catalog.iter().map(|e| e.id.clone()).collect();
    for entry in catalog {
        let run = id("ingest");
        let step: Result<()> = (|| {
            let tail = codex_tail(&source.root_path, &entry.rollout_path)?;
            let stream = format!("session:{}", entry.id);
            let previous = cursors.get(&stream);
            let mut chain: Vec<ChainSegment> = Vec::new();
            let mut visited: HashSet<String> = HashSet::new();
            let mut cur_path = tail.clone();
            let mut bound = if compressed_rollout(&tail) {
                u64::MAX
            } else {
                fs::metadata(&tail)
                    .map_err(|e| sessora_core::error::SessoraError::new("IO", e.to_string()))?
                    .len()
            };

            loop {
                demand!(
                    !visited.contains(&cur_path) && visited.len() < 64,
                    "CHAIN_CORRUPT",
                    "Codex history chain is cyclic or too deep"
                );
                visited.insert(cur_path.clone());
                let compressed = compressed_rollout(&cur_path);
                let part = previous.and_then(|p| p.get("parts")).and_then(|p| p.get(&cur_path));
                let archive = part.filter(|p| {
                    compressed
                        && p.get("header").is_some()
                        && same_rollout(&cur_path, p)
                        && can_append(&cur_path, Some(p)).unwrap_or(false)
                });
                let cached = archive.and_then(|p| p.get("header")).or_else(|| metas.get(&cur_path));
                let h = if let Some(cached) = cached {
                    cached.clone()
                } else {
                    codex_header(&cur_path)?
                };
                demand!(
                    h.get("type").and_then(|v| v.as_str()) == Some("session_meta"),
                    "SCHEMA_UNSUPPORTED",
                    "Expected Codex session_meta header"
                );
                let m = h.get("payload").cloned().unwrap_or_else(|| json!({}));
                let name = cur_path.strip_suffix(".zst").filter(|_| compressed).unwrap_or(&cur_path);
                let base = Path::new(name)
                    .file_name()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let segment = uuid_regex()
                    .find_iter(&base)
                    .last()
                    .map(|mt| mt.as_str().to_string())
                    .unwrap_or(base);
                let parent_opt = m.get("history_base").filter(|v| !v.is_null()).cloned();
                chain.insert(
                    0,
                    ChainSegment {
                        path: cur_path.clone(),
                        limit: bound,
                        segment,
                        meta: m,
                        compressed,
                        archive: archive.cloned(),
                    },
                );
                let Some(parent) = parent_opt else {
                    break;
                };
                let tid = parent.get("thread_id").and_then(|v| v.as_str()).unwrap_or("");
                let suffix = tid.rsplit('_').next().unwrap_or(tid);
                let parent_path = by_identity
                    .get(tid)
                    .or_else(|| by_identity.get(suffix))
                    .cloned()
                    .ok_or_else(|| {
                        sessora_core::error::SessoraError::new(
                            "CHAIN_INCOMPLETE",
                            "Codex parent history segment is missing",
                        )
                    })?;
                cur_path = real_within(&source.root_path, &parent_path)?;
                let end_byte = parent.get("end_byte_offset").and_then(|v| v.as_u64());
                let Some(b) = end_byte else {
                    return Err(sessora_core::error::SessoraError::new(
                        "CHAIN_INCOMPLETE",
                        "Codex parent segment is truncated",
                    ));
                };
                if !compressed_rollout(&cur_path) {
                    let file_len = fs::metadata(&cur_path)
                        .map_err(|e| sessora_core::error::SessoraError::new("IO", e.to_string()))?
                        .len();
                    demand!(b <= file_len, "CHAIN_INCOMPLETE", "Codex parent segment is truncated");
                }
                bound = b;
            }

            let header = &chain.last().unwrap().meta;
            let internal = header
                .get("source")
                .and_then(|s| s.get("subagent"))
                .and_then(|sa| sa.get("other"))
                .and_then(|o| o.as_str())
                == Some("guardian");

            let ident_vec: Vec<Value> = chain
                .iter()
                .map(|c| {
                    if c.path == tail {
                        json!([c.path, c.segment, "tail"])
                    } else {
                        json!([c.path, c.segment, c.limit])
                    }
                })
                .collect();
            let identity = sha256_hex(serde_json::to_string(&ident_vec).unwrap_or_default().as_bytes());
            let visibility = if internal { "internal" } else { "user" };

            let append = !full
                && previous.and_then(|p| p.get("projection")).and_then(|v| v.as_i64()) == Some(CODEX_PROJECTION)
                && previous
                    .and_then(|p| p.get("visibility"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("user")
                    == visibility
                && previous.and_then(|p| p.get("identity")).and_then(|v| v.as_str()) == Some(&identity)
                && chain.iter().all(|c| {
                    if c.compressed {
                        return c.archive.is_some();
                    }
                    let part_cur = previous.and_then(|p| p.get("parts")).and_then(|pt| pt.get(&c.path));
                    can_append(&c.path, part_cur).unwrap_or(false)
                });

            let unchanged = append
                && chain.iter().all(|c| {
                    c.compressed || previous
                        .and_then(|p| p.get("parts"))
                        .and_then(|pt| pt.get(&c.path))
                        .is_some_and(|old| same_rollout(&c.path, old))
                });

            let metadata_hash = stable_id(&json!([entry.title, entry.name, entry.cwd, entry.archived]));
            if unchanged
                && previous.and_then(|p| p.get("metadata_hash")).and_then(|v| v.as_str())
                    == Some(&metadata_hash)
            {
                stats.skipped += 1;
                return Ok(());
            }

            if let Some(cli_ver) = header.get("cli_version").and_then(|v| v.as_str()) {
                demand!(
                    supported_version(cli_ver),
                    "SCHEMA_UNSUPPORTED",
                    format!(
                        "Unverified Codex version {}; previous history preserved; update Sessora to resume syncing",
                        truncate_chars(cli_ver, 64)
                    )
                );
            }

            let tail_meta = fs::metadata(&tail)
                .map_err(|e| sessora_core::error::SessoraError::new("IO", e.to_string()))?;
            let updated_str = iso(entry.updated_at.as_ref())
                .or_else(|| crate::io::millis_to_iso(mtime_ms(&tail_meta) as i64));
            let created_str = iso(entry.created_at.as_ref().or_else(|| header.get("timestamp")));
            let title = entry.name.clone().or_else(|| entry.title.clone());
            let cwd = entry
                .cwd
                .clone()
                .or_else(|| header.get("cwd").and_then(|v| v.as_str()).map(str::to_string));

            sink.call(
                "ingest.begin",
                json!({
                    "run": run,
                    "replace": !append,
                    "session": {
                        "id": meta_id(source, &entry.id),
                        "source_id": source.id,
                        "native_id": entry.id,
                        "title": title,
                        "cwd": cwd,
                        "source_ref": tail,
                        "created_at": created_str,
                        "updated_at": updated_str,
                        "source_state": if entry.archived { "archived" } else { "present" },
                    }
                }),
            )?;

            let mut parts_map = serde_json::Map::new();
            {
                let mut writer = SessionWriter::new(sink, run.clone(), stats);
                for segment in &chain {
                    if let Some(archive) = segment.archive.as_ref().filter(|_| append) {
                        parts_map.insert(segment.path.clone(), archive.clone());
                        continue;
                    }
                    let start = if append {
                        previous
                            .and_then(|p| p.get("parts"))
                            .and_then(|pt| pt.get(&segment.path))
                            .and_then(|part| part.get("offset"))
                            .and_then(|v| v.as_u64())
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    let mut offset = start;
                    let record_line = |row: Value, end| {
                        writer.stats.bytes_read += (end - offset) as usize;
                        offset = end;
                        let ord = row
                            .get("ordinal")
                            .and_then(|v| v.as_i64())
                            .unwrap_or(offset as i64);
                        let ev_key = format!("{}:{ord}", segment.segment);
                        for mut ev in codex_events(&row, &ev_key, ord) {
                            if internal {
                                ev.shareable = Some(false);
                                let mut refs_obj = ev
                                    .refs
                                    .as_ref()
                                    .and_then(|v| v.as_object())
                                    .cloned()
                                    .unwrap_or_default();
                                refs_obj.insert("internal".into(), Value::String("guardian".into()));
                                ev.refs = Some(Value::Object(refs_obj));
                            }
                            writer.push(ev)?;
                        }
                        Ok(())
                    };
                    let sig = if segment.compressed {
                        let file_size = fs::metadata(&segment.path)
                            .map_err(|e| sessora_core::error::SessoraError::new("IO", e.to_string()))?
                            .len();
                        let mut checkpoint = signature(&segment.path, file_size)?;
                        checkpoint["offset"] = json!(file_size);
                        compressed_json_lines(&segment.path, segment.limit, record_line)?;
                        demand!(
                            checkpoint["size"] == checkpoint["offset"]
                                && same_rollout(&segment.path, &checkpoint)
                                && can_append(&segment.path, Some(&checkpoint))?,
                            "SOURCE_CHANGED",
                            "Compressed Codex log changed while reading"
                        );
                        let m = &segment.meta;
                        checkpoint["header"] = json!({ "type": "session_meta", "payload": {
                            "cli_version": m["cli_version"], "cwd": m["cwd"],
                            "timestamp": m["timestamp"], "history_base": m["history_base"],
                            "source": { "subagent": { "other": m["source"]["subagent"]["other"] } }
                        }});
                        checkpoint
                    } else {
                        json_lines(&segment.path, start, segment.limit, record_line)?;
                        let mut sig = signature(&segment.path, offset)?;
                        sig["offset"] = json!(offset);
                        sig
                    };
                    parts_map.insert(segment.path.clone(), sig);
                }
                writer.finish(
                    source,
                    &stream,
                    json!({
                        "identity": identity,
                        "parts": Value::Object(parts_map),
                        "metadata_hash": metadata_hash,
                        "projection": CODEX_PROJECTION,
                        "visibility": visibility,
                    }),
                )?;
            }
            Ok(())
        })();

        if let Err(err) = step {
            let _ = sink.call("ingest.abort", json!({ "run": run }));
            stats.errors.push(format!("{}: {}", entry.id, err.message));
        }
    }

    if stats.errors.is_empty() {
        sink.call(
            "source.reconcile",
            json!({ "source_id": source.id, "native_ids": catalog_ids }),
        )?;
    }
    Ok(())
}
