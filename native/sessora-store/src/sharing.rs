use std::path::Path;

use rusqlite::{params, Connection, OpenFlags};
use serde_json::{json, Value};

use sessora_core::demand;
use sessora_core::error::Result;
use sessora_core::types::Scope;
use sessora_core::util::{id, now_iso, now_ms};

use crate::helpers::{i64_field, limit_clamped, sql_err, str_field};
use crate::{projects, Store};

#[derive(Debug, Clone)]
pub struct Policy {
    pub project_id: String,
    pub enabled: bool,
    pub revision: i64,
    pub updated_at: Option<i64>,
    pub inherited: bool,
}

pub fn sharing_default(store: &Store) -> Result<(bool, i64)> {
    let en = store
        .query_one("SELECT value FROM sharing_settings WHERE key='sharing.default'", [])?
        .and_then(|r| str_field(&r, "value").and_then(|s| s.parse::<i64>().ok()))
        .unwrap_or(0)
        == 1;
    let rev = store
        .query_one("SELECT value FROM sharing_settings WHERE key='sharing.default.rev'", [])?
        .and_then(|r| str_field(&r, "value").and_then(|s| s.parse::<i64>().ok()))
        .unwrap_or(0);
    Ok((en, rev))
}

pub fn sharing_default_json(store: &Store) -> Result<Value> {
    let (enabled, revision) = sharing_default(store)?;
    Ok(json!({ "enabled": enabled, "revision": revision }))
}

pub fn set_sharing_default(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    store.admin(scope)?;
    let target = p["enabled"].as_bool().unwrap_or(false);
    let base_rev = p["base_revision"].as_i64().unwrap_or(-1);
    store.tx(|| {
        let (cur_en, cur_rev) = sharing_default(store)?;
        demand!(cur_rev == base_rev, "CONFLICT", "共享默认设置已变化，请刷新后再试。");
        if cur_en != target {
            store.exec(
                "INSERT INTO sharing_settings(key,value) VALUES ('sharing.default',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [if target { "1" } else { "0" }],
            )?;
            store.exec(
                "INSERT INTO sharing_settings(key,value) VALUES ('sharing.default.rev',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                [(cur_rev + 1).to_string()],
            )?;
        }
        sharing_default_json(store)
    })
}

pub fn sharing_policy(store: &Store, project_id: &str) -> Result<Policy> {
    if let Some(row) = store.query_one(
        "SELECT project_id,enabled,revision,updated_at FROM sharing_policies WHERE project_id=?",
        [project_id],
    )? {
        return Ok(Policy {
            project_id: row["project_id"].as_str().unwrap_or(project_id).to_string(),
            enabled: i64_field(&row, "enabled").unwrap_or(0) != 0,
            revision: i64_field(&row, "revision").unwrap_or(1),
            updated_at: i64_field(&row, "updated_at"),
            inherited: false,
        });
    }
    let (def_en, def_rev) = sharing_default(store)?;
    Ok(Policy {
        project_id: project_id.to_string(),
        enabled: def_en,
        revision: def_rev,
        updated_at: None,
        inherited: true,
    })
}

pub fn project_sharing_get(
    store: &Store,
    p: &Value,
    scope: &Scope,
    active_sessions: &[String],
) -> Result<Value> {
    let project = projects::resolve(store, p, scope)?;
    let pid = project["id"].as_str().unwrap_or_default();
    let policy = sharing_policy(store, pid)?;
    let (default_enabled, _) = sharing_default(store)?;
    let stats = store
        .query_one(
            "SELECT count(*) total, max(checked_at) last_checked_at,
             max(CASE WHEN provided_revision=? THEN provided_at END) last_provided_at
             FROM sharing_clients WHERE harness='dsh' AND project_id=?",
            params![policy.revision, pid],
        )?
        .unwrap_or_else(|| json!({}));

    let confirmed = if active_sessions.is_empty() {
        0
    } else {
        let active_json = serde_json::to_string(active_sessions).unwrap_or_else(|_| "[]".into());
        store
            .query_one(
                "SELECT count(*) c FROM sharing_clients
                 WHERE harness='dsh' AND project_id=? AND checked_revision=? AND session_id IN (SELECT value FROM json_each(?))",
                params![pid, policy.revision, active_json],
            )?
            .and_then(|r| i64_field(&r, "c"))
            .unwrap_or(0)
    };
    let active = active_sessions.len() as i64;
    let total = i64_field(&stats, "total").unwrap_or(0);
    let status = if confirmed > 0 {
        "connected"
    } else if active > 0 {
        "waiting"
    } else if total > 0 {
        "stale"
    } else {
        "not_connected"
    };

    Ok(json!({
        "project_id": pid,
        "enabled": policy.enabled,
        "inherited": policy.inherited,
        "default_enabled": default_enabled,
        "revision": policy.revision,
        "updated_at": policy.updated_at,
        "receiver": {
            "status": status,
            "connected_sessions": active,
            "confirmed_sessions": confirmed,
            "last_checked_at": stats.get("last_checked_at").cloned().unwrap_or(Value::Null),
            "last_provided_at": stats.get("last_provided_at").cloned().unwrap_or(Value::Null),
        }
    }))
}

