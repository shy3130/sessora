use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::atomic::Ordering;

use rusqlite::params;
use rusqlite::types::Value as SqlValue;
use serde_json::{json, Map, Value};

use sessora_core::demand;
use sessora_core::error::{Result, SessoraError};
use sessora_core::project_groups::{handoff_prompt, project_groups, GroupRow, ProjectRow};
use sessora_core::types::Scope;
use sessora_core::util::{canonical_fallback, clamp_chars, id, now_iso, redact};

use crate::helpers::{decode_cursor, encode_cursor, escape_like, i64_field, limit_clamped, sql_err, str_field};
use crate::{file_size_or_zero, ingest, projects, sharing, Store, VISIBLE_NATIVE};

pub fn native_allowed(store: &Store, uid: &str, scope: &Scope) -> Result<Value> {
    let native = store
        .query_one("SELECT * FROM native_sessions WHERE id=?", [uid])?
        .ok_or_else(|| SessoraError::new("NOT_FOUND", "Native session not found"))?;
    if scope.is_admin() || scope.is_all() {
        return Ok(native);
    }
    let excluded = i64_field(&native, "share_excluded").unwrap_or(0) != 0;
    let member = if let Some(pid) = scope.project_id.as_deref() {
        store
            .query_one(
                "SELECT 1 FROM project_memberships WHERE native_session_id=? AND project_id=?",
                params![uid, pid],
            )?
            .is_some()
    } else {
        false
    };
    demand!(
        scope.project_id.is_some() && !excluded && member,
        "FORBIDDEN",
        "Native session is outside this project"
    );
    Ok(native)
}

pub fn native_groups(store: &Store, scope: &Scope) -> Result<Vec<sessora_core::project_groups::GroupEntry>> {
    store.admin(scope)?;
    let rows_val = store.query_all(
        &format!(
            "SELECT n.cwd,s.harness,count(*) AS count,max(n.updated_at) AS updated_at
             FROM native_sessions n JOIN sources s ON s.id=n.source_id WHERE {} GROUP BY n.cwd,s.harness",
            VISIBLE_NATIVE
        ),
        [],
    )?;
    let rows: Vec<GroupRow> = rows_val
        .into_iter()
        .map(|r| GroupRow {
            cwd: str_field(&r, "cwd").map(str::to_string),
            harness: str_field(&r, "harness").unwrap_or_default().to_string(),
            count: i64_field(&r, "count").unwrap_or(0),
            updated_at: str_field(&r, "updated_at").map(str::to_string),
        })
        .collect();
    let proj_val = store.query_all("SELECT id,name,allowed_roots_json FROM projects", [])?;
    let projects: Vec<ProjectRow> = proj_val
        .into_iter()
        .map(|r| ProjectRow {
            id: str_field(&r, "id").unwrap_or_default().to_string(),
            name: str_field(&r, "name").unwrap_or_default().to_string(),
            allowed_roots_json: str_field(&r, "allowed_roots_json").unwrap_or("[]").to_string(),
        })
        .collect();
    Ok(project_groups(&rows, &projects))
}

pub fn directory_filter(
    store: &Store,
    key: &str,
    args: &mut Vec<SqlValue>,
    scope: &Scope,
) -> Result<(String, Option<String>)> {
    let groups = native_groups(store, scope)?;
    let group = groups
        .into_iter()
        .find(|g| g.key == key)
        .ok_or_else(|| SessoraError::new("NOT_FOUND", "Project group changed; refresh the project list"))?;
    let paths: Vec<&str> = group.directories.iter().filter_map(|d| d.as_deref()).collect();
    let mut terms = Vec::new();
    if !paths.is_empty() {
        terms.push("n.cwd IN (SELECT value FROM json_each(?))");
        args.push(SqlValue::Text(serde_json::to_string(&paths).unwrap_or_else(|_| "[]".into())));
    }
    if group.directories.iter().any(|d| d.is_none()) {
        terms.push("(n.cwd IS NULL OR n.cwd='')");
    }
    Ok((format!("({})", terms.join(" OR ")), group.project_id))
}

pub fn native_list(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    let mut args: Vec<SqlValue> = Vec::new();
    let mut clauses: Vec<String> = vec![VISIBLE_NATIVE.to_string()];
    let project = str_field(p, "project_id").or(scope.project_id.as_deref());
    if let Some(pid) = project {
        demand!(
            scope.is_admin() || scope.is_all() || scope.project_id.is_none() || scope.project_id.as_deref() == Some(pid),
            "FORBIDDEN",
            "Project is outside this installation scope"
        );
        demand!(
            store.query_one("SELECT 1 FROM projects WHERE id=?", [pid])?.is_some(),
            "NOT_FOUND",
            "Project not found"
        );
        clauses.push("m.project_id=?".into());
        args.push(SqlValue::Text(pid.to_string()));
    }
    if p.get("include_excluded").and_then(|v| v.as_bool()) == Some(false) || (!scope.is_admin() && !scope.is_all()) {
        clauses.push("n.share_excluded=0".into());
    }
    if let Some(dg) = str_field(p, "directory_group") {
        let (clause, _) = directory_filter(store, dg, &mut args, scope)?;
        clauses.push(clause);
    }
    if let Some(h) = str_field(p, "harness") {
        clauses.push("s.harness=?".into());
        args.push(SqlValue::Text(h.to_string()));
    }
    if let Some(sid) = str_field(p, "source_id") {
        clauses.push("n.source_id=?".into());
        args.push(SqlValue::Text(sid.to_string()));
    }
    if let Some(q_raw) = str_field(p, "q") {
        clauses.push("(n.title LIKE ? ESCAPE '\\' OR n.native_id LIKE ? ESCAPE '\\')".into());
        let pat = format!("%{}%", escape_like(q_raw));
        args.push(SqlValue::Text(pat.clone()));
        args.push(SqlValue::Text(pat));
    }
    if !scope.is_admin() && !scope.is_all() {
        demand!(scope.project_id.is_some(), "FORBIDDEN", "An installation scope is required");
    }
    if let Some(cursor_str) = str_field(p, "cursor") {
        let cursor = decode_cursor(cursor_str, "Invalid pagination cursor")?;
        clauses.push("(coalesce(n.updated_at,'') < ? OR (coalesce(n.updated_at,'')=? AND n.id>?))".into());
        let time_val = str_field(&cursor, "time").unwrap_or("").to_string();
        let id_val = str_field(&cursor, "id").unwrap_or("").to_string();
        args.push(SqlValue::Text(time_val.clone()));
        args.push(SqlValue::Text(time_val));
        args.push(SqlValue::Text(id_val));
    }
    let page = limit_clamped(p.get("limit"), 20, 100);
    let join_proj = if project.is_some() {
        "JOIN project_memberships m ON m.native_session_id=n.id"
    } else {
        ""
    };
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", clauses.join(" AND "))
    };
    args.push(SqlValue::Integer((page + 1) as i64));
    let sql = format!(
        "SELECT n.*,s.harness FROM native_sessions n JOIN sources s ON s.id=n.source_id {join_proj} {where_sql} ORDER BY coalesce(n.updated_at,'') DESC,n.id LIMIT ?"
    );
    let mut rows = store.query_all(&sql, rusqlite::params_from_iter(args.iter()))?;
    let more = rows.len() > page;
    if more {
        rows.pop();
    }
    let next_cursor = if more {
        rows.last().map(|last| {
            Value::String(encode_cursor(&json!({
                "time": str_field(last, "updated_at").unwrap_or(""),
                "id": str_field(last, "id").unwrap_or(""),
            })))
        })
    } else {
        None
    };
    Ok(json!({
        "sessions": rows,
        "next_cursor": next_cursor.unwrap_or(Value::Null),
    }))
}

