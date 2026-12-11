use std::collections::{HashMap, HashSet};
use std::path::Path;

use serde_json::{json, Value};

use sessora_core::demand;
use sessora_core::error::{Result, SessoraError};
use sessora_core::types::Scope;
use sessora_core::util::{canonical_fallback, id, now_ms, within};

#[derive(Debug, Clone)]
pub struct RunState {
    pub id: String,
    pub project_id: String,
    pub workspace: String,
    pub harness: String,
    pub session_id: String,
    pub label: String,
    pub identity: String,
    pub objective: String,
    pub phase: String,
    pub paths: Vec<String>,
    pub active_tools: HashMap<String, Vec<String>>,
    pub created_at: i64,
    pub seen_at: i64,
    pub phase_updated_at: i64,
    pub context_delivered_at: Option<i64>,
    pub history_cursor: Option<String>,
    pub activity_hash: Option<String>,
}

pub struct LiveRegistry {
    pub epoch: String,
    pub runs: HashMap<String, RunState>,
    pub catalog: Vec<Value>,
    pub protected_roots: Vec<String>,
}

impl LiveRegistry {
    pub fn new(catalog: Vec<Value>, source_roots: Vec<String>) -> Self {
        let protected_roots = source_roots
            .into_iter()
            .map(|r| {
                canonical_fallback(Path::new(&r))
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        Self {
            epoch: id("epoch"),
            runs: HashMap::new(),
            catalog,
            protected_roots,
        }
    }

    pub fn set_catalog(&mut self, catalog: Vec<Value>) {
        self.catalog = catalog;
    }

    fn roots(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for p in &self.catalog {
            let pid = p["id"].as_str().unwrap_or_default().to_string();
            let raw = p["allowed_roots_json"].as_str().unwrap_or("[]");
            let parsed: Vec<String> = serde_json::from_str(raw).unwrap_or_default();
            for root in parsed {
                out.push((root, pid.clone()));
            }
        }
        out.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.1.cmp(&b.1)));
        out
    }

    fn resolve_project(&self, p: &Value, scope: &Scope, require_workspace: bool) -> Result<(String, Option<String>)> {
        let mut project = p
            .get("project_id")
            .and_then(|v| v.as_str())
            .or(scope.project_id.as_deref())
            .map(str::to_string);
        let mut workspace: Option<String> = None;

        if let Some(cwd_raw) = p.get("cwd").and_then(|v| v.as_str()) {
            let cwd = canonical_fallback(Path::new(cwd_raw))
                .to_string_lossy()
                .into_owned();
            let matched = self
                .roots()
                .into_iter()
                .find(|(root, _)| within(root, &cwd))
                .map(|(_, pid)| pid)
                .ok_or_else(|| SessoraError::new("PROJECT_UNKNOWN", "Directory has no registered project"))?;
            if let Some(existing) = &project {
                demand!(existing == &matched, "PROJECT_MISMATCH", "Directory belongs to another project");
            }
            project = Some(matched);
            workspace = Some(cwd);
        }

        let pid = project.ok_or_else(|| SessoraError::new("PROJECT_REQUIRED", "Specify project_id or cwd"))?;
        demand!(
            scope.is_admin() || scope.is_all() || scope.project_id.as_deref() == Some(&pid),
            "FORBIDDEN",
            "Project is outside this installation scope"
        );
        if require_workspace {
            demand!(workspace.is_some(), "INVALID_PARAMS", "Joining requires the conversation cwd");
        }
        Ok((pid, workspace))
    }

    fn canonical(&self, workspace: &str, input: &str) -> Option<String> {
        let p = Path::new(input);
        let target = if p.is_absolute() {
            sessora_core::util::normalize_lexical(p)
        } else {
            sessora_core::util::normalize_lexical(&Path::new(workspace).join(p))
        };
        let actual = std::fs::canonicalize(&target).unwrap_or_else(|_| {
            if let (Some(parent), Some(name)) = (target.parent(), target.file_name()) {
                if let Ok(canon_parent) = std::fs::canonicalize(parent) {
                    return canon_parent.join(name);
                }
            }
            target
        });
        let actual_str = actual.to_string_lossy().into_owned();
        if !within(workspace, &actual_str) {
            return None;
        }
        if self.protected_roots.iter().any(|r| within(r, &actual_str)) {
            return None;
        }
        Some(actual_str)
    }

    fn prune(&mut self, now: i64) {
        self.runs.retain(|_, r| now - r.seen_at <= 30 * 60_000);
    }