pub fn project_sharing_set(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    store.admin(scope)?;
    let project = projects::resolve(store, p, scope)?;
    let pid = project["id"].as_str().unwrap_or_default().to_string();
    let base_rev = p["base_revision"].as_i64().unwrap_or(-1);
    store.tx(|| {
        let current = sharing_policy(store, &pid)?;
        demand!(current.revision == base_rev, "CONFLICT", "项目设置已变化，请刷新后再试。");
        let en = &p["enabled"];
        if en.is_null() {
            if !current.inherited {
                store.exec("DELETE FROM sharing_policies WHERE project_id=?", [&pid])?;
                let (_, def_rev) = sharing_default(store)?;
                if def_rev <= current.revision {
                    store.exec(
                        "INSERT INTO sharing_settings(key,value) VALUES ('sharing.default.rev',?) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                        [(current.revision + 1).to_string()],
                    )?;
                }
            }
        } else {
            let want = en.as_bool().unwrap_or(false);
            if current.inherited || current.enabled != want {
                store.exec(
                    "INSERT INTO sharing_policies(project_id,enabled,revision,updated_at) VALUES (?,?,?,?)
                     ON CONFLICT(project_id) DO UPDATE SET enabled=excluded.enabled,revision=excluded.revision,updated_at=excluded.updated_at",
                    params![&pid, if want { 1 } else { 0 }, current.revision + 1, now_ms()],
                )?;
            }
        }
        project_sharing_get(store, &json!({ "project_id": pid }), scope, &[])
    })
}

pub fn sharing_check(store: &Store, p: &Value) -> Result<Value> {
    let pid = str_field(p, "project_id").unwrap_or_default();
    let sid = str_field(p, "session_id").unwrap_or_default();
    let ver = str_field(p, "adapter_version").unwrap_or("rust");
    let policy = sharing_policy(store, pid)?;
    store.exec(
        "INSERT INTO sharing_clients(harness,session_id,project_id,adapter_version,checked_revision,checked_at) VALUES ('dsh',?,?,?,?,?)
         ON CONFLICT(harness,session_id,project_id) DO UPDATE SET adapter_version=excluded.adapter_version,checked_revision=excluded.checked_revision,checked_at=excluded.checked_at",
        params![sid, pid, ver, policy.revision, now_ms()],
    )?;
    let client = store
        .query_one(
            "SELECT * FROM sharing_clients WHERE harness='dsh' AND session_id=? AND project_id=?",
            params![sid, pid],
        )?
        .unwrap_or_else(|| json!({}));
    let same_rev = i64_field(&client, "prepared_revision") == Some(policy.revision);
    Ok(json!({
        "enabled": policy.enabled,
        "revision": policy.revision,
        "cursor": if same_rev { client["cursor"].clone() } else { Value::Null },
        "activity_hash": if same_rev { client["activity_hash"].clone() } else { Value::Null },
    }))
}

pub fn sharing_prepare(store: &Store, p: &Value) -> Result<Value> {
    let pid = str_field(p, "project_id").unwrap_or_default();
    let sid = str_field(p, "session_id").unwrap_or_default();
    let rev = i64_field(p, "revision").unwrap_or(-1);
    let policy = sharing_policy(store, pid)?;
    let Some(client) = store.query_one(
        "SELECT * FROM sharing_clients WHERE harness='dsh' AND session_id=? AND project_id=?",
        params![sid, pid],
    )? else {
        return Ok(json!({ "accepted": false }));
    };
    if !policy.enabled || policy.revision != rev {
        return Ok(json!({ "accepted": false }));
    }
    if str_field(p, "kind") != Some("lookup") {
        let cur = if i64_field(&client, "prepared_revision") == Some(policy.revision) {
            str_field(&client, "cursor")
        } else {
            None
        };
        if cur != str_field(p, "previous_cursor") {
            return Ok(json!({ "accepted": false }));
        }
        store.exec(
            "UPDATE sharing_clients SET prepared_revision=?,cursor=?,activity_hash=? WHERE harness='dsh' AND session_id=? AND project_id=?",
            params![
                policy.revision,
                str_field(p, "next_cursor"),
                str_field(p, "activity_hash"),
                sid,
                pid
            ],
        )?;
    }
    if p.get("provided").and_then(|v| v.as_bool()) == Some(true) {
        store.exec(
            "UPDATE sharing_clients SET provided_at=?,provided_revision=? WHERE harness='dsh' AND session_id=? AND project_id=?",
            params![now_ms(), policy.revision, sid, pid],
        )?;
    }
    Ok(json!({ "accepted": true }))
}

