use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process;
use std::time::Duration;

use rusqlite::backup::Backup;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};

use sessora_core::agent_settings::AgentSettings;
use sessora_core::config::{initialize, paths, read_config, Config};
use sessora_core::demand;
use sessora_core::error::{Result, SessoraError};
use sessora_core::util::{now_iso, resolve_abs, sha256_hex};
use sessora_core::{SCHEMA_VERSION, VERSION};

use crate::helpers::sql_err;

fn copy_agent_settings(source: &str, destination: &str) -> Result<bool> {
    match fs::symlink_metadata(format!("{source}/agent-settings.json")) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(err) => return Err(SessoraError::new("IO", err.to_string())),
        Ok(_) => {}
    }
    let policy = AgentSettings::new(source)?.snapshot();
    let path = format!("{destination}/agent-settings.json");
    fs::write(&path, serde_json::to_string_pretty(&policy).unwrap() + "\n")
        .and_then(|_| fs::set_permissions(path, fs::Permissions::from_mode(0o600)))
        .map_err(|err| SessoraError::new("IO", err.to_string()))?;
    Ok(true)
}

fn sqlite_backup(src_path: &str, dst_path: &str) -> Result<(i64, String)> {
    let src = Connection::open_with_flags(src_path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(sql_err)?;
    let check: String = src
        .query_row("PRAGMA quick_check", [], |r| r.get(0))
        .map_err(sql_err)?;
    let uv: i64 = src
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .map_err(sql_err)?;
    let mut dst = Connection::open(dst_path).map_err(sql_err)?;
    {
        let backup = Backup::new(&src, &mut dst).map_err(sql_err)?;
        backup
            .run_to_completion(64, Duration::from_millis(5), None)
            .map_err(sql_err)?;
    }
    drop(dst);
    let _ = fs::set_permissions(dst_path, fs::Permissions::from_mode(0o600));
    Ok((uv, check))
}

pub fn create_backup(home: Option<&str>, out: &str) -> Result<Value> {
    let p = paths(home);
    let destination = resolve_abs(Path::new(out)).to_string_lossy().into_owned();
    demand!(
        !Path::new(&destination).exists(),
        "ALREADY_EXISTS",
        "Backup destination already exists"
    );
    let temporary = format!("{destination}.partial-{}", process::id());
    fs::create_dir_all(&temporary)
        .map_err(|e| SessoraError::new("IO", format!("Failed creating backup dir: {e}")))?;
    let _ = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o700));

    let res = (|| -> Result<Value> {
        let (schema, _) = sqlite_backup(&p.db, &format!("{temporary}/sessora.db"))?;
        let config = read_config(home)?;
        let config_str = serde_json::to_string_pretty(&config).unwrap() + "\n";
        let cfg_path = format!("{temporary}/config.json");
        fs::write(&cfg_path, &config_str).map_err(|e| SessoraError::new("IO", e.to_string()))?;
        let _ = fs::set_permissions(&cfg_path, fs::Permissions::from_mode(0o600));
        let agent_settings = copy_agent_settings(&p.home, &temporary)?;

        let coord_src = format!("{}/coordination.db", p.home);
        let coordination_schema = if Path::new(&coord_src).exists() {
            let (uv, _) = sqlite_backup(&coord_src, &format!("{temporary}/coordination.db"))?;
            Some(uv)
        } else {
            None
        };

        let msg_src = format!("{}/messages.db", p.home);
        let messaging = Path::new(&msg_src).exists();
        if messaging {
            let _ = sqlite_backup(&msg_src, &format!("{temporary}/messages.db"))?;
        }

        let compact_cfg = serde_json::to_string(&config).unwrap_or_default();
        let manifest = json!({
            "agent_settings": agent_settings,
            "messaging": messaging,
            "version": VERSION,
            "schema": schema,
            "coordination_schema": coordination_schema,
            "created_at": now_iso(),
            "kind": "sessora-index",
            "credentials_included": false,
            "config_hash": sha256_hex(compact_cfg.as_bytes()),
        });
        let m_path = format!("{temporary}/manifest.json");
        fs::write(&m_path, serde_json::to_string_pretty(&manifest).unwrap() + "\n")
            .map_err(|e| SessoraError::new("IO", e.to_string()))?;
        let _ = fs::set_permissions(&m_path, fs::Permissions::from_mode(0o600));
        fs::rename(&temporary, &destination).map_err(|e| SessoraError::new("IO", e.to_string()))?;

        let mut out_map = manifest.as_object().cloned().unwrap_or_default();
        out_map.insert("path".into(), Value::String(destination));
        Ok(Value::Object(out_map))
    })();

    if res.is_err() {
        let _ = fs::remove_dir_all(&temporary);
    }
    res
}

