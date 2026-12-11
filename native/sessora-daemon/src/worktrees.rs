use std::collections::HashMap;
use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use sessora_core::demand;
use sessora_core::error::{Result, SessoraError};
use sessora_core::types::Scope;
use sessora_core::util::{canonical_fallback, within};
use sessora_store::StorePool;

use crate::live_registry::LiveRegistry;

fn git(cwd: &str, args: &[&str]) -> std::result::Result<String, String> {
    let mut cmd = Command::new("git");
    cmd.args(["--no-optional-locks", "-C", cwd]).args(args);
    cmd.env("GIT_OPTIONAL_LOCKS", "0");
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    for key in ["GIT_DIR", "GIT_WORK_TREE", "GIT_COMMON_DIR", "GIT_INDEX_FILE"] {
        cmd.env_remove(key);
    }
    let output = cmd.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
}

pub struct WorktreeDiscovery {
    store: Arc<StorePool>,
    live: Arc<Mutex<LiveRegistry>>,
    checked: Mutex<HashMap<String, Instant>>,
    stopped: AtomicBool,
}

impl WorktreeDiscovery {
    pub fn new(store: Arc<StorePool>, live: Arc<Mutex<LiveRegistry>>) -> Self {
        Self {
            store,
            live,
            checked: Mutex::new(HashMap::new()),
            stopped: AtomicBool::new(false),
        }
    }

    pub fn stop(&self) {
        self.stopped.store(true, Ordering::Relaxed);
    }

    pub fn refresh(&self, project: &Value, apply: bool, force: bool) -> Result<Value> {
        let pid = project["id"].as_str().unwrap_or_default().to_string();
        if !force {
            if let Ok(guard) = self.checked.lock() {
                if let Some(last) = guard.get(&pid) {
                    if last.elapsed() < Duration::from_secs(60) {
                        return Ok(json!({ "project_id": pid, "cached": true }));
                    }
                }
            }
        }
        if apply {
            if let Ok(mut guard) = self.checked.lock() {
                guard.insert(pid.clone(), Instant::now());
            }
        }

        let roots_raw = project["allowed_roots_json"].as_str().unwrap_or("[]");
        let registered_roots: Vec<String> = serde_json::from_str(roots_raw).unwrap_or_default();
        let mut root_found: Option<String> = None;
        let mut common_found: Option<String> = None;
        for path in registered_roots {
            if let Ok(r) = std::fs::canonicalize(&path) {
                let r_str = r.to_string_lossy().into_owned();
                if let Ok(out) = git(&r_str, &["rev-parse", "--path-format=absolute", "--git-common-dir"]) {
                    let common_str = canonical_fallback(Path::new(&out))
                        .to_string_lossy()
                        .into_owned();
                    root_found = Some(r_str);
                    common_found = Some(common_str);
                    break;
                }
            }
        }
        let (Some(root), Some(common)) = (root_found, common_found) else {
            return Ok(json!({ "project_id": pid, "git": false, "roots": [] }));
        };
        if let Some(existing_common) = project["repo_common_dir"].as_str() {
            demand!(
                existing_common == common,
                "REPO_CHANGED",
                "Registered root now points to a different Git repository"
            );
        }
        let wt_out = git(&root, &["worktree", "list", "--porcelain", "-z"])
            .map_err(|e| SessoraError::new("GIT_ERROR", e))?;
        let paths: Vec<String> = wt_out
            .split('\0')
            .filter_map(|line| line.strip_prefix("worktree ").map(str::to_string))
            .collect();
        demand!(
            paths.len() <= 64,
            "TOO_MANY_WORKTREES",
            "Automatic discovery supports up to 64 worktrees per repository"
        );

        let catalog = self.live.lock().map(|g| g.catalog.clone()).unwrap_or_default();
        let mut registered: Vec<(String, String)> = Vec::new();
        for p in &catalog {
            let p_id = p["id"].as_str().unwrap_or_default().to_string();
            let parsed: Vec<String> = serde_json::from_str(
                p["allowed_roots_json"].as_str().unwrap_or("[]"),
            )
            .unwrap_or_default();
            for r in parsed {
                registered.push((r, p_id.clone()));
            }
        }
        registered.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.1.cmp(&b.1)));

        let mut roots = Vec::new();
        let mut skipped = Vec::new();
        for wt_path in paths {
            if self.stopped.load(Ordering::Relaxed) {
                break;
            }
            let Ok(actual) = std::fs::canonicalize(&wt_path) else {
                continue;
            };
            let actual_str = actual.to_string_lossy().into_owned();
            let Ok(repo_raw) = git(&actual_str, &["rev-parse", "--path-format=absolute", "--git-common-dir"]) else {
                continue;
            };
            let repo = canonical_fallback(Path::new(&repo_raw))
                .to_string_lossy()
                .into_owned();
            if repo != common {
                continue;
            }
            if let Some((_, owner_id)) = registered.iter().find(|(r, _)| within(r, &actual_str)) {
                if owner_id != &pid {
                    skipped.push(actual_str);
                    continue;
                }
            }
            roots.push(actual_str);
        }

        if apply && !self.stopped.load(Ordering::Relaxed) {
            let scope = Scope::admin_scope();
            self.store.call(
                false,
                "project.auto-roots",
                &json!({ "project_id": pid, "common_dir": common, "roots": roots }),
                &scope,
            )?;
            let updated_cat = self.store.call(true, "project.list", &json!({}), &scope)?;
            if let (Ok(mut guard), Some(arr)) = (self.live.lock(), updated_cat.as_array()) {
                guard.set_catalog(arr.clone());
            }
        }

        Ok(json!({
            "project_id": pid,
            "git": true,
            "common_dir": common,
            "roots": roots,
            "skipped": skipped,
            "applied": apply,
        }))
    }

    pub fn resolve_unknown(&self, cwd: &str) {
        if !Path::new(cwd).is_absolute() {
            return;
        }
        let Ok(common_raw) = git(cwd, &["rev-parse", "--path-format=absolute", "--git-common-dir"]) else {
            return;
        };
        let common = canonical_fallback(Path::new(&common_raw))
            .to_string_lossy()
            .into_owned();
        let catalog = self.live.lock().map(|g| g.catalog.clone()).unwrap_or_default();
        for p in &catalog {
            if self.stopped.load(Ordering::Relaxed) {
                break;
            }
            let _ = self.refresh(p, true, false);
        }
        let updated = self.live.lock().map(|g| g.catalog.clone()).unwrap_or_default();
        let matches: Vec<&Value> = updated
            .iter()
            .filter(|p| p["repo_common_dir"].as_str() == Some(&common))
            .collect();
        if matches.len() == 1 {
            let _ = self.refresh(matches[0], true, true);
        }
    }
}
