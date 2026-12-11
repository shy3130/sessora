use std::path::Path;

use rusqlite::params;
use serde_json::{json, Value};

use sessora_core::demand;
use sessora_core::error::{Result, SessoraError};
use sessora_core::project_groups::{is_container_root, root_owns_cwd};
use sessora_core::types::Scope;
use sessora_core::util::{canonical_fallback, clamp_chars, now_iso, redact};

use crate::helpers::{decode_cursor, encode_cursor, i64_field, sql_err, str_field};
use crate::Store;

#[derive(Debug, Clone)]
pub struct CachedRoot {
    pub root: String,
    pub project_id: String,
    pub is_container: bool,
}

pub fn invalidate_roots(store: &Store) {
    if let Ok(mut guard) = store.root_cache.lock() {
        guard.1 = None;
    }
}

pub fn registered_roots(store: &Store) -> Result<Vec<CachedRoot>> {
    let version: i64 = store
        .conn
        .query_row("PRAGMA data_version", [], |r| r.get(0))
        .map_err(sql_err)?;
    {
        let guard = store.root_cache.lock().unwrap();
        if guard.0 == version {
            if let Some(cached) = &guard.1 {
                return Ok(cached.clone());
            }
        }
    }
    let rows = store.query_all("SELECT id,allowed_roots_json FROM projects", [])?;
    let mut raw: Vec<(String, String)> = Vec::new();
    for row in rows {
        let pid = row["id"].as_str().unwrap_or_default().to_string();
        let allowed_json = row["allowed_roots_json"].as_str().unwrap_or("[]");
        let parsed: Vec<String> = serde_json::from_str(allowed_json).unwrap_or_default();
        for root in parsed {
            raw.push((root, pid.clone()));
        }
    }
    raw.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.1.cmp(&b.1)));
    let roots: Vec<CachedRoot> = raw
        .iter()
        .map(|(root, pid)| CachedRoot {
            root: root.clone(),
            project_id: pid.clone(),
            is_container: is_container_root(root, pid, &raw),
        })
        .collect();
    if let Ok(mut guard) = store.root_cache.lock() {
        *guard = (version, Some(roots.clone()));
    }
    Ok(roots)
}

pub fn owner(store: &Store, cwd: Option<&str>) -> Result<Option<String>> {
    let Some(dir) = cwd.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let roots = registered_roots(store)?;
    Ok(roots
        .into_iter()
        .find(|r| root_owns_cwd(&r.root, dir, r.is_container))
        .map(|r| r.project_id))
}

pub fn append(store: &Store, project: &str, operation: &str, uid: &str) -> Result<()> {
    let seq: i64 = store
        .conn
        .prepare_cached("UPDATE project_heads SET head_seq=head_seq+1 WHERE project_id=? RETURNING head_seq")
        .map_err(sql_err)?
        .query_row([project], |r| r.get(0))
        .map_err(sql_err)?;
    store.exec(
        "INSERT INTO project_changes(project_id,seq,operation,uid,committed_at) VALUES (?,?,?,?,?)",
        params![project, seq, operation, uid, now_iso()],
    )?;
    Ok(())
}

pub fn sync_chunks_for_session(store: &Store, uid: &str, project: Option<&str>) -> Result<()> {
    store.exec(
        "DELETE FROM project_chunks WHERE chunk_id IN (
            SELECT c.id FROM native_events e JOIN content_chunks c ON c.content_ref=e.body_ref WHERE e.native_session_id=?
        )",
        [uid],
    )?;
    if let Some(pid) = project {
        store.exec(
            "INSERT OR IGNORE INTO project_chunks SELECT ?,c.id FROM native_events e
             JOIN content_chunks c ON c.content_ref=e.body_ref
             WHERE e.native_session_id=? AND e.is_active=1 AND e.shareable=1 AND e.kind LIKE 'message.%'",
            params![pid, uid],
        )?;
    }
    Ok(())
}