pub fn record_client_report(store: &Store, harness: &str, session_id: &str, project_id: &str) -> Result<()> {
    let ts = now_ms();
    store.exec(
        "INSERT INTO sharing_clients(harness,session_id,project_id,adapter_version,checked_revision,checked_at,provided_at,provided_revision)
         VALUES (?,?,?,'hook',0,?,?,0)
         ON CONFLICT(harness,session_id,project_id) DO UPDATE SET checked_at=excluded.checked_at,provided_at=excluded.provided_at",
        params![harness, session_id, project_id, ts, ts],
    )?;
    Ok(())
}

pub fn last_client_report(store: &Store, harness: &str, project_id: &str) -> Result<Option<i64>> {
    Ok(store
        .query_one(
            "SELECT max(checked_at) at FROM sharing_clients WHERE harness=? AND project_id=?",
            params![harness, project_id],
        )?
        .and_then(|r| i64_field(&r, "at")))
}

pub fn record_injection_receipt(store: &Store, p: &Value) -> Result<()> {
    let pid = str_field(p, "project_id").unwrap_or_default();
    let harness = str_field(p, "harness").unwrap_or_default();
    let sid = str_field(p, "session_id").unwrap_or_default();
    let chars = i64_field(p, "chars_sent").unwrap_or(0).max(0);
    let cursor = str_field(p, "cursor");
    store.exec(
        "INSERT INTO injection_receipts(id,project_id,harness,session_id,chars_sent,cursor,created_at) VALUES (?,?,?,?,?,?,?)",
        params![id("rcpt"), pid, harness, sid, chars, cursor, now_iso()],
    )?;
    Ok(())
}

pub fn sharing_receipts(store: &Store, p: &Value, scope: &Scope) -> Result<Value> {
    store.admin(scope)?;
    let cap = limit_clamped(p.get("limit"), 20, 100) as i64;
    let rows = if let Some(pid) = str_field(p, "project_id") {
        store.query_all(
            "SELECT * FROM injection_receipts WHERE project_id=? ORDER BY created_at DESC LIMIT ?",
            params![pid, cap],
        )?
    } else {
        store.query_all(
            "SELECT * FROM injection_receipts ORDER BY created_at DESC LIMIT ?",
            params![cap],
        )?
    };
    Ok(json!({ "receipts": rows }))
}

pub fn import_legacy_sharing(store: &Store, coord_path: &str) -> Result<Value> {
    if store
        .query_one(
            "SELECT 1 FROM sharing_settings WHERE key='sharing.migrated_from_coordination'",
            [],
        )?
        .is_some()
    {
        return Ok(json!({ "migrated": false }));
    }
    if !Path::new(coord_path).exists() {
        return Ok(json!({ "migrated": false }));
    }
    let Ok(legacy) = Connection::open_with_flags(coord_path, OpenFlags::SQLITE_OPEN_READ_ONLY) else {
        return Ok(json!({ "migrated": false }));
    };
    let res = store.tx(|| {
        if let Ok(mut stmt) = legacy.prepare("SELECT project_id,enabled,revision,updated_at FROM history_policies") {
            let mut rows = stmt.query([]).map_err(sql_err)?;
            while let Some(row) = rows.next().map_err(sql_err)? {
                let pid: String = row.get(0).map_err(sql_err)?;
                if store.query_one("SELECT 1 FROM projects WHERE id=?", [&pid])?.is_some() {
                    let enabled: i64 = row.get(1).map_err(sql_err)?;
                    let revision: i64 = row.get(2).map_err(sql_err)?;
                    let updated_at: i64 = row.get(3).map_err(sql_err)?;
                    store.exec(
                        "INSERT OR IGNORE INTO sharing_policies(project_id,enabled,revision,updated_at) VALUES (?,?,?,?)",
                        params![pid, enabled, revision, updated_at],
                    )?;
                }
            }
        }
        for key in ["sharing.default", "sharing.default.rev"] {
            if let Ok(val) = legacy.query_row("SELECT value FROM settings WHERE key=?", [key], |r| r.get::<_, String>(0)) {
                store.exec(
                    "INSERT OR IGNORE INTO sharing_settings(key,value) VALUES (?,?)",
                    params![key, val],
                )?;
            }
        }
        store.exec(
            "INSERT OR REPLACE INTO sharing_settings(key,value) VALUES ('sharing.migrated_from_coordination','1')",
            [],
        )?;
        Ok(json!({ "migrated": true }))
    });
    match res {
        Ok(v) => Ok(v),
        Err(_) => Ok(json!({ "migrated": false })),
    }
}