pub fn restore_backup(from: &str, home: Option<&str>) -> Result<Value> {
    let destination = paths(home).home;
    let source = resolve_abs(Path::new(from)).to_string_lossy().into_owned();
    demand!(
        !Path::new(&destination).exists(),
        "ALREADY_EXISTS",
        "Restore requires a new home directory; keep the existing running home intact"
    );
    let manifest_raw = fs::read_to_string(format!("{source}/manifest.json"))
        .map_err(|e| SessoraError::new("BACKUP_CORRUPT", e.to_string()))?;
    let manifest: Value = serde_json::from_str(&manifest_raw)
        .map_err(|e| SessoraError::new("BACKUP_CORRUPT", e.to_string()))?;
    let schema = manifest["schema"].as_i64().unwrap_or(-1);
    demand!(
        manifest["kind"].as_str() == Some("sessora-index") && schema >= 1 && schema <= SCHEMA_VERSION,
        "SCHEMA_UNSUPPORTED",
        "Unsupported backup schema"
    );
    let cfg_raw = fs::read_to_string(format!("{source}/config.json"))
        .map_err(|e| SessoraError::new("BACKUP_CORRUPT", e.to_string()))?;
    let cfg_val: Value = serde_json::from_str(&cfg_raw)
        .map_err(|e| SessoraError::new("BACKUP_CORRUPT", e.to_string()))?;
    let cfg_typed: Config = serde_json::from_str(&cfg_raw)
        .map_err(|e| SessoraError::new("BACKUP_CORRUPT", e.to_string()))?;
    let hash_val = sha256_hex(serde_json::to_string(&cfg_val).unwrap_or_default().as_bytes());
    let hash_typed = sha256_hex(serde_json::to_string(&cfg_typed).unwrap_or_default().as_bytes());
    let expected = manifest["config_hash"].as_str().unwrap_or("");
    demand!(
        expected == hash_typed || expected == hash_val,
        "BACKUP_CORRUPT",
        "Backup config checksum differs"
    );

    let parent = Path::new(&destination)
        .parent()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| "/tmp".to_string());
    let temporary = format!("{parent}/.sessora-restore-{}", process::id());
    let mut created = false;

    let res = (|| -> Result<Value> {
        fs::create_dir_all(&temporary).map_err(|e| SessoraError::new("IO", e.to_string()))?;
        let _ = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o700));
        created = true;

        let (uv, qc) = sqlite_backup(&format!("{source}/sessora.db"), &format!("{temporary}/sessora.db"))?;
        demand!(qc == "ok", "BACKUP_CORRUPT", "Backup integrity check failed");
        demand!(uv == schema, "BACKUP_CORRUPT", "Backup schema does not match its manifest");

        if let Some(coord_schema) = manifest["coordination_schema"].as_i64() {
            demand!(coord_schema <= 3, "SCHEMA_UNSUPPORTED", "Unsupported coordination backup schema");
            let (c_uv, c_qc) = sqlite_backup(
                &format!("{source}/coordination.db"),
                &format!("{temporary}/coordination.db"),
            )?;
            demand!(
                c_qc == "ok" && c_uv == coord_schema,
                "BACKUP_CORRUPT",
                "Invalid coordination backup"
            );
        }
        if manifest["messaging"].as_bool() == Some(true) {
            let (_, m_qc) = sqlite_backup(
                &format!("{source}/messages.db"),
                &format!("{temporary}/messages.db"),
            )?;
            demand!(m_qc == "ok", "BACKUP_CORRUPT", "Invalid message backup");
        }
        let dst_cfg = format!("{temporary}/config.json");
        fs::write(&dst_cfg, serde_json::to_string_pretty(&cfg_val).unwrap() + "\n")
            .map_err(|e| SessoraError::new("IO", e.to_string()))?;
        let _ = fs::set_permissions(&dst_cfg, fs::Permissions::from_mode(0o600));
        read_config(Some(&temporary))?;
        let agent_settings = copy_agent_settings(&source, &temporary)?;
        demand!(manifest["agent_settings"].as_bool() != Some(true) || agent_settings,
            "BACKUP_CORRUPT", "Missing Agent settings in backup");
        initialize(Some(&temporary))?;
        fs::rename(&temporary, &destination).map_err(|e| SessoraError::new("IO", e.to_string()))?;
        created = false;
        Ok(json!({
            "home": destination,
            "schema": schema,
            "restored_at": now_iso(),
            "note": "New local authorization key generated. Reinstall MCP clients with the restored home."
        }))
    })();

    if created {
        let _ = fs::remove_dir_all(&temporary);
    }
    res
}