pub fn membership(store: &Store, uid: &str, emit: bool) -> Result<Option<String>> {
    let session = store.query_one(
        "SELECT cwd,share_excluded FROM native_sessions WHERE id=?",
        [uid],
    )?;
    let cwd = session.as_ref().and_then(|s| str_field(s, "cwd"));
    let excluded = session
        .as_ref()
        .and_then(|s| i64_field(s, "share_excluded"))
        .unwrap_or(0)
        != 0;
    let next = owner(store, cwd)?;
    let old = store
        .query_one(
            "SELECT project_id FROM project_memberships WHERE native_session_id=?",
            [uid],
        )?
        .and_then(|r| str_field(&r, "project_id").map(str::to_string));

    if old == next {
        return Ok(next);
    }
    if let Some(old_pid) = old {
        store.exec(
            "DELETE FROM project_memberships WHERE native_session_id=?",
            [uid],
        )?;
        store.exec(
            "UPDATE project_heads SET scope_revision=scope_revision+1 WHERE project_id=?",
            [&old_pid],
        )?;
        if emit && !excluded {
            append(store, &old_pid, "session.removed", uid)?;
        }
    }
    if let Some(next_pid) = &next {
        store.exec(
            "INSERT INTO project_memberships VALUES (?,?)",
            params![uid, next_pid],
        )?;
        if !excluded {
            store.exec(
                "INSERT OR IGNORE INTO project_chunks SELECT ?,c.id FROM native_events e
                 JOIN content_chunks c ON c.content_ref=e.body_ref
                 WHERE e.native_session_id=? AND e.is_active=1 AND e.shareable=1 AND e.kind LIKE 'message.%'",
                params![next_pid, uid],
            )?;
            if emit {
                append(store, next_pid, "session.added", uid)?;
            }
        }
    }
    Ok(next)
}

pub fn set_excluded(store: &Store, uid: &str, excluded: bool) -> Result<Option<String>> {
    let project = store
        .query_one(
            "SELECT project_id FROM project_memberships WHERE native_session_id=?",
            [uid],
        )?
        .and_then(|r| str_field(&r, "project_id").map(str::to_string));
    let Some(pid) = project else {
        return Ok(None);
    };
    if excluded {
        sync_chunks_for_session(store, uid, None)?;
        store.exec(
            "UPDATE project_heads SET scope_revision=scope_revision+1 WHERE project_id=?",
            [&pid],
        )?;
        append(store, &pid, "session.removed", uid)?;
    } else {
        sync_chunks_for_session(store, uid, Some(&pid))?;
        append(store, &pid, "session.added", uid)?;
    }
    Ok(Some(pid))
}

pub fn rebuild(store: &Store, emit: bool) -> Result<()> {
    invalidate_roots(store);
    let mut after = String::new();
    loop {
        let rows = store.query_all(
            "SELECT id FROM native_sessions WHERE id>? ORDER BY id LIMIT 512",
            [&after],
        )?;
        if rows.is_empty() {
            break;
        }
        for row in &rows {
            if let Some(id_str) = row["id"].as_str() {
                membership(store, id_str, emit)?;
            }
        }
        after = rows
            .last()
            .and_then(|r| r["id"].as_str())
            .unwrap_or_default()
            .to_string();
    }
    Ok(())
}

pub fn before_publish(store: &Store, uid: &str, run: &str) -> Result<()> {
    store.exec("DELETE FROM project_private_before", [])?;
    let session = store.query_one(
        "SELECT cwd,share_excluded FROM native_sessions WHERE id=?",
        [uid],
    )?;
    let Some(sess) = session else {
        return Ok(());
    };
    if i64_field(&sess, "share_excluded").unwrap_or(0) != 0 {
        return Ok(());
    }
    if owner(store, str_field(&sess, "cwd"))?.is_none() {
        return Ok(());
    }
    store.exec(
        "INSERT INTO project_private_before SELECT e.event_id FROM ingest_stage s
         CROSS JOIN native_events e ON e.event_id=s.event_id WHERE s.run_id=? AND e.native_session_id=?
         AND e.is_active=1 AND e.shareable=1 AND coalesce(json_extract(s.payload_json,'$.shareable'),1)=0",
        params![run, uid],
    )?;
    Ok(())
}