    pub fn join(&mut self, p: &Value, scope: &Scope) -> Result<Value> {
        let now = now_ms();
        self.prune(now);
        let (project_id, workspace_opt) = self.resolve_project(p, scope, true)?;
        let workspace = workspace_opt.unwrap_or_default();
        let harness = p["harness"].as_str().unwrap_or("cli").to_string();
        let session_id = p["session_id"].as_str().unwrap_or_default().to_string();
        let resume = p.get("resume").and_then(|v| v.as_bool()) == Some(true);
        let objective = p.get("objective").and_then(|v| v.as_str()).map(str::to_string);

        if resume {
            for existing in self.runs.values_mut() {
                if existing.project_id == project_id
                    && existing.workspace == workspace
                    && existing.harness == harness
                    && existing.session_id == session_id
                {
                    existing.seen_at = now;
                    if let Some(obj) = objective {
                        existing.objective = obj;
                    }
                    return Ok(json!({
                        "run_id": existing.id,
                        "project_id": project_id,
                        "workspace": existing.workspace,
                        "epoch": self.epoch,
                        "enforcement": "advisory",
                        "identity": existing.identity,
                    }));
                }
            }
        }

        let run_id = id("run");
        let identity = p
            .get("identity")
            .and_then(|v| v.as_str())
            .unwrap_or("self_reported")
            .to_string();
        let label = p
            .get("label")
            .and_then(|v| v.as_str())
            .unwrap_or(&harness)
            .to_string();
        self.runs.insert(
            run_id.clone(),
            RunState {
                id: run_id.clone(),
                project_id: project_id.clone(),
                workspace: workspace.clone(),
                harness,
                session_id,
                label,
                identity: identity.clone(),
                objective: objective.unwrap_or_default(),
                phase: "idle".into(),
                paths: Vec::new(),
                active_tools: HashMap::new(),
                created_at: now,
                seen_at: now,
                phase_updated_at: now,
                context_delivered_at: None,
                history_cursor: None,
                activity_hash: None,
            },
        );
        Ok(json!({
            "run_id": run_id,
            "project_id": project_id,
            "workspace": workspace,
            "epoch": self.epoch,
            "enforcement": "advisory",
            "identity": identity,
        }))
    }

    pub fn report(&mut self, p: &Value) -> Result<Value> {
        let run_id = p["run_id"].as_str().unwrap_or("");
        let now = now_ms();
        let run = self
            .runs
            .get_mut(run_id)
            .ok_or_else(|| SessoraError::new("RUN_STALE", "Session window is no longer active; rejoin before continuing"))?;
        if let Some(obj) = p.get("objective").and_then(|v| v.as_str()) {
            run.objective = obj.to_string();
        }
        if let Some(ph) = p.get("phase").and_then(|v| v.as_str()) {
            run.phase = ph.to_string();
            run.phase_updated_at = now;
        }
        let ws = run.workspace.clone();
        if let Some(arr) = p.get("paths").and_then(|v| v.as_array()) {
            let mut norm = Vec::new();
            for item in arr {
                if let Some(s) = item.as_str() {
                    // Canonicalize via &self after reading fields? Split carefully below.
                    norm.push(s.to_string());
                }
            }
            let _ = self.runs.get_mut(run_id);
            let mut normalized = Vec::new();
            for s in norm {
                if let Some(c) = self.canonical(&ws, &s) {
                    normalized.push(c);
                }
            }
            if let Some(r) = self.runs.get_mut(run_id) {
                r.paths = normalized;
                r.seen_at = now;
            }
        } else {
            run.seen_at = now;
        }
        Ok(json!({ "run_id": run_id, "updated": true }))
    }

    pub fn leave(&mut self, run_id: &str) -> Value {
        let left = self.runs.remove(run_id).is_some();
        json!({ "run_id": run_id, "left": left })
    }

    pub fn context(&mut self, p: &Value) -> Result<Value> {
        let run_id = p["run_id"].as_str().unwrap_or("");
        let now = now_ms();
        let run = self
            .runs
            .get_mut(run_id)
            .ok_or_else(|| SessoraError::new("RUN_STALE", "Session window is no longer active; rejoin before continuing"))?;
        run.seen_at = now;
        if let Some(next_c) = p.get("next_cursor") {
            if !next_c.is_null() {
                let prev_c = p.get("previous_cursor").and_then(|v| v.as_str());
                let prev_h = p.get("previous_activity_hash").and_then(|v| v.as_str());
                if run.history_cursor.as_deref() == prev_c && run.activity_hash.as_deref() == prev_h {
                    run.history_cursor = next_c.as_str().map(str::to_string);
                    run.activity_hash = p.get("activity_hash").and_then(|v| v.as_str()).map(str::to_string);
                    run.context_delivered_at = Some(now);
                }
            }
        }
        Ok(json!({
            "cursor": run.history_cursor,
            "activity_hash": run.activity_hash,
            "seen_at": run.seen_at,
        }))
    }