pub fn read(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    let uid = str_field(p, "uid").ok_or_else(|| SessoraError::new("INVALID_PARAMS", "uid is required"))?;
    let native = native_allowed(store, uid, scope)?;
    let version = i64_field(&native, "projection_version").unwrap_or(0);
    let excluded = i64_field(&native, "share_excluded").unwrap_or(0) != 0;
    let messages_only = p.get("messages_only").and_then(|v| v.as_bool()) == Some(true);
    let metadata_window = p.get("metadata_window").and_then(|v| v.as_bool()) == Some(true);
    let event_id = str_field(p, "event_id");

    let mut args: Vec<SqlValue> = vec![SqlValue::Text(uid.to_string())];
    let mut filters: Vec<String> = vec!["e.native_session_id=? AND e.is_active=1 AND e.shareable=1".into()];
    let mut table = "native_events e";
    if messages_only && event_id.is_none() {
        filters.push("e.kind IN ('message.user','message.assistant')".into());
        table = "native_events e INDEXED BY native_messages_order";
    }
    if let Some(eid) = event_id {
        filters.push("e.event_id=?".into());
        args.push(SqlValue::Text(eid.to_string()));
    }

    let mut cursor_key_obj = Map::new();
    cursor_key_obj.insert("uid".into(), Value::String(uid.to_string()));
    cursor_key_obj.insert("share_excluded".into(), Value::Bool(excluded));
    cursor_key_obj.insert("sort".into(), Value::String("native".into()));
    if messages_only {
        cursor_key_obj.insert("messages_only".into(), Value::Bool(true));
    }
    let cursor_key = serde_json::to_string(&Value::Object(cursor_key_obj)).unwrap_or_default();

    if let Some(cursor_str) = str_field(p, "cursor") {
        let cursor = decode_cursor(cursor_str, "Invalid pagination cursor")?;
        let c_key = str_field(&cursor, "key").unwrap_or("");
        let c_ver = i64_field(&cursor, "version").unwrap_or(-1);
        let c_id = str_field(&cursor, "id").unwrap_or("");
        let c_maj = i64_field(&cursor, "major").unwrap_or(0);
        let c_min = i64_field(&cursor, "minor").unwrap_or(0);

        let anchor_retained = if metadata_window && c_key == cursor_key {
            let mut check_args = args.clone();
            check_args.push(SqlValue::Text(c_id.to_string()));
            check_args.push(SqlValue::Integer(c_maj));
            check_args.push(SqlValue::Integer(c_min));
            let check_sql = format!(
                "SELECT 1 present FROM {table} WHERE {} AND e.event_id=? AND e.native_order_major=? AND e.native_order_minor=? LIMIT 1",
                filters.join(" AND ")
            );
            store
                .query_one(&check_sql, rusqlite::params_from_iter(check_args.iter()))?
                .is_some()
        } else {
            false
        };
        demand!(
            (c_ver == version || anchor_retained) && c_key == cursor_key,
            "CURSOR_STALE",
            "History changed; restart pagination"
        );
        filters.push("(e.native_order_major,e.native_order_minor,e.event_id) < (?,?,?)".into());
        args.push(SqlValue::Integer(c_maj));
        args.push(SqlValue::Integer(c_min));
        args.push(SqlValue::Text(c_id.to_string()));
    }

    let page = if event_id.is_some() { 1 } else { limit_clamped(p.get("limit"), 20, 100) };
    let budget = limit_clamped(p.get("max_chars"), 20_000, 100_000);
    let offset = i64_field(p, "offset").unwrap_or(0).max(0) as usize;
    let span = if event_id.is_some() { budget } else { budget.min(4096) };

    let mut q_args = vec![
        SqlValue::Integer((offset + 1) as i64),
        SqlValue::Integer(span as i64),
    ];
    q_args.extend(args);
    q_args.push(SqlValue::Integer((page + 1) as i64));

    let sql = format!(
        "SELECT e.*,substr(o.body,?,?) AS text,o.char_length AS body_length FROM {table} LEFT JOIN content_objects o ON o.id=e.body_ref WHERE {} ORDER BY e.native_order_major DESC,e.native_order_minor DESC,e.event_id DESC LIMIT ?",
        filters.join(" AND ")
    );
    let mut rows = store.query_all(&sql, rusqlite::params_from_iter(q_args.iter()))?;
    let more = rows.len() > page;
    if more {
        rows.pop();
    }

    let mut used = 0usize;
    let mut events = Vec::new();
    for row in &rows {
        if used >= budget && !metadata_window {
            break;
        }
        let raw_text = str_field(row, "text").unwrap_or("");
        let sliced = clamp_chars(raw_text, budget.saturating_sub(used));
        let consumed = sliced.chars().count();
        let text = redact(&sliced);
        used += consumed;
        let body_length = i64_field(row, "body_length").unwrap_or(0).max(0) as usize;
        let next_offset = if offset + consumed < body_length {
            Value::Number(((offset + consumed) as i64).into())
        } else {
            Value::Null
        };

        let mut safe = row.as_object().cloned().unwrap_or_default();
        safe.remove("normalized_hash");
        safe.insert("text".into(), Value::String(text));
        safe.insert("next_offset".into(), next_offset);
        events.push(Value::Object(safe));
    }

    let truncated = more
        || events.len() < rows.len()
        || events.iter().any(|e| !e["next_offset"].is_null());
    let next_cursor = if more || events.len() < rows.len() {
        events.last().map(|last| {
            Value::String(encode_cursor(&json!({
                "version": version,
                "key": cursor_key,
                "major": last["native_order_major"],
                "minor": last["native_order_minor"],
                "id": last["event_id"],
            })))
        })
    } else {
        None
    };

    Ok(json!({
        "uid": uid,
        "share_excluded": excluded,
        "version": version,
        "events": events,
        "truncated": truncated,
        "next_cursor": next_cursor.unwrap_or(Value::Null),
    }))
}