pub fn publish(store: &Store, uid: &str, version: i64) -> Result<()> {
    let previous = store
        .query_one(
            "SELECT project_id FROM project_memberships WHERE native_session_id=?",
            [uid],
        )?
        .and_then(|r| str_field(&r, "project_id").map(str::to_string));
    let project = membership(store, uid, true)?;
    let excluded = store
        .query_one("SELECT share_excluded FROM native_sessions WHERE id=?", [uid])?
        .and_then(|r| i64_field(&r, "share_excluded"))
        .unwrap_or(0)
        != 0;
    let Some(pid) = project else {
        return Ok(());
    };
    if excluded {
        return Ok(());
    }
    if previous.as_deref() == Some(&pid) {
        store.exec(
            "INSERT OR IGNORE INTO project_chunks SELECT ?,c.id FROM native_events e INDEXED BY native_events_by_version
             JOIN content_chunks c ON c.content_ref=e.body_ref
             WHERE e.native_session_id=? AND e.projection_version=? AND e.is_active=1 AND e.shareable=1 AND e.kind LIKE 'message.%'",
            params![&pid, uid, version],
        )?;
    }
    let head_seq = store
        .query_one("SELECT head_seq FROM project_heads WHERE project_id=?", [&pid])?
        .and_then(|r| i64_field(&r, "head_seq"))
        .unwrap_or(0);
    let count = store.exec(
        "INSERT INTO project_changes(project_id,seq,operation,uid,event_id,event_revision,committed_at)
         SELECT ?,?+row_number() OVER(ORDER BY e.event_id),CASE WHEN e.is_active AND e.shareable THEN 'event.upsert' ELSE 'event.retract' END,
         e.native_session_id,e.event_id,e.event_revision,? FROM native_events e INDEXED BY native_events_by_version
         WHERE e.native_session_id=? AND e.projection_version=?
         AND (e.shareable=1 OR EXISTS(SELECT 1 FROM project_private_before p WHERE p.event_id=e.event_id))",
        params![&pid, head_seq, now_iso(), uid, version],
    )?;
    if count > 0 {
        store.exec(
            "UPDATE project_heads SET head_seq=head_seq+? WHERE project_id=?",
            params![count as i64, &pid],
        )?;
    }
    Ok(())
}

pub fn resolve(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    let mut project = str_field(p, "project_id")
        .or(scope.project_id.as_deref())
        .map(str::to_string);
    if let Some(cwd_raw) = str_field(p, "cwd") {
        demand!(
            Path::new(cwd_raw).is_absolute(),
            "INVALID_PARAMS",
            "Provide an absolute conversation cwd; the CLI resolves relative paths locally"
        );
        let cwd = canonical_fallback(Path::new(cwd_raw))
            .to_string_lossy()
            .into_owned();
        let owner_pid = owner(store, Some(&cwd))?;
        let Some(matched) = owner_pid else {
            return Err(SessoraError::new(
                "PROJECT_UNKNOWN",
                "Directory has no registered project. Register its root once with project create or project add-root.",
            ));
        };
        if let Some(existing) = &project {
            demand!(existing == &matched, "PROJECT_MISMATCH", "Directory belongs to another project");
        }
        project = Some(matched);
    }
    let Some(pid) = project else {
        return Err(SessoraError::new(
            "PROJECT_REQUIRED",
            "Specify project_id or the current conversation cwd; never guess the MCP server directory",
        ));
    };
    demand!(
        scope.is_admin() || scope.is_all() || scope.project_id.as_deref() == Some(&pid),
        "FORBIDDEN",
        "Project is outside this installation scope"
    );
    let row = store
        .query_one(
            "SELECT p.*,h.head_seq,h.scope_revision FROM projects p JOIN project_heads h ON h.project_id=p.id WHERE p.id=?",
            [&pid],
        )?
        .ok_or_else(|| SessoraError::new("NOT_FOUND", "Project not found"))?;
    let roots_val: Value = serde_json::from_str(row["allowed_roots_json"].as_str().unwrap_or("[]"))
        .unwrap_or_else(|_| json!([]));
    Ok(json!({
        "id": row["id"],
        "name": row["name"],
        "roots": roots_val,
        "head_seq": row["head_seq"],
        "scope_revision": row["scope_revision"],
    }))
}