    pub fn before_tool(&mut self, run_id: &str, tool_call_id: Option<&str>, paths: &[String]) -> Result<Value> {
        let now = now_ms();
        let (ws, pid) = {
            let run = self
                .runs
                .get(run_id)
                .ok_or_else(|| SessoraError::new("RUN_STALE", "Session window is no longer active; rejoin before continuing"))?;
            (run.workspace.clone(), run.project_id.clone())
        };
        let normalized: Vec<String> = paths
            .iter()
            .filter_map(|p| self.canonical(&ws, p))
            .collect();
        {
            let run = self.runs.get_mut(run_id).unwrap();
            run.seen_at = now;
            run.phase = "editing".into();
            run.phase_updated_at = now;
            run.paths = normalized.clone();
            if let Some(cid) = tool_call_id {
                if !normalized.is_empty() {
                    run.active_tools.insert(cid.to_string(), normalized.clone());
                }
            }
        }

        let mut advisory = Vec::new();
        for peer in self.runs.values() {
            if peer.id == run_id || peer.project_id != pid || now - peer.seen_at > 60_000 {
                continue;
            }
            for target in &normalized {
                if peer
                    .paths
                    .iter()
                    .any(|other| other == target || within(other, target) || within(target, other))
                {
                    advisory.push(json!({
                        "path": target,
                        "holder": peer.harness,
                        "session_id": peer.session_id,
                        "objective": peer.objective,
                    }));
                }
            }
        }
        Ok(json!({ "allow": true, "advisory": advisory }))
    }

    pub fn after_tool(&mut self, run_id: &str, tool_call_id: Option<&str>, pending: bool) -> Value {
        let now = now_ms();
        if let Some(run) = self.runs.get_mut(run_id) {
            run.seen_at = now;
            if !pending {
                if let Some(cid) = tool_call_id {
                    run.active_tools.remove(cid);
                }
                run.phase = "idle".into();
                run.phase_updated_at = now;
                if run.active_tools.is_empty() {
                    run.paths.clear();
                }
            }
        }
        json!({ "ok": true })
    }

    pub fn list(&mut self, p: &Value, scope: &Scope) -> Result<Value> {
        let now = now_ms();
        self.prune(now);
        let (project_id, _) = self.resolve_project(p, scope, false)?;
        let cap = p
            .get("limit")
            .and_then(|v| v.as_i64())
            .unwrap_or(50)
            .clamp(1, 100) as usize;
        let mut active: Vec<&RunState> = self
            .runs
            .values()
            .filter(|r| r.project_id == project_id)
            .collect();
        active.sort_by(|a, b| b.seen_at.cmp(&a.seen_at));

        let participants: Vec<Value> = active
            .iter()
            .take(cap)
            .map(|r| {
                json!({
                    "run_id": r.id,
                    "workspace": r.workspace,
                    "harness": r.harness,
                    "session_id": r.session_id,
                    "label": r.label,
                    "identity": r.identity,
                    "objective": r.objective,
                    "phase": r.phase,
                    "paths": r.paths,
                    "seen_at": r.seen_at,
                    "stale": now - r.seen_at > 45_000,
                    "phase_fresh": now - r.phase_updated_at <= 45_000,
                })
            })
            .collect();

        let mut touches = Vec::new();
        for r in &active {
            let state_str = if r.active_tools.is_empty() { "recent" } else { "active" };
            for path in &r.paths {
                touches.push(json!({
                    "path": path,
                    "state": state_str,
                    "run_id": r.id,
                    "harness": r.harness,
                    "session_id": r.session_id,
                }));
            }
        }
        let has_more_participants = active.len() > cap;
        let has_more_leases = touches.len() > 200;
        touches.truncate(200);

        Ok(json!({
            "project_id": project_id,
            "epoch": self.epoch,
            "participants": participants,
            "leases": touches,
            "has_more_participants": has_more_participants,
            "has_more_leases": has_more_leases,
            "enforcement": "advisory",
            "file_writes_outside_gateway": "not intercepted",
        }))
    }

    pub fn status_for(&mut self, project_id: &str, harness: &str) -> Value {
        let now = now_ms();
        self.prune(now);
        let matches: Vec<&RunState> = self
            .runs
            .values()
            .filter(|r| r.project_id == project_id && r.harness == harness && r.context_delivered_at.is_some())
            .collect();
        if matches.is_empty() {
            return json!({ "status": "not_connected", "active_windows": 0, "last_report_at": Value::Null });
        }
        let recent_count = matches.iter().filter(|r| now - r.seen_at <= 45_000).count();
        let last_seen = matches
            .iter()
            .filter_map(|r| r.context_delivered_at)
            .max()
            .unwrap_or(0);
        json!({
            "status": if recent_count > 0 { "connected" } else { "stale" },
            "active_windows": recent_count,
            "last_report_at": last_seen,
        })
    }

    pub fn active_session_ids(&mut self, project_id: &str, harness: &str) -> Vec<String> {
        let now = now_ms();
        self.prune(now);
        let mut set = HashSet::new();
        for r in self.runs.values() {
            if r.project_id == project_id && r.harness == harness && now - r.seen_at <= 45_000 {
                set.insert(r.session_id.clone());
            }
        }
        set.into_iter().collect()
    }
}