pub fn handoff(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    store.admin(scope)?;
    store.snapshot(|| {
        let uid = str_field(p, "uid").unwrap_or_default();
        let source = native_allowed(store, uid, scope)?;
        let project_id = projects::owner(store, str_field(&source, "cwd"))?
            .ok_or_else(|| SessoraError::new("PROJECT_UNKNOWN", "请先为这段会话的目录连接项目，再复制资料。"))?;
        let project = store
            .query_one("SELECT id,name FROM projects WHERE id=?", [&project_id])?
            .ok_or_else(|| SessoraError::new("NOT_FOUND", "Project not found"))?;
        let mut rows = store.query_all(
            "SELECT e.event_id,e.event_revision,e.kind,e.source_ts,o.char_length AS body_length,substr(o.body,1,768) AS text
             FROM native_events e INDEXED BY native_messages_order LEFT JOIN content_objects o ON o.id=e.body_ref
             WHERE e.native_session_id=? AND e.is_active=1 AND e.shareable=1 AND e.kind IN ('message.user','message.assistant')
             ORDER BY e.native_order_major DESC,e.native_order_minor DESC,e.event_id DESC LIMIT 9",
            [uid],
        )?;
        let has_more = rows.len() > 8;
        if has_more {
            rows.truncate(8);
        }
        rows.reverse();
        let events: Vec<Value> = rows
            .into_iter()
            .map(|r| {
                let len = i64_field(&r, "body_length").unwrap_or(0);
                json!({
                    "event_id": r["event_id"],
                    "event_revision": r["event_revision"],
                    "kind": r["kind"],
                    "source_ts": r["source_ts"],
                    "text": redact(str_field(&r, "text").unwrap_or("")),
                    "truncated": len > 768,
                })
            })
            .collect();
        let harness = store
            .query_one(
                "SELECT harness FROM sources WHERE id=?",
                [str_field(&source, "source_id").unwrap_or_default()],
            )?
            .and_then(|r| str_field(&r, "harness").map(str::to_string))
            .unwrap_or_default();
        let truncated = has_more || events.iter().any(|e| e["truncated"].as_bool() == Some(true));
        let title = clamp_chars(str_field(&source, "title").unwrap_or("未命名会话"), 256);
        let snapshot = json!({
            "project": project,
            "source": {
                "uid": source["id"],
                "harness": harness,
                "title": title,
                "version": source["projection_version"],
                "cwd": source["cwd"],
            },
            "events": events,
            "truncated": truncated,
            "coverage": "recent_message_excerpts",
        });
        let prompt = handoff_prompt(&snapshot)?;
        let mut out = snapshot.as_object().cloned().unwrap_or_default();
        out.insert("prompt".into(), Value::String(prompt));
        Ok(Value::Object(out))
    })
}