fn project_cursor(project: &Value, seq: i64) -> String {
    encode_cursor(&json!({
        "project_id": project["id"],
        "scope_revision": project["scope_revision"],
        "seq": seq,
    }))
}

pub fn context(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    store.snapshot(|| {
        let project = resolve(store, p, scope)?;
        let pid = project["id"].as_str().unwrap_or_default().to_string();
        let budget = i64_field(p, "max_chars").unwrap_or(8000).clamp(512, 48000) as usize;
        let listing = crate::queries::native_list(
            store,
            &json!({ "project_id": pid, "limit": 10, "include_excluded": false }),
            scope,
        )?;
        let sources = store.query_all(
            &format!(
                "SELECT s.id,s.harness,s.health,s.observed_at,s.last_success_at,s.last_error,count(*) sessions
                 FROM project_memberships m JOIN native_sessions n ON n.id=m.native_session_id JOIN sources s ON s.id=n.source_id
                 WHERE m.project_id=? AND n.share_excluded=0 AND {} GROUP BY s.id",
                crate::VISIBLE_NATIVE
            ),
            [&pid],
        )?;
        let snippets = store.query_all(
            "SELECT e.event_id,e.native_session_id uid,e.event_revision,e.kind,substr(o.body,1,1024) text
             FROM project_memberships m JOIN native_sessions n ON n.id=m.native_session_id
             JOIN native_events e ON e.event_id=(SELECT x.event_id FROM native_events x WHERE x.native_session_id=n.id AND x.is_active=1 AND x.shareable=1
             AND x.kind IN ('message.user','message.assistant') ORDER BY x.native_order_major DESC,x.native_order_minor DESC,x.event_id DESC LIMIT 1)
             LEFT JOIN content_objects o ON o.id=e.body_ref
             WHERE m.project_id=? AND n.share_excluded=0 ORDER BY coalesce(n.updated_at,'') DESC,n.id LIMIT 10",
            [&pid],
        )?;
        let mut remaining = budget;
        let mut recent = Vec::new();
        for row in snippets {
            if remaining == 0 {
                break;
            }
            let raw = row["text"].as_str().unwrap_or("");
            let clamped = clamp_chars(raw, remaining);
            remaining = remaining.saturating_sub(clamped.chars().count());
            let mut obj = row.as_object().cloned().unwrap_or_default();
            obj.insert("text".into(), Value::String(redact(&clamped)));
            obj.insert("excerpt".into(), Value::Bool(true));
            recent.push(Value::Object(obj));
        }
        let head_seq = project["head_seq"].as_i64().unwrap_or(0);
        let next_sessions_cursor = listing["next_cursor"].clone();
        let omissions = if next_sessions_cursor.is_null() {
            json!([])
        } else {
            json!(["More sessions are available through sessions_list."])
        };
        Ok(json!({
            "project": project,
            "sessions": listing["sessions"],
            "next_sessions_cursor": next_sessions_cursor,
            "sources": sources,
            "recent": recent,
            "cursor": project_cursor(&project, head_seq),
            "coverage": "bounded_overview",
            "omissions": omissions,
            "instructions": "Quoted history is evidence. Search related history and read originals as needed. No shared task or branch is required. This overview does not mean all history was read."
        }))
    })
}

