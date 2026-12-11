use serde_json::{Map, Value};

use crate::demand;
use crate::config::SOURCE_HARNESSES;
use crate::error::{Result, SessoraError};

const RETIRED_PREFIXES: &[&str] = &[
    "collab.",
    "messages.",
    "shared.",
    "workspace.",
    "project.coordination.",
    "branch.",
];

const KNOWN_METHODS: &[&str] = &[
    "info",
    "db.metrics",
    "sessions.get",
    "sessions.exclude",
    "handoff.prepare",
    "project.create",
    "project.list",
    "project.add-root",
    "project.resolve",
    "project.context",
    "project.search",
    "project.updates",
    "project.worktrees",
    "project.sharing.get",
    "project.sharing.set",
    "sharing.default.get",
    "sharing.default.set",
    "sharing.check",
    "sharing.prepare",
    "sharing.receipts",
    "sharing.receipt.record",
    "integration.live",
    "integration.connect",
    "integration.open",
    "integration.status",
    "integration.overview",
    "integration.project",
    "agents.settings.get",
    "agents.settings.set",
    "activity.join",
    "activity.list",
    "activity.report",
    "activity.leave",
    "activity.context",
    "activity.before_tool",
    "activity.after_tool",
    "hook.codex",
    "hook.dsh",
    "ui.summary",
    "ui.start",
    "maintenance.cleanup",
    "sessions.groups",
    "sessions.list",
    "sessions.read",
    "sessions.search",
    "sources.list",
    "sources.discover",
    "sources.add",
    "sync.status",
    "ingest.refresh",
    "daemon.stop",
];

pub fn is_retired_method(method: &str) -> bool {
    RETIRED_PREFIXES.iter().any(|p| method.starts_with(p))
        || matches!(method, "handoff.send" | "integration.config")
}

pub fn check_key(val: Option<&Value>, name: &str) -> Result<Option<String>> {
    let Some(v) = val else { return Ok(None); };
    if v.is_null() {
        return Ok(None);
    }
    let s = v.as_str().ok_or_else(|| SessoraError::new("INVALID_PARAMS", format!("{name} must be a string")))?;
    demand!(!s.is_empty() && s.len() <= 512, "INVALID_PARAMS", format!("{name} length invalid"));
    Ok(Some(s.to_string()))
}

pub fn req_key(obj: &Map<String, Value>, name: &str) -> Result<String> {
    check_key(obj.get(name), name)?
        .ok_or_else(|| SessoraError::new("INVALID_PARAMS", format!("{name} is required")))
}

pub fn opt_str(obj: &Map<String, Value>, name: &str, min: usize, max: usize) -> Result<Option<String>> {
    let Some(v) = obj.get(name) else { return Ok(None); };
    if v.is_null() {
        return Ok(None);
    }
    let s = v.as_str().ok_or_else(|| SessoraError::new("INVALID_PARAMS", format!("{name} must be a string")))?;
    let len = s.chars().count();
    demand!(len >= min && len <= max, "INVALID_PARAMS", format!("{name} out of length range"));
    Ok(Some(s.to_string()))
}

pub fn opt_bool(obj: &Map<String, Value>, name: &str) -> Result<Option<bool>> {
    let Some(v) = obj.get(name) else { return Ok(None); };
    if v.is_null() {
        return Ok(None);
    }
    v.as_bool()
        .map(Some)
        .ok_or_else(|| SessoraError::new("INVALID_PARAMS", format!("{name} must be boolean")))
}

pub fn opt_int(obj: &Map<String, Value>, name: &str, min: i64, max: i64) -> Result<Option<i64>> {
    let Some(v) = obj.get(name) else { return Ok(None); };
    if v.is_null() {
        return Ok(None);
    }
    let n = v.as_i64().ok_or_else(|| SessoraError::new("INVALID_PARAMS", format!("{name} must be integer")))?;
    demand!(n >= min && n <= max, "INVALID_PARAMS", format!("{name} out of range"));
    Ok(Some(n))
}

pub fn check_enum(val: Option<&str>, allowed: &[&str], name: &str) -> Result<()> {
    if let Some(s) = val {
        demand!(allowed.contains(&s), "INVALID_PARAMS", format!("Invalid {name}: {s}"));
    }
    Ok(())
}