pub fn search(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    let q_raw = str_field(p, "q").unwrap_or("");
    let query = q_raw.trim();
    demand!(
        !query.is_empty() && q_raw.chars().count() <= 256,
        "INVALID_PARAMS",
        "Search query must contain 1–256 characters"
    );

    let mut args: Vec<SqlValue> = Vec::new();
    let mut filters: Vec<String> = vec!["e.is_active=1 AND e.shareable=1".into()];
    let uid_opt = str_field(p, "uid");
    if let Some(uid) = uid_opt {
        native_allowed(store, uid, scope)?;
        filters.push("e.native_session_id=?".into());
        args.push(SqlValue::Text(uid.to_string()));
    }

    let mut native_project = str_field(p, "project_id")
        .or(scope.project_id.as_deref())
        .map(str::to_string);
    let mut small_directory = false;
    if let Some(pid) = native_project.as_deref() {
        projects::resolve(store, &json!({ "project_id": pid }), scope)?;
        filters.push("EXISTS(SELECT 1 FROM project_memberships m WHERE m.native_session_id=e.native_session_id AND m.project_id=?)".into());
        args.push(SqlValue::Text(pid.to_string()));
    } else if uid_opt.is_none() {
        demand!(
            scope.is_admin() || scope.is_all(),
            "FORBIDDEN",
            "Use project_id or an authorized uid for this installation"
        );
    }

    if native_project.is_some() || !scope.is_admin() {
        filters.push("n.share_excluded=0".into());
    }

    if let Some(dg) = str_field(p, "directory_group") {
        let mut dir_args: Vec<SqlValue> = Vec::new();
        let (clause, dir_pid) = directory_filter(store, dg, &mut dir_args, scope)?;
        filters.push(clause.clone());
        args.extend(dir_args.clone());
        if native_project.is_none() {
            native_project = dir_pid;
        }
        if native_project.is_none() && uid_opt.is_none() {
            let sess_sql = format!("SELECT n.id FROM native_sessions n WHERE {clause} LIMIT 65");
            let sessions = store.query_all(&sess_sql, rusqlite::params_from_iter(dir_args.iter()))?;
            if sessions.len() <= 64 {
                let ids: Vec<String> = sessions
                    .iter()
                    .filter_map(|s| s["id"].as_str().map(str::to_string))
                    .collect();
                let ids_json = serde_json::to_string(&ids).unwrap_or_else(|_| "[]".into());
                let ev_count = store.query_all(
                    "SELECT 1 FROM native_events WHERE native_session_id IN (SELECT value FROM json_each(?)) AND is_active=1 AND shareable=1 LIMIT 65",
                    [&ids_json],
                )?;
                small_directory = ev_count.len() <= 64;
                if small_directory {
                    filters.push("n.id IN (SELECT value FROM json_each(?))".into());
                    args.push(SqlValue::Text(ids_json));
                }
            }
        }
    }

    if let Some(h) = str_field(p, "harness") {
        filters.push("n.source_id IN (SELECT id FROM sources WHERE harness=?)".into());
        args.push(SqlValue::Text(h.to_string()));
    }
    if let Some(sid) = str_field(p, "source_id") {
        filters.push("n.source_id=?".into());
        args.push(SqlValue::Text(sid.to_string()));
    }
    if let Some(after) = str_field(p, "after") {
        filters.push("e.source_ts>=?".into());
        args.push(SqlValue::Text(after.to_string()));
    }
    if let Some(before) = str_field(p, "before") {
        filters.push("e.source_ts<=?".into());
        args.push(SqlValue::Text(before.to_string()));
    }

    let size = limit_clamped(p.get("limit"), 20, 100);
    let short = query.chars().count() < 3;
    let table = "native_events e JOIN native_sessions n ON n.id=e.native_session_id";
    if short {
        demand!(uid_opt.is_some(), "QUERY_TOO_BROAD", "Short queries require a native session scope");
        let scan_sql = format!(
            "SELECT count(*) n,coalesce(sum(byte_length),0) bytes FROM (SELECT o.byte_length FROM {table} JOIN content_objects o ON o.id=e.body_ref WHERE {} LIMIT 1001)",
            filters.join(" AND ")
        );
        let scan = store
            .query_one(&scan_sql, rusqlite::params_from_iter(args.iter()))?
            .unwrap_or_else(|| json!({ "n": 0, "bytes": 0 }));
        let n_rows = i64_field(&scan, "n").unwrap_or(0);
        let bytes = i64_field(&scan, "bytes").unwrap_or(0);
        demand!(
            n_rows <= 1000 && bytes <= 8 * 1024 * 1024,
            "QUERY_TOO_BROAD",
            "Use at least 3 characters to search more than 1000 events or 8 MiB of text"
        );
    }

    let project_chunks = if let Some(pid) = native_project.as_deref() {
        store.query_all(
            "SELECT chunk_id FROM project_chunks WHERE project_id=? LIMIT 65",
            [pid],
        )?
    } else {
        Vec::new()
    };

    if native_project.is_some() && !short && project_chunks.is_empty() && !scope.is_admin() {
        return Ok(json!({ "hits": [], "coverage": "indexed", "limit": size, "truncated": false }));
    }

    let use_project_index = native_project.is_some()
        && !short
        && (str_field(p, "directory_group").is_none() || !scope.is_admin());
    if use_project_index && project_chunks.is_empty() {
        return Ok(json!({ "hits": [], "coverage": "indexed", "limit": size, "truncated": false }));
    }

    let small_project = use_project_index && uid_opt.is_none() && project_chunks.len() <= 64;
    let small_uid = if let Some(uid) = uid_opt {
        store
            .query_all(
                "SELECT 1 FROM native_events WHERE native_session_id=? AND is_active=1 LIMIT 65",
                [uid],
            )?
            .len()
            <= 64
    } else {
        false
    };
    let small_scope = small_project || small_directory || small_uid;

    let scoped_table = if small_project {
        "project_memberships pm INDEXED BY memberships_by_project CROSS JOIN native_events e INDEXED BY native_events_session_order ON e.native_session_id=pm.native_session_id CROSS JOIN native_sessions n ON n.id=e.native_session_id"
    } else if small_directory {
        "native_sessions n CROSS JOIN native_events e INDEXED BY native_events_session_order ON e.native_session_id=n.id"
    } else {
        table
    };
    let scoped_from = format!(
        "{scoped_table} CROSS JOIN content_chunks c ON c.content_ref=e.body_ref {}",
        if short {
            ""
        } else {
            "CROSS JOIN events_fts ON events_fts.rowid=c.id"
        }
    );
    let project_posting = use_project_index && !small_scope;
    let from = if short || small_scope {
        scoped_from
    } else {
        let posting_join = if project_posting {
            "CROSS JOIN project_chunks pc ON pc.chunk_id=events_fts.rowid AND pc.project_id=?"
        } else {
            ""
        };
        format!(
            "events_fts {posting_join} CROSS JOIN content_chunks c ON c.id=events_fts.rowid CROSS JOIN native_events e INDEXED BY native_events_content ON e.body_ref=c.content_ref CROSS JOIN native_sessions n ON n.id=e.native_session_id"
        )
    };

    let bounds = if project_posting {
        store.query_one(
            "SELECT min(chunk_id) lo,max(chunk_id) hi FROM project_chunks WHERE project_id=?",
            [native_project.as_deref().unwrap_or("")],
        )?
    } else {
        None
    };

    let term = if short {
        format!("%{}%", escape_like(query))
    } else {
        format!("\"{}\"", query.replace('"', "\"\""))
    };
    let match_clause = if short {
        "c.text LIKE ? ESCAPE '\\'"
    } else {
        "events_fts MATCH ?"
    };
    let prior_join = if short {
        ""
    } else {
        "CROSS JOIN events_fts previous ON previous.rowid=prior.id"
    };
    let prior_match = if short {
        "prior.text LIKE ? ESCAPE '\\'"
    } else {
        "previous.text MATCH ?"
    };
    let snippet_expr = if short {
        "substr(c.text,max(1,instr(lower(c.text),lower(?))-80),240)"
    } else {
        "snippet(events_fts,0,'\u{E000}','\u{E001}','…',64)"
    };

    let mut q_args: Vec<SqlValue> = Vec::new();
    if short {
        q_args.push(SqlValue::Text(query.to_string()));
    }
    if project_posting {
        q_args.push(SqlValue::Text(native_project.clone().unwrap_or_default()));
    }
    q_args.extend(args);
    if small_project {
        q_args.push(SqlValue::Text(native_project.clone().unwrap_or_default()));
    }
    if let Some(ref b) = bounds {
        if let (Some(lo), Some(hi)) = (i64_field(b, "lo"), i64_field(b, "hi")) {
            q_args.push(SqlValue::Integer(lo));
            q_args.push(SqlValue::Integer(hi));
        }
    }
    q_args.push(SqlValue::Text(term.clone()));
    q_args.push(SqlValue::Text(term));
    q_args.push(SqlValue::Integer(size as i64));

    let bounds_sql = if let Some(ref b) = bounds {
        if i64_field(b, "lo").is_some() && i64_field(b, "hi").is_some() {
            "AND events_fts.rowid>=? AND events_fts.rowid<=?"
        } else {
            ""
        }
    } else {
        ""
    };
    let small_proj_sql = if small_project { "AND pm.project_id=?" } else { "" };

    let sql = format!(
        "SELECT e.event_id,e.event_revision,e.source_ts,e.kind,e.body_ref,n.id AS uid,{snippet_expr} AS snippet FROM {from}
         WHERE {} {small_proj_sql} {bounds_sql} AND {match_clause} AND CASE WHEN c.chunk_no=0 THEN 1 ELSE NOT EXISTS
         (SELECT 1 FROM content_chunks prior INDEXED BY content_chunks_lookup {prior_join}
         WHERE prior.content_ref=c.content_ref AND prior.id<c.id AND {prior_match}) END LIMIT ?",
        filters.join(" AND ")
    );

    let rows = store.query_all(&sql, rusqlite::params_from_iter(q_args.iter()))?;
    let uids: Vec<String> = rows
        .iter()
        .filter_map(|r| str_field(r, "uid").map(str::to_string))
        .collect::<HashSet<_>>()
        .into_iter()
        .collect();
    let uids_json = serde_json::to_string(&uids).unwrap_or_else(|_| "[]".into());
    let meta_rows = store.query_all(
        "SELECT n.id,n.title,n.source_id,n.share_excluded,s.harness FROM native_sessions n JOIN sources s ON s.id=n.source_id
         WHERE n.id IN (SELECT value FROM json_each(?))",
        [&uids_json],
    )?;
    let mut meta_map: HashMap<String, Value> = HashMap::new();
    for m in meta_rows {
        if let Some(id_str) = str_field(&m, "id") {
            meta_map.insert(id_str.to_string(), m);
        }
    }

    let mut remaining = i64_field(p, "max_chars").unwrap_or(12000).clamp(512, 48000) as usize;
    let mut hits = Vec::new();
    for row in &rows {
        if remaining == 0 {
            break;
        }
        let raw = clamp_chars(str_field(row, "snippet").unwrap_or(""), remaining);
        remaining = remaining.saturating_sub(raw.chars().count());
        let uid = str_field(row, "uid").unwrap_or("");
        let meta = meta_map.get(uid);
        hits.push(json!({
            "uid": uid,
            "event_id": row["event_id"],
            "event_revision": row["event_revision"],
            "source_ts": row["source_ts"],
            "kind": row["kind"],
            "body_ref": row["body_ref"],
            "harness": meta.and_then(|m| m.get("harness")).cloned().unwrap_or(Value::Null),
            "source_id": meta.and_then(|m| m.get("source_id")).cloned().unwrap_or(Value::Null),
            "title": meta.and_then(|m| m.get("title")).cloned().unwrap_or(Value::Null),
            "share_excluded": meta.and_then(|m| i64_field(m, "share_excluded")).unwrap_or(0) != 0,
            "snippet": redact(&raw),
        }));
    }

    Ok(json!({
        "hits": hits,
        "coverage": if short { "scoped_linear_scan" } else { "indexed" },
        "limit": size,
        "truncated": hits.len() < rows.len(),
    }))
}