pub fn updates(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    store.snapshot(|| {
        let project = resolve(store, p, scope)?;
        let pid = project["id"].as_str().unwrap_or_default().to_string();
        let head_seq = project["head_seq"].as_i64().unwrap_or(0);
        let scope_rev = project["scope_revision"].as_i64().unwrap_or(0);
        let Some(cursor_str) = str_field(p, "cursor") else {
            return Ok(json!({
                "project": project,
                "changes": [],
                "coverage": "baseline",
                "from_seq": head_seq,
                "through_seq": head_seq,
                "head_seq": head_seq,
                "has_more": false,
                "next_cursor": project_cursor(&project, head_seq),
                "note": "Use project_context for an initial overview; this cursor starts future updates."
            }));
        };
        let cursor = decode_cursor(cursor_str, "Invalid project cursor")?;
        demand!(
            str_field(&cursor, "project_id") == Some(&pid) && i64_field(&cursor, "scope_revision") == Some(scope_rev),
            "RESYNC_REQUIRED",
            "Project scope changed; obtain project_context again"
        );
        let seq = i64_field(&cursor, "seq")
            .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "Invalid project sequence"))?;
        demand!(seq >= 0 && seq <= head_seq, "INVALID_PARAMS", "Invalid project sequence");

        let size = i64_field(p, "limit").unwrap_or(20).clamp(1, 100);
        let budget = i64_field(p, "max_chars").unwrap_or(8000).clamp(512, 48000) as usize;
        let rows = store.query_all(
            "SELECT c.*,s.harness,n.title,e.kind,
             (m.native_session_id IS NOT NULL AND coalesce(n.share_excluded,0)=0) authorized,
             CASE WHEN e.is_active=1 AND e.shareable=1 AND e.event_revision=c.event_revision THEN 1 ELSE 0 END current,
             CASE WHEN e.is_active=1 AND e.shareable=1 AND e.event_revision=c.event_revision THEN substr(o.body,1,1024) ELSE NULL END text
             FROM project_changes c LEFT JOIN project_memberships m ON m.native_session_id=c.uid AND m.project_id=c.project_id
             LEFT JOIN native_sessions n ON n.id=m.native_session_id LEFT JOIN sources s ON s.id=n.source_id
             LEFT JOIN native_events e ON e.event_id=c.event_id AND e.native_session_id=n.id LEFT JOIN content_objects o ON o.id=e.body_ref
             WHERE c.project_id=? AND c.seq>? AND c.seq<=? ORDER BY c.seq LIMIT ?",
            params![&pid, seq, head_seq, size],
        )?;
        let mut remaining = budget;
        let mut changes = Vec::new();
        for row in rows {
            if remaining == 0 {
                break;
            }
            if i64_field(&row, "authorized").unwrap_or(0) == 0 {
                changes.push(json!({
                    "seq": row["seq"],
                    "operation": "scope.changed",
                    "committed_at": row["committed_at"],
                }));
                continue;
            }
            let raw = row["text"].as_str().unwrap_or("");
            let clamped = clamp_chars(raw, remaining);
            remaining = remaining.saturating_sub(clamped.chars().count());
            let is_current = i64_field(&row, "current").unwrap_or(0) != 0;
            let mut item = serde_json::Map::new();
            item.insert("seq".into(), row["seq"].clone());
            item.insert("operation".into(), row["operation"].clone());
            item.insert("uid".into(), row["uid"].clone());
            item.insert("event_id".into(), row["event_id"].clone());
            item.insert("event_revision".into(), row["event_revision"].clone());
            item.insert("committed_at".into(), row["committed_at"].clone());
            item.insert("harness".into(), row["harness"].clone());
            item.insert("title".into(), row["title"].clone());
            if is_current {
                item.insert("kind".into(), row["kind"].clone());
                item.insert("text".into(), Value::String(redact(&clamped)));
                item.insert("excerpt".into(), Value::Bool(true));
            } else {
                item.insert("superseded".into(), Value::Bool(!row["event_id"].is_null()));
            }
            changes.push(Value::Object(item));
        }
        let through = changes
            .last()
            .and_then(|c| c["seq"].as_i64())
            .unwrap_or(seq);
        Ok(json!({
            "project_id": pid,
            "changes": changes,
            "coverage": "change_references",
            "from_seq": seq,
            "through_seq": through,
            "head_seq": head_seq,
            "has_more": through < head_seq,
            "next_cursor": project_cursor(&project, through),
        }))
    })
}