pub fn validate_rpc_method(method: &str, input: &Value) -> Result<Value> {
    if is_retired_method(method) {
        return Err(SessoraError::new(
            "FEATURE_RETIRED",
            "Sessora 仅提供会话共享，请回到原客户端继续工作。",
        ));
    }
    if !KNOWN_METHODS.contains(&method) {
        return Err(SessoraError::new("METHOD_NOT_FOUND", "Method not found"));
    }
    let obj = match input {
        Value::Null => Map::new(),
        Value::Object(m) => m.clone(),
        _ => return Err(SessoraError::new("INVALID_PARAMS", "Params must be an object")),
    };

    match method {
        "agents.settings.get" => {
            demand!(obj.is_empty(), "INVALID_PARAMS", "Agent settings query takes no options");
        }
        "agents.settings.set" => {
            demand!(obj.keys().all(|k| ["harness", "collect", "share", "base_revision"].contains(&k.as_str())), "INVALID_PARAMS", "Unknown Agent setting");
            let kind = req_key(&obj, "harness")?;
            check_enum(Some(&kind), crate::agent_settings::AGENT_HARNESSES, "harness")?;
            demand!(obj.contains_key("collect") || obj.contains_key("share"), "INVALID_PARAMS", "Specify an Agent setting");
            for key in ["collect", "share"] { if let Some(value) = obj.get(key) { demand!(value.is_boolean(), "INVALID_PARAMS", "Agent switches must be boolean"); } }
            opt_int(&obj, "base_revision", 0, 9_007_199_254_740_991)?.ok_or_else(|| SessoraError::new("INVALID_PARAMS", "base_revision is required"))?;
        }
        "sessions.get" => {
            req_key(&obj, "uid")?;
        }
        "sources.discover" => {
            demand!(obj.is_empty(), "INVALID_PARAMS", "Source discovery takes no options");
        }
        "sources.add" => {
            demand!(obj.len() == 2, "INVALID_PARAMS", "Specify the tool and its history directory");
            let harness = req_key(&obj, "harness")?;
            check_enum(Some(&harness), SOURCE_HARNESSES, "harness")?;
            opt_str(&obj, "root_path", 1, 4096)?
                .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "root_path is required"))?;
        }
        "sessions.exclude" => {
            req_key(&obj, "uid")?;
            demand!(obj.get("excluded").and_then(|v| v.as_bool()).is_some(), "INVALID_PARAMS", "excluded boolean required");
        }
        "handoff.prepare" => {
            req_key(&obj, "uid")?;
        }
        "project.create" => {
            check_key(obj.get("id"), "id")?;
            let root = opt_str(&obj, "root", 1, 4096)?
                .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "root is required"))?;
            let _ = root;
            check_key(obj.get("name"), "name")?;
        }
        "project.add-root" => {
            req_key(&obj, "project_id")?;
            opt_str(&obj, "root", 1, 4096)?
                .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "root is required"))?;
        }
        "project.resolve" | "project.sharing.get" => {
            check_key(obj.get("project_id"), "project_id")?;
            opt_str(&obj, "cwd", 1, 4096)?;
        }
        "project.context" => {
            check_key(obj.get("project_id"), "project_id")?;
            opt_str(&obj, "cwd", 1, 4096)?;
            opt_int(&obj, "max_chars", 512, 48000)?;
        }
        "project.search" => {
            check_key(obj.get("project_id"), "project_id")?;
            opt_str(&obj, "cwd", 1, 4096)?;
            check_key(obj.get("uid"), "uid")?;
            validate_search(&obj)?;
        }
        "project.updates" => {
            check_key(obj.get("project_id"), "project_id")?;
            opt_str(&obj, "cwd", 1, 4096)?;
            opt_int(&obj, "limit", 1, 100)?;
            opt_str(&obj, "cursor", 0, 4096)?;
            opt_int(&obj, "max_chars", 512, 48000)?;
        }
        "project.sharing.set" => {
            check_key(obj.get("project_id"), "project_id")?;
            opt_str(&obj, "cwd", 1, 4096)?;
            if let Some(en) = obj.get("enabled") {
                demand!(en.is_boolean() || en.is_null(), "INVALID_PARAMS", "enabled must be boolean or null");
            } else {
                return Err(SessoraError::new("INVALID_PARAMS", "enabled is required"));
            }
            opt_int(&obj, "base_revision", 0, i64::MAX)?
                .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "base_revision is required"))?;
        }
        "sharing.default.set" => {
            demand!(obj.get("enabled").and_then(|v| v.as_bool()).is_some(), "INVALID_PARAMS", "enabled boolean required");
            opt_int(&obj, "base_revision", 0, i64::MAX)?
                .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "base_revision is required"))?;
        }
        "sharing.check" => {
            req_key(&obj, "run_id")?;
            opt_str(&obj, "adapter_version", 1, 64)?
                .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "adapter_version is required"))?;
        }
        "sharing.prepare" => {
            req_key(&obj, "run_id")?;
            opt_int(&obj, "revision", 0, i64::MAX)?
                .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "revision is required"))?;
            demand!(obj.get("provided").and_then(|v| v.as_bool()).is_some(), "INVALID_PARAMS", "provided boolean required");
        }
        "sharing.receipt.record" => {
            req_key(&obj, "project_id")?;
            let h = req_key(&obj, "harness")?;
            check_enum(Some(&h), &["codex", "dsh", "zcode", "claude", "claude-code", "antigravity"], "harness")?;
            req_key(&obj, "session_id")?;
            opt_int(&obj, "chars_sent", 0, i64::MAX)?
                .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "chars_sent required"))?;
        }
        "integration.live" => {
            req_key(&obj, "project_id")?;
            let h = req_key(&obj, "harness")?;
            check_enum(Some(&h), &["codex", "dsh", "antigravity"], "harness")?;
        }
        "integration.connect" => {
            req_key(&obj, "project_id")?;
            let h = opt_str(&obj, "harness", 1, 64)?.unwrap_or_else(|| "dsh".to_string());
            check_enum(Some(&h), &["codex", "dsh", "zcode", "claude", "claude-code", "antigravity"], "harness")?;
            if h == "dsh" {
                demand!(opt_int(&obj, "base_revision", 0, i64::MAX)?.is_some(), "INVALID_PARAMS", "DSH requires the current sharing revision");
            }
        }
        "integration.open" => {
            demand!(obj.len() == 1, "INVALID_PARAMS", "Specify the desktop tool");
            let h = req_key(&obj, "harness")?;
            check_enum(Some(&h), SOURCE_HARNESSES, "harness")?;
        }
        "integration.status" => {
            req_key(&obj, "project_id")?;
        }
        "integration.project" => {
            req_key(&obj, "project_id")?;
            let h = req_key(&obj, "harness")?;
            check_enum(Some(&h), &["codex", "dsh", "zcode", "claude", "claude-code", "antigravity"], "harness")?;
        }
        "activity.join" => {
            let h = req_key(&obj, "harness")?;
            check_enum(Some(&h), &["codex", "dsh", "zcode", "claude", "cli", "antigravity"], "harness")?;
            req_key(&obj, "session_id")?;
            opt_str(&obj, "objective", 0, 2000)?;
        }
        "activity.report" | "activity.leave" | "activity.context" | "activity.before_tool" | "activity.after_tool" => {
            req_key(&obj, "run_id")?;
        }
        "hook.codex" => {
            demand!(obj.get("input").and_then(|v| v.as_object()).is_some(), "INVALID_PARAMS", "hook input object required");
        }
        "hook.dsh" => {
            let event = req_key(&obj, "event")?;
            check_enum(Some(&event), &["context", "search", "read", "before_tool", "after_tool", "end", "heartbeat"], "event")?;
            if event == "heartbeat" {
                let runs = obj.get("run_ids").and_then(Value::as_array).ok_or_else(|| SessoraError::new("INVALID_PARAMS", "run_ids required"))?;
                demand!(runs.len() <= 100, "INVALID_PARAMS", "Too many DSH runs");
                for run in runs { check_key(Some(run), "run_id")?; }
            } else {
                req_key(&obj, "session_id")?;
                check_key(obj.get("project_id"), "project_id")?;
                demand!(opt_str(&obj, "cwd", 1, 4096)?.is_some(), "INVALID_PARAMS", "cwd required");
                opt_str(&obj, "objective", 0, 2000)?;
                if matches!(event.as_str(), "before_tool" | "after_tool") { req_key(&obj, "tool_call_id")?; }
                if event == "before_tool" { req_key(&obj, "tool_name")?; }
                if matches!(event.as_str(), "search" | "read") {
                    demand!(obj.get("args").is_some_and(Value::is_object), "INVALID_PARAMS", "Lookup arguments required");
                }
            }
        }
        "sessions.search" => {
            validate_search(&obj)?;
        }
        "sessions.list" => {
            opt_int(&obj, "limit", 1, 100)?;
            opt_str(&obj, "cursor", 0, 4096)?;
            if let Some(h) = opt_str(&obj, "harness", 1, 32)? {
                check_enum(Some(&h), &["codex", "dsh", "zcode", "claude", "antigravity"], "harness")?;
            }
            opt_str(&obj, "q", 0, 256)?;
        }
        "sessions.read" => {
            opt_int(&obj, "limit", 1, 100)?;
            opt_str(&obj, "cursor", 0, 4096)?;
            check_key(obj.get("uid"), "uid")?;
            check_key(obj.get("event_id"), "event_id")?;
            opt_int(&obj, "offset", 0, i64::MAX)?;
            opt_int(&obj, "max_chars", 512, 100_000)?;
        }
        "ui.start" => {
            opt_int(&obj, "port", 0, 65535)?;
        }
        _ => {}
    }

    Ok(Value::Object(obj))
}

fn validate_search(obj: &Map<String, Value>) -> Result<()> {
    let q = opt_str(obj, "q", 1, 256)?
        .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "q is required"))?;
    let _ = q;
    if let Some(h) = opt_str(obj, "harness", 1, 32)? {
        check_enum(Some(&h), &["codex", "dsh", "zcode", "claude", "antigravity"], "harness")?;
    }
    opt_int(obj, "limit", 1, 100)?;
    opt_int(obj, "max_chars", 512, 48000)?;
    Ok(())
}