pub fn metrics(store: &Store, scope: &Scope) -> Result<Value> {
    store.admin(scope)?;
    let sessions = store
        .query_one("SELECT count(*) total, coalesce(sum(share_excluded),0) excluded FROM native_sessions", [])?
        .unwrap_or_else(|| json!({}));
    let active_events = store
        .query_one("SELECT count(*) n FROM native_events WHERE is_active=1", [])?
        .and_then(|r| i64_field(&r, "n"))
        .unwrap_or(0);
    let objects = store
        .query_one("SELECT count(*) n, coalesce(sum(byte_length),0) bytes FROM content_objects", [])?
        .unwrap_or_else(|| json!({}));
    let chunks = store
        .query_one("SELECT count(*) n, coalesce(sum(length(text)),0) chars FROM content_chunks", [])?
        .unwrap_or_else(|| json!({}));
    let fts_bytes = store
        .query_one("SELECT coalesce(sum(length(block)),0) bytes FROM events_fts_data", [])?
        .and_then(|r| i64_field(&r, "bytes"))
        .unwrap_or(0);
    let message_events = store
        .query_one("SELECT count(*) n, coalesce(sum(o.byte_length),0) bytes FROM native_events e LEFT JOIN content_objects o ON o.id=e.body_ref WHERE e.is_active=1 AND e.kind LIKE 'message.%'", [])?
        .unwrap_or_else(|| json!({}));

    let page_count: i64 = store.conn.query_row("PRAGMA page_count", [], |r| r.get(0)).unwrap_or(0);
    let free_pages: i64 = store.conn.query_row("PRAGMA freelist_count", [], |r| r.get(0)).unwrap_or(0);
    let page_size: i64 = store.conn.query_row("PRAGMA page_size", [], |r| r.get(0)).unwrap_or(4096);

    let (db_bytes, wal_bytes) = if store.path != ":memory:" {
        (
            file_size_or_zero(&store.path) as i64,
            file_size_or_zero(&format!("{}-wal", store.path)) as i64,
        )
    } else {
        (page_count * page_size, 0)
    };

    let total_bytes = i64_field(&objects, "bytes").unwrap_or(0);
    let msg_bytes = i64_field(&message_events, "bytes").unwrap_or(0);

    Ok(json!({
        "native_sessions": i64_field(&sessions, "total").unwrap_or(0),
        "excluded_sessions": i64_field(&sessions, "excluded").unwrap_or(0),
        "active_events": active_events,
        "content_objects": i64_field(&objects, "n").unwrap_or(0),
        "content_bytes": total_bytes,
        "message_events": i64_field(&message_events, "n").unwrap_or(0),
        "message_bytes": msg_bytes,
        "tool_bytes": (total_bytes - msg_bytes).max(0),
        "fts_chunks": i64_field(&chunks, "n").unwrap_or(0),
        "fts_chars": i64_field(&chunks, "chars").unwrap_or(0),
        "fts_bytes": fts_bytes,
        "page_count": page_count,
        "free_pages": free_pages,
        "page_size": page_size,
        "db_bytes": db_bytes,
        "wal_bytes": wal_bytes,
    }))
}

pub fn cleanup(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    store.admin(scope)?;
    demand!(
        store.query_one("SELECT 1 FROM ingest_sessions LIMIT 1", [])?.is_none(),
        "INGEST_BUSY",
        "Wait until ingestion is idle before cleaning content"
    );
    let compact = p.get("compact").and_then(|v| v.as_bool()) == Some(true);
    let orphans_flag = p.get("orphans").and_then(|v| v.as_bool()) == Some(true);
    let trim_fts = p.get("trim_fts").and_then(|v| v.as_bool()) == Some(true);
    let apply = p.get("apply").and_then(|v| v.as_bool()) == Some(true);

    let orphans = if orphans_flag {
        let lim = if compact { 10000 } else { 100 };
        store.query_all(
            "SELECT o.id,o.byte_length FROM content_objects o WHERE o.byte_length<=4194304 AND NOT EXISTS(SELECT 1 FROM native_events WHERE body_ref=o.id) LIMIT ?",
            [lim],
        )?
    } else {
        Vec::new()
    };

    let mut bytes = 0i64;
    let mut bounded_orphans = Vec::new();
    for row in orphans {
        let bl = i64_field(&row, "byte_length").unwrap_or(0);
        if !compact && bytes + bl > 4_194_304 {
            break;
        }
        bytes += bl;
        bounded_orphans.push(row);
    }

    let stale_chunks = if trim_fts {
        store
            .query_one(
                "SELECT count(*) n FROM content_chunks WHERE content_ref NOT IN (
                    SELECT DISTINCT body_ref FROM native_events WHERE is_active=1 AND body_ref IS NOT NULL AND kind LIKE 'message.%'
                )",
                [],
            )?
            .and_then(|r| i64_field(&r, "n"))
            .unwrap_or(0)
    } else {
        0
    };

    if apply {
        store.tx(|| {
            for row in &bounded_orphans {
                if let Some(oid) = str_field(row, "id") {
                    store.exec("DELETE FROM content_objects WHERE id=?", [oid])?;
                }
            }
            store.exec(
                "DELETE FROM injection_receipts WHERE id NOT IN (SELECT id FROM injection_receipts ORDER BY created_at DESC LIMIT 200)",
                [],
            )?;
            if trim_fts && stale_chunks > 0 {
                store
                    .conn
                    .execute_batch(
                        "DROP TRIGGER IF EXISTS chunks_delete;
                         DELETE FROM content_chunks WHERE content_ref NOT IN (
                           SELECT DISTINCT body_ref FROM native_events WHERE is_active=1 AND body_ref IS NOT NULL AND kind LIKE 'message.%'
                         );
                         CREATE TRIGGER chunks_delete AFTER DELETE ON content_chunks BEGIN
                           INSERT INTO events_fts(events_fts, rowid, text) VALUES('delete', old.id, old.text);
                         END;
                         INSERT INTO events_fts(events_fts) VALUES('rebuild');
                         INSERT INTO events_fts(events_fts) VALUES('optimize');",
                    )
                    .map_err(sql_err)?;
            }
            Ok(())
        })?;
        if compact && store.path != ":memory:" {
            store
                .conn
                .execute_batch("VACUUM; PRAGMA optimize; PRAGMA wal_checkpoint(TRUNCATE);")
                .map_err(sql_err)?;
        }
    }

    Ok(json!({
        "dry_run": !apply,
        "unreferenced_objects": bounded_orphans.len(),
        "unreferenced_bytes": bytes,
        "trimmed_fts_chunks": stale_chunks,
        "compacted": apply && compact,
        "bounded": !compact,
    }))
}

pub fn dispatch(store: &Store, method: &str, p: &Value, scope: &Scope) -> Result<Value> {
    match method {
        "info" => Ok(json!({
            "name": "sessora",
            "version": sessora_core::VERSION,
            "schema": sessora_core::SCHEMA_VERSION,
            "capabilities": [
                "history",
                "project_history",
                "project_search",
                "project_updates",
                "scoped_search",
                "local_ui",
                "sharing_policy",
                "session_exclusion"
            ],
            "scope": scope,
        })),
        "db.metrics" => metrics(store, scope),
        "project.create" => {
            store.admin(scope)?;
            let root_raw = str_field(p, "root").unwrap_or_default();
            let root_canon = std::fs::canonicalize(root_raw)
                .map_err(|e| SessoraError::new("ENOENT", format!("Invalid root path: {e}")))?
                .to_string_lossy()
                .into_owned();
            let project_id = str_field(p, "id")
                .map(str::to_string)
                .unwrap_or_else(|| id("project"));
            let fallback_name = Path::new(&root_canon)
                .file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| "项目".into());
            let name = str_field(p, "name").unwrap_or(&fallback_name).to_string();
            store.tx(|| {
                let existing = projects::registered_roots(store)?;
                demand!(
                    !existing.iter().any(|r| r.root == root_canon),
                    "PROJECT_EXISTS",
                    "This root is already registered"
                );
                let roots_json = serde_json::to_string(&[&root_canon]).unwrap_or_else(|_| "[]".into());
                store.exec(
                    "INSERT INTO projects VALUES (?,?,?,?,?)",
                    params![&project_id, &name, Option::<&str>::None, roots_json, now_iso()],
                )?;
                store.exec("INSERT INTO project_heads(project_id) VALUES (?)", [&project_id])?;
                projects::rebuild(store, true)?;
                store.catalog_changed()?;
                Ok(store
                    .query_one("SELECT * FROM projects WHERE id=?", [&project_id])?
                    .unwrap_or(Value::Null))
            })
        }
        "project.list" => {
            store.admin(scope)?;
            Ok(Value::Array(store.query_all("SELECT * FROM projects", [])?))
        }
        "project.add-root" => {
            store.admin(scope)?;
            let pid = str_field(p, "project_id").unwrap_or_default();
            let project = store
                .query_one("SELECT * FROM projects WHERE id=?", [pid])?
                .ok_or_else(|| SessoraError::new("NOT_FOUND", "Project not found"))?;
            let root_raw = str_field(p, "root").unwrap_or_default();
            let root_canon = canonical_fallback(Path::new(root_raw))
                .to_string_lossy()
                .into_owned();
            let mut roots: Vec<String> = serde_json::from_str(
                str_field(&project, "allowed_roots_json").unwrap_or("[]"),
            )
            .unwrap_or_default();
            if !roots.contains(&root_canon) {
                roots.push(root_canon.clone());
            }
            store.tx(|| {
                let existing = projects::registered_roots(store)?;
                demand!(
                    !existing.iter().any(|r| r.root == root_canon && r.project_id != pid),
                    "PROJECT_EXISTS",
                    "This root belongs to another project"
                );
                let roots_json = serde_json::to_string(&roots).unwrap_or_else(|_| "[]".into());
                store.exec(
                    "UPDATE projects SET allowed_roots_json=? WHERE id=?",
                    params![roots_json, pid],
                )?;
                projects::rebuild(store, true)?;
                store.catalog_changed()?;
                Ok(store
                    .query_one("SELECT * FROM projects WHERE id=?", [pid])?
                    .unwrap_or(Value::Null))
            })
        }
        "project.auto-roots" => {
            store.admin(scope)?;
            let pid = str_field(p, "project_id").unwrap_or_default();
            let common_dir = str_field(p, "common_dir").unwrap_or_default();
            let project = store
                .query_one("SELECT * FROM projects WHERE id=?", [pid])?
                .ok_or_else(|| SessoraError::new("NOT_FOUND", "Project not found"))?;
            let cur_common = str_field(&project, "repo_common_dir");
            demand!(
                cur_common.is_none() || cur_common == Some(common_dir),
                "REPO_CHANGED",
                "Repository identity changed"
            );
            let orig_roots: Vec<String> = serde_json::from_str(
                str_field(&project, "allowed_roots_json").unwrap_or("[]"),
            )
            .unwrap_or_default();
            let orig_len = orig_roots.len();
            let mut merged = orig_roots;
            if let Some(arr) = p["roots"].as_array() {
                for val in arr {
                    if let Some(s) = val.as_str() {
                        if !merged.iter().any(|r| r == s) {
                            merged.push(s.to_string());
                        }
                    }
                }
            }
            if cur_common == Some(common_dir) && merged.len() == orig_len {
                return Ok(json!({ "changed": false }));
            }
            store.tx(|| {
                let roots_json = serde_json::to_string(&merged).unwrap_or_else(|_| "[]".into());
                store.exec(
                    "UPDATE projects SET repo_common_dir=?,allowed_roots_json=? WHERE id=?",
                    params![common_dir, roots_json, pid],
                )?;
                projects::rebuild(store, true)?;
                store.catalog_changed()?;
                Ok(json!({ "changed": true }))
            })
        }
        "project.resolve" => projects::resolve(store, p, scope),
        "project.context" => projects::context(store, p, scope),
        "project.updates" => projects::updates(store, p, scope),
        "project.search" => {
            let project = projects::resolve(store, p, scope)?;
            let pid = project["id"].as_str().unwrap_or_default().to_string();
            let mut merged = p.as_object().cloned().unwrap_or_default();
            merged.insert("project_id".into(), Value::String(pid.clone()));
            let res = search(store, &Value::Object(merged), scope)?;
            let mut out = res.as_object().cloned().unwrap_or_default();
            out.insert("project_id".into(), Value::String(pid));
            Ok(Value::Object(out))
        }
        "project.sharing.get" => {
            let active: Vec<String> = p
                .get("_activeSessions")
                .and_then(|v| v.as_array())
                .map(|a| {
                    a.iter()
                        .filter_map(|x| x.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            sharing::project_sharing_get(store, p, scope, &active)
        }
        "project.sharing.set" => sharing::project_sharing_set(store, p, scope),
        "sharing.default.get" => sharing::sharing_default_json(store),
        "sharing.default.set" => sharing::set_sharing_default(store, p, scope),
        "sharing.check" => sharing::sharing_check(store, p),
        "sharing.prepare" => sharing::sharing_prepare(store, p),
        "sharing.receipts" => sharing::sharing_receipts(store, p, scope),
        "sharing.receipt.record" => {
            sharing::record_injection_receipt(store, p)?;
            Ok(json!({}))
        }
        "sharing.client.report" => {
            sharing::record_client_report(
                store,
                str_field(p, "harness").unwrap_or_default(),
                str_field(p, "session_id").unwrap_or_default(),
                str_field(p, "project_id").unwrap_or_default(),
            )?;
            Ok(json!({}))
        }
        "sharing.client.last" => Ok(json!({
            "last_report_at": sharing::last_client_report(
                store,
                str_field(p, "harness").unwrap_or_default(),
                str_field(p, "project_id").unwrap_or_default(),
            )?
        })),
        "sharing.import_legacy" => {
            sharing::import_legacy_sharing(store, str_field(p, "path").unwrap_or_default())
        }
        "source.reconcile" => ingest::reconcile(store, p, scope),
        "maintenance.cleanup" => cleanup(store, p, scope),
        "ui.summary" => {
            store.admin(scope)?;
            let catalog_seq = store
                .query_one(
                    "SELECT coalesce(sum(projection_version),0)+coalesce((SELECT CAST(value AS INTEGER) FROM meta WHERE key='catalog_meta_seq'),0) n FROM native_sessions",
                    [],
                )?
                .and_then(|r| i64_field(&r, "n"))
                .unwrap_or(0);
            let sessions = store
                .query_one("SELECT count(*) n FROM native_sessions", [])?
                .and_then(|r| i64_field(&r, "n"))
                .unwrap_or(0);
            let visible = store
                .query_one(
                    &format!("SELECT count(*) count FROM native_sessions n WHERE {}", VISIBLE_NATIVE),
                    [],
                )?
                .and_then(|r| i64_field(&r, "count"))
                .unwrap_or(0);
            let excluded = store
                .query_one("SELECT count(*) n FROM native_sessions WHERE share_excluded=1", [])?
                .and_then(|r| i64_field(&r, "n"))
                .unwrap_or(0);
            let sources = store.query_all(
                "SELECT id,harness,health,observed_at,last_success_at,last_error FROM sources",
                [],
            )?;
            Ok(json!({
                "catalog_seq": catalog_seq,
                "counts": {
                    "sessions": sessions,
                    "visible_sessions": visible,
                    "excluded_sessions": excluded,
                },
                "sources": sources,
            }))
        }
        "sessions.groups" => {
            let all = native_groups(store, scope)?;
            let cap = limit_clamped(p.get("limit"), 100, 200);
            let total_groups = all.len();
            let groups: Vec<Value> = all
                .into_iter()
                .take(cap)
                .map(|mut g| {
                    g.directories.truncate(100);
                    serde_json::to_value(g).unwrap_or(Value::Null)
                })
                .collect();
            Ok(json!({ "groups": groups, "total_groups": total_groups }))
        }
        "sessions.get" => {
            let uid = str_field(p, "uid").unwrap_or_default();
            let row = native_allowed(store, uid, scope)?;
            let sid = str_field(&row, "source_id").unwrap_or_default();
            let src = store.query_one("SELECT harness,root_path FROM sources WHERE id=?", [sid])?;
            let owner_pid = projects::owner(store, str_field(&row, "cwd"))?;
            let mut out = row.as_object().cloned().unwrap_or_default();
            out.insert("uid".into(), Value::String(uid.to_string()));
            out.insert(
                "harness".into(),
                src.as_ref().and_then(|s| s.get("harness")).cloned().unwrap_or(Value::Null),
            );
            out.insert(
                "source_root".into(),
                src.as_ref().and_then(|s| s.get("root_path")).cloned().unwrap_or(Value::Null),
            );
            out.insert(
                "project_id".into(),
                owner_pid.map(Value::String).unwrap_or(Value::Null),
            );
            Ok(Value::Object(out))
        }
        "sessions.exclude" => {
            store.admin(scope)?;
            let uid = str_field(p, "uid").unwrap_or_default();
            demand!(
                store.query_one("SELECT 1 FROM native_sessions WHERE id=?", [uid])?.is_some(),
                "NOT_FOUND",
                "Native session not found"
            );
            let excluded = p.get("excluded").and_then(|v| v.as_bool()) == Some(true);
            store.tx(|| {
                let changed = store.exec(
                    "UPDATE native_sessions SET share_excluded=? WHERE id=? AND share_excluded<>?",
                    params![if excluded { 1 } else { 0 }, uid, if excluded { 1 } else { 0 }],
                )? > 0;
                if changed {
                    projects::set_excluded(store, uid, excluded)?;
                    store.catalog_changed()?;
                }
                Ok(json!({ "uid": uid, "share_excluded": excluded, "changed": changed }))
            })
        }
        "handoff.prepare" => handoff(store, p, scope),
        "sessions.list" => native_list(store, p, scope),
        "sessions.read" => read(store, p, scope),
        "sessions.search" => search(store, p, scope),
        "sources.list" => {
            store.admin(scope)?;
            Ok(Value::Array(store.query_all("SELECT * FROM sources", [])?))
        }
        "sync.status" => {
            if scope.project_id.is_some() {
                let project = projects::resolve(store, &json!({}), scope)?;
                let ctx = projects::context(store, &json!({}), scope)?;
                return Ok(json!({
                    "project_id": project["id"],
                    "head_seq": project["head_seq"],
                    "sources": ctx["sources"],
                    "delivery": "explicit_pull",
                    "automatic_next_turn": false,
                }));
            }
            demand!(scope.is_admin() || scope.is_all(), "FORBIDDEN", "Specify a project");
            Ok(json!({
                "sources": store.query_all(&format!(
                    "SELECT s.*, (SELECT count(*) FROM native_sessions n WHERE n.source_id=s.id AND {}
                     AND EXISTS (SELECT 1 FROM native_events e WHERE e.native_session_id=n.id AND e.is_active=1 AND e.shareable=1
                     AND e.kind IN ('message.user','message.assistant'))) session_count FROM sources s",
                    VISIBLE_NATIVE
                ), [])?,
                "jobs": store.query_all("SELECT * FROM ingest_runs ORDER BY started_at DESC LIMIT 10", [])?,
            }))
        }
        "native.title" => {
            store.admin(scope)?;
            let uid = str_field(p, "uid").unwrap_or_default();
            let title = str_field(p, "title");
            store.tx(|| {
                if store.exec(
                    "UPDATE native_sessions SET title=? WHERE id=? AND title IS NOT ?",
                    params![title, uid, title],
                )? > 0
                {
                    store.catalog_changed()?;
                    if let Some(pid) = projects::membership(store, uid, true)? {
                        projects::append(store, &pid, "session.updated", uid)?;
                    }
                }
                Ok(json!({}))
            })
        }
        "source.upsert" => {
            store.admin(scope)?;
            store.exec(
                "INSERT INTO sources(id,harness,root_path,read_mode) VALUES (?,?,?,?)
                 ON CONFLICT(id) DO UPDATE SET root_path=excluded.root_path,read_mode=excluded.read_mode",
                params![
                    str_field(p, "id").unwrap_or_default(),
                    str_field(p, "harness").unwrap_or_default(),
                    str_field(p, "root_path").unwrap_or_default(),
                    str_field(p, "read_mode").unwrap_or("business_readonly")
                ],
            )?;
            Ok(json!({}))
        }
        "source.status" => ingest::source_status(store, p, scope),
        "source.checkpoint" => {
            store.admin(scope)?;
            let cursor_json = serde_json::to_string(&p["cursor"]).unwrap_or_else(|_| "{}".into());
            store.exec(
                "INSERT INTO source_cursors VALUES (?,?,?,?) ON CONFLICT(source_id,stream_key) DO UPDATE SET cursor_json=excluded.cursor_json,updated_at=excluded.updated_at",
                params![
                    str_field(p, "source_id").unwrap_or_default(),
                    str_field(p, "stream").unwrap_or_default(),
                    cursor_json,
                    now_iso()
                ],
            )?;
            Ok(json!({}))
        }
        "ingest.cursors" => {
            store.admin(scope)?;
            let sid = str_field(p, "source_id").unwrap_or_default();
            let rows = store.query_all(
                "SELECT stream_key,cursor_json FROM source_cursors WHERE source_id=?",
                [sid],
            )?;
            let mut map = Map::new();
            for row in rows {
                if let (Some(k), Some(v)) = (str_field(&row, "stream_key"), str_field(&row, "cursor_json")) {
                    if let Ok(parsed) = serde_json::from_str::<Value>(v) {
                        map.insert(k.to_string(), parsed);
                    }
                }
            }
            Ok(Value::Object(map))
        }
        "ingest.begin" => {
            store.admin(scope)?;
            ingest::ingest_begin(store, p)
        }
        "ingest.stage" => {
            store.admin(scope)?;
            ingest::ingest_stage(store, p)
        }
        "ingest.finish" => {
            store.admin(scope)?;
            ingest::ingest_finish(store, p)
        }
        "ingest.abort" => {
            store.admin(scope)?;
            store.exec(
                "DELETE FROM ingest_sessions WHERE run_id=?",
                [str_field(p, "run").unwrap_or_default()],
            )?;
            Ok(json!({}))
        }
        "jobs.start" => {
            store.admin(scope)?;
            store.exec(
                "INSERT INTO ingest_runs(id,source_id,state,started_at) VALUES (?,?,'running',?)",
                params![str_field(p, "id").unwrap_or_default(), str_field(p, "source_id"), now_iso()],
            )?;
            Ok(json!({}))
        }
        "jobs.finish" => {
            store.admin(scope)?;
            let state = if str_field(p, "error").is_some() { "partial" } else { "ok" };
            let stats_json = serde_json::to_string(&p["stats"]).unwrap_or_else(|_| "{}".into());
            store.exec(
                "UPDATE ingest_runs SET state=?,finished_at=?,stats_json=?,error=? WHERE id=?",
                params![state, now_iso(), stats_json, str_field(p, "error"), str_field(p, "id").unwrap_or_default()],
            )?;
            let n = store.completed_jobs.fetch_add(1, Ordering::Relaxed) + 1;
            if n % 64 == 0 {
                store.exec(
                    "DELETE FROM ingest_runs WHERE state NOT IN ('queued','running') AND id IN (SELECT id FROM ingest_runs ORDER BY started_at DESC LIMIT -1 OFFSET 1000)",
                    [],
                )?;
            }
            Ok(json!({}))
        }
        "jobs.list" => {
            store.admin(scope)?;
            Ok(Value::Array(
                store.query_all("SELECT * FROM ingest_runs ORDER BY started_at DESC LIMIT 20", [])?,
            ))
        }
        _ => Err(SessoraError::new("METHOD_NOT_FOUND", format!("Unknown method: {method}"))),
    }
}
