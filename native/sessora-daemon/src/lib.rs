pub mod client;
pub mod hooks;
pub mod ingestor;
pub mod installers;
pub mod live_registry;
pub mod update;
pub mod worktrees;

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{FileTypeExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixListener;
use tokio::sync::{watch, Mutex as AsyncMutex};

use sessora_core::config::{
    add_sources_to_config, discover_sources, initialize, initialize_for_user, paths, read_config,
    source_from_directory, user_home_dir,
};
use sessora_core::agent_settings::AgentSettings;
use sessora_core::demand;
use sessora_core::error::{Result, SessoraError};
use sessora_core::types::{Scope, Source};
use sessora_core::util::{now_ms, redact, verify_token};
use sessora_core::validation::validate_rpc_method;
use sessora_store::StorePool;
use sessora_ui::{start_ui, RpcHandler, UiServerHandle};

use crate::ingestor::Ingestor;
use crate::installers::{
    client_installation, dsh_installation, friendly_install_error, install_live, live_config, open_client_application,
    project_integration_config, ReceiverUsage,
};
use crate::live_registry::LiveRegistry;
use crate::worktrees::WorktreeDiscovery;

#[derive(Debug, Clone, Default)]
pub struct DaemonOptions {
    pub ui_port: Option<u16>,
    pub integration_user_home: Option<String>,
}

struct DaemonCtx {
    home: String,
    db_path: String,
    socket_path: String,
    lock_path: String,
    secret: String,
    options: DaemonOptions,
    store: Arc<StorePool>,
    ingest: Arc<Ingestor>,
    agents: Arc<AgentSettings>,
    live: Arc<Mutex<LiveRegistry>>,
    worktrees: Arc<WorktreeDiscovery>,
    usage: Arc<ReceiverUsage>,
    ui: AsyncMutex<Option<UiServerHandle>>,
    installing: AsyncMutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    source_changes: AsyncMutex<()>,
    overview_cache: AsyncMutex<Option<(i64, Value)>>,
    update_cache: AsyncMutex<Option<(i64, Value)>>,
    shutdown_tx: watch::Sender<bool>,
    stopped: AtomicBool,
}

fn read_only_methods() -> HashSet<&'static str> {
    [
        "info",
        "db.metrics",
        "handoff.prepare",
        "sessions.get",
        "project.list",
        "project.resolve",
        "project.context",
        "project.search",
        "project.updates",
        "project.sharing.get",
        "sharing.default.get",
        "sharing.receipts",
        "sharing.client.last",
        "sessions.groups",
        "sessions.list",
        "sessions.read",
        "sessions.search",
        "sources.list",
        "sync.status",
        "ui.summary",
    ]
    .into_iter()
    .collect()
}

fn acquire_lock(lock_dir: &str) -> Result<()> {
    let lock_path = Path::new(lock_dir);
    let pid_file = format!("{lock_dir}/pid");
    if let Err(e) = fs::create_dir(lock_path) {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            let stale = fs::read_to_string(&pid_file)
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
                .map(|pid| !pid_alive(pid))
                .unwrap_or(false);
            if stale {
                let _ = fs::remove_dir_all(lock_path);
                fs::create_dir(lock_path).map_err(|_| {
                    SessoraError::new("ALREADY_RUNNING", "Another Sessora daemon is already running for this home")
                })?;
            } else {
                return Err(SessoraError::new(
                    "ALREADY_RUNNING",
                    "Another Sessora daemon is already running for this home",
                ));
            }
        } else {
            return Err(SessoraError::new("IO", format!("Failed acquiring lock: {e}")));
        }
    }
    let _ = fs::set_permissions(lock_path, fs::Permissions::from_mode(0o700));
    let mut f = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(&pid_file)
        .map_err(|e| SessoraError::new("IO", e.to_string()))?;
    let _ = f.write_all(std::process::id().to_string().as_bytes());
    Ok(())
}

#[cfg(unix)]
fn pid_alive(pid: i32) -> bool {
    if pid <= 0 {
        return false;
    }
    extern "C" {
        fn kill(pid: i32, sig: i32) -> i32;
    }
    unsafe { kill(pid, 0) == 0 }
}

impl DaemonCtx {
    fn agent_status(&self) -> Value {
        let mut value = self.agents.snapshot();
        value["scope"] = json!("machine");
        value["source_counts"] = self.ingest.source_counts();
        value
    }

    async fn codex_receiver_status(&self, project_id: &str) -> Value {
        let in_mem = self.live.lock().unwrap().status_for(project_id, "codex");
        if in_mem["status"].as_str() != Some("not_connected") {
            return in_mem;
        }
        let last_rep = self
            .store
            .call(
                true,
                "sharing.client.last",
                &json!({ "harness": "codex", "project_id": project_id }),
                &Scope::admin_scope(),
            )
            .ok()
            .and_then(|v| v.get("last_report_at").cloned())
            .unwrap_or(Value::Null);
        if last_rep.is_null() {
            in_mem
        } else {
            json!({ "status": "stale", "active_windows": 0, "last_report_at": last_rep })
        }
    }

    async fn dsh_sharing(&self, project_id: &str) -> Result<Value> {
        let active_sessions = self.live.lock().unwrap().active_session_ids(project_id, "dsh");
        self.store.call(
            true,
            "project.sharing.get",
            &json!({ "project_id": project_id, "_activeSessions": active_sessions }),
            &Scope::admin_scope(),
        )
    }

    async fn integration_status(&self, project: &Value) -> Result<Value> {
        let pid = project["id"].as_str().unwrap_or("");
        let uh = self.options.integration_user_home.as_deref();
        let codex_inst = client_installation(&self.home, project, "codex", uh);
        let zcode_inst = client_installation(&self.home, project, "zcode", uh);
        let dsh_inst = dsh_installation(&self.home, uh);
        let cc_inst = client_installation(&self.home, project, "claude-code", uh);
        let claude_inst = client_installation(&self.home, project, "claude", uh);
        let agy_inst = client_installation(&self.home, project, "antigravity", uh);
        let codex_rec = self.codex_receiver_status(pid).await;
        let policy = self.dsh_sharing(pid).await?;

        let mut status = json!({
            "project_id": pid,
            "clients": {
                "codex": {
                    "harness": "codex",
                    "mode": "native_hooks",
                    "installation": codex_inst,
                    "receiver": codex_rec,
                    "activation": live_config(&self.home, project, "codex", uh)?["activation"],
                },
                "dsh": {
                    "harness": "dsh",
                    "mode": "native_plugin",
                    "installation": dsh_inst,
                    "receiver": policy["receiver"],
                    "enabled": policy["enabled"],
                    "revision": policy["revision"],
                },
                "zcode": {
                    "harness": "zcode",
                    "mode": "explicit_mcp",
                    "installation": zcode_inst,
                    "receiver": self.usage.status(pid, "zcode"),
                    "activation": live_config(&self.home, project, "zcode", uh)?["activation"],
                },
                "claude-code": {
                    "harness": "claude-code",
                    "mode": "explicit_mcp",
                    "installation": cc_inst,
                    "receiver": self.usage.status(pid, "claude-code"),
                    "activation": live_config(&self.home, project, "claude-code", uh)?["activation"],
                },
                "claude": {
                    "harness": "claude",
                    "mode": "explicit_mcp",
                    "installation": claude_inst,
                    "receiver": self.usage.status(pid, "claude"),
                    "activation": live_config(&self.home, project, "claude", uh)?["activation"],
                },
                "antigravity": {
                    "harness": "antigravity",
                    "mode": "explicit_mcp",
                    "installation": agy_inst,
                    "receiver": self.usage.status(pid, "antigravity"),
                    "activation": live_config(&self.home, project, "antigravity", uh)?["activation"],
                },
            }
        });
        for (kind, client) in status["clients"].as_object_mut().unwrap() { client["paused"] = json!(!self.agents.sharing(kind)); }
        Ok(status)
    }

    async fn integration_overview(&self) -> Result<Value> {
      loop {
        let revision = self.agents.revision();
        {
            let guard = self.overview_cache.lock().await;
            if let Some((at, ref val)) = *guard {
                if now_ms() - at < 15_000 && val["agent_settings_revision"].as_u64() == Some(revision) {
                    return Ok(val.clone());
                }
            }
        }
        let projects_val = self
            .store
            .call(true, "project.list", &json!({}), &Scope::admin_scope())?;
        let mut projects = Vec::new();
        if let Some(arr) = projects_val.as_array() {
            for p in arr {
                let pid = p["id"].as_str().unwrap_or("");
                match self.integration_status(p).await {
                    Ok(status) => {
                        let mut clients = serde_json::Map::new();
                        if let Some(cmap) = status["clients"].as_object() {
                            for (kind, item) in cmap {
                                let configured = item["installation"]["configured"].as_bool() == Some(true);
                                let dsh_ok = kind != "dsh" || item["enabled"].as_bool() != Some(false);
                                clients.insert(
                                    kind.clone(),
                                    json!({
                                        "saved": configured && dsh_ok && item["paused"].as_bool() != Some(true),
                                        "connected": item["paused"].as_bool() != Some(true) && item["receiver"]["status"].as_str() == Some("connected"),
                                        "paused": item["paused"],
                                    }),
                                );
                            }
                        }
                        projects.push(json!({ "project_id": pid, "clients": Value::Object(clients) }));
                    }
                    Err(_) => projects.push(json!({ "project_id": pid, "clients": {}, "error": true })),
                }
            }
        }
        if self.agents.revision() != revision { continue; }
        let val = json!({ "projects": projects, "agent_settings_revision": revision });
        *self.overview_cache.lock().await = Some((now_ms(), val.clone()));
        return Ok(val);
      }
    }

    async fn install_client(&self, project: &Value, harness: &str) -> Result<Value> {
        let cfg = live_config(&self.home, project, harness, self.options.integration_user_home.as_deref())?;
        let loc = cfg["location"].as_str().unwrap_or("").to_string();
        let lock = {
            let mut map = self.installing.lock().await;
            map.entry(loc)
                .or_insert_with(|| Arc::new(AsyncMutex::new(())))
                .clone()
        };
        let _guard = lock.lock().await;
        install_live(&cfg).map_err(|e| friendly_install_error(harness, e))
    }

    async fn register_sources(&self, candidates: Vec<Source>) -> Result<Value> {
        let _guard = self.source_changes.lock().await;
        let result = add_sources_to_config(&self.home, candidates)?;
        for source in &result.sources {
            let added = self.ingest.add_source(source)?;
            if added {
                let mut live = self.live.lock().unwrap();
                if !live.protected_roots.contains(&source.root_path) {
                    live.protected_roots.push(source.root_path.clone());
                }
            }
            self.ingest.refresh(Some(&source.id), false).await?;
        }
        Ok(json!({ "added": result.added, "sources": result.sources }))
    }

    fn dispatch<'a>(
        self: &'a Arc<Self>,
        method: &'a str,
        input: Value,
        scope: &'a Scope,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<Value>> + Send + 'a>> {
        Box::pin(async move {
        let params = validate_rpc_method(method, &input)?;
        if let Some(receiver) = &scope.receiver {
            demand!(self.agents.sharing(receiver), "AGENT_PAUSED", "此 Agent 的历史读取已暂停，请在「设置 → Agent 设置」中开启。");
        }
        if matches!(method, "agents.settings.get" | "agents.settings.set") {
            demand!(scope.is_admin(), "FORBIDDEN", "Operator scope required");
            if method == "agents.settings.set" {
                let _guard = self.source_changes.lock().await;
                self.agents.update(&params)?;
                *self.overview_cache.lock().await = None;
                self.ingest.apply_agent_settings().await;
                if params["collect"].as_bool() == Some(true) { self.ingest.refresh_agent(params["harness"].as_str().unwrap_or("")).await?; }
            }
            return Ok(self.agent_status());
        }
        if method == "hook.codex" {
            demand!(scope.is_admin(), "FORBIDDEN", "Operator scope required");
            if !self.agents.sharing("codex") { return Ok(json!({})); }
            let result = hooks::handle_codex_hook(
                &self.store,
                &self.live,
                &self.worktrees,
                &params["input"],
                params["project_id"].as_str(),
            );
            return if self.agents.sharing("codex") { result } else { Ok(json!({})) };
        }
        if method == "hook.dsh" {
            demand!(scope.is_admin(), "FORBIDDEN", "Operator scope required");
            return hooks::handle_dsh_hook(&self.store, &self.live, &self.worktrees, &self.agents, &params);
        }

        if method == "activity.join" {
            let target_pid = params["project_id"].as_str();
            demand!(
                scope.is_admin() || scope.is_all() || scope.project_id.as_deref() == target_pid,
                "FORBIDDEN",
                "Forbidden"
            );
            let res = self.live.lock().unwrap().join(&params, scope);
            return match res {
                Ok(v) => Ok(v),
                Err(e) if e.code == "PROJECT_UNKNOWN" && params["cwd"].is_string() => {
                    self.worktrees.resolve_unknown(params["cwd"].as_str().unwrap());
                    self.live.lock().unwrap().join(&params, scope)
                }
                Err(e) => Err(e),
            };
        }
        if method == "activity.list" {
            return self.live.lock().unwrap().list(&params, scope);
        }
        if method == "activity.report" {
            return self.live.lock().unwrap().report(&params);
        }
        if method == "activity.leave" {
            return Ok(self.live.lock().unwrap().leave(params["run_id"].as_str().unwrap_or("")));
        }
        if method == "activity.context" {
            let (run_meta, res) = {
                let mut g = self.live.lock().unwrap();
                let rid = params["run_id"].as_str().unwrap_or("");
                let r = g.runs.get(rid).map(|r| (r.harness.clone(), r.session_id.clone(), r.project_id.clone()));
                (r, g.context(&params)?)
            };
            if let Some((h, sid, pid)) = run_meta {
                if h == "codex" {
                    let _ = self.store.call(
                        false,
                        "sharing.client.report",
                        &json!({ "harness": "codex", "session_id": sid, "project_id": pid }),
                        &Scope::admin_scope(),
                    );
                }
            }
            return Ok(res);
        }
        if method == "activity.before_tool" {
            let paths: Vec<String> = params["paths"]
                .as_array()
                .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                .unwrap_or_default();
            return self.live.lock().unwrap().before_tool(
                params["run_id"].as_str().unwrap_or(""),
                params["tool_call_id"].as_str(),
                &paths,
            );
        }
        if method == "activity.after_tool" {
            return Ok(self.live.lock().unwrap().after_tool(
                params["run_id"].as_str().unwrap_or(""),
                params["tool_call_id"].as_str(),
                params["pending"].as_bool().unwrap_or(false),
            ));
        }

        if matches!(method, "sharing.check" | "sharing.prepare") {
            let (session_id, project_id, harness) = {
                let g = self.live.lock().unwrap();
                let rid = params["run_id"].as_str().unwrap_or("");
                let r = g.runs.get(rid).ok_or_else(|| {
                    SessoraError::new("RUN_STALE", "Session window is no longer active; rejoin before continuing")
                })?;
                (r.session_id.clone(), r.project_id.clone(), r.harness.clone())
            };
            demand!(harness == "dsh", "FORBIDDEN", "This history receiver is only available to DSH");
            if !self.agents.sharing("dsh") && method == "sharing.prepare" { return Ok(json!({ "accepted": false, "reason": "agent_paused" })); }
            let mut merged = params.as_object().cloned().unwrap_or_default();
            merged.insert("session_id".into(), Value::String(session_id));
            merged.insert("project_id".into(), Value::String(project_id));
            let mut result = self.store.call(false, method, &Value::Object(merged), scope)?;
            if !self.agents.sharing("dsh") {
                if method == "sharing.check" { result["enabled"] = json!(false); }
                else { result = json!({ "accepted": false, "reason": "agent_paused" }); }
            }
            return Ok(result);
        }

        if method == "sharing.receipt.record" {
            let pid = params["project_id"].as_str().unwrap_or("");
            demand!(
                scope.is_admin() || scope.is_all() || scope.project_id.as_deref() == Some(pid),
                "FORBIDDEN",
                "Forbidden"
            );
            return self.store.call(false, method, &params, scope);
        }

        if method == "project.sharing.get" {
            let project = self.store.call(true, "project.resolve", &params, scope)?;
            let mut res = self.dsh_sharing(project["id"].as_str().unwrap_or("")).await?;
            if scope.is_admin() {
                res.as_object_mut().unwrap().insert(
                    "installation".into(),
                    dsh_installation(&self.home, self.options.integration_user_home.as_deref()),
                );
            }
            return Ok(res);
        }

        if method == "project.sharing.set" {
            let mut res = self.store.call(false, method, &params, scope)?;
            *self.overview_cache.lock().await = None;
            if scope.is_admin() {
                res.as_object_mut().unwrap().insert(
                    "installation".into(),
                    dsh_installation(&self.home, self.options.integration_user_home.as_deref()),
                );
            }
            return Ok(res);
        }

        if method == "project.worktrees" {
            demand!(scope.is_admin(), "FORBIDDEN", "Operator scope required");
            let project = self.store.call(true, "project.resolve", &params, scope)?;
            let pid = project["id"].as_str().unwrap_or("");
            let row = self
                .live
                .lock()
                .unwrap()
                .catalog
                .iter()
                .find(|item| item["id"].as_str() == Some(pid))
                .cloned()
                .ok_or_else(|| SessoraError::new("NOT_FOUND", "Project not found"))?;
            return self
                .worktrees
                .refresh(&row, params["apply"].as_bool().unwrap_or(false), true);
        }

        if matches!(
            method,
            "ingest.refresh"
                | "sources.discover"
                | "sources.add"
                | "daemon.stop"
                | "ui.start"
                | "app.update.check"
                | "integration.project"
                | "integration.live"
                | "integration.open"
                | "integration.connect"
                | "integration.status"
                | "integration.overview"
        ) {
            demand!(scope.is_admin(), "FORBIDDEN", "Operator scope required");
            match method {
                "app.update.check" => {
                    let cached_only = params["cached_only"].as_bool().unwrap_or(false);
                    let force = params["force"].as_bool().unwrap_or(false);
                    {
                        let guard = self.update_cache.lock().await;
                        if let Some((at, ref val)) = *guard {
                            let ttl = if cached_only { 12 * 60 * 60 * 1000 } else { 60 * 1000 };
                            if (!force || cached_only) && now_ms() - at < ttl {
                                return Ok(val.clone());
                            }
                        }
                    }
                    if cached_only {
                        return Ok(update::idle_payload());
                    }
                    let res = update::check_latest_release().await?;
                    *self.update_cache.lock().await = Some((now_ms(), res.clone()));
                    return Ok(res);
                }
                "daemon.stop" => {
                    let me = self.clone();
                    tokio::spawn(async move {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                        me.trigger_shutdown().await;
                    });
                    return Ok(json!({ "stopping": true }));
                }
                "ingest.refresh" => {
                    return self
                        .ingest
                        .refresh(params["source_id"].as_str(), params["full"].as_bool().unwrap_or(false))
                        .await;
                }
                "sources.discover" | "sources.add" => {
                    let user_home = self.options.integration_user_home.clone().unwrap_or_else(user_home_dir);
                    if method == "sources.discover" {
                        return self.register_sources(discover_sources(&user_home)).await;
                    }
                    let source = source_from_directory(
                        &user_home,
                        params["harness"].as_str().unwrap_or_default(),
                        params["root_path"].as_str().unwrap_or_default(),
                    )?;
                    return self.register_sources(vec![source]).await;
                }
                "ui.start" => {
                    let mut guard = self.ui.lock().await;
                    if let Some(ref handle) = *guard {
                        return Ok(json!({ "url": handle.url, "origin": handle.origin }));
                    }
                    let ctx_for_ui = self.clone();
                    let rpc_handler: RpcHandler = Arc::new(move |m, p| {
                        let ctx2 = ctx_for_ui.clone();
                        Box::pin(async move {
                            let val = ctx2.dispatch(&m, p, &Scope::admin_scope()).await?;
                            let r_str = redact(&serde_json::to_string(&val).unwrap_or_else(|_| "null".into()));
                            Ok(serde_json::from_str(&r_str).unwrap_or(val))
                        })
                    });
                    let req_port = params["port"].as_u64().map(|n| n as u16).or_else(|| {
                        let canonical = paths(None).home == self.home;
                        if canonical { None } else { Some(0) }
                    });
                    let handle = start_ui(
                        rpc_handler,
                        req_port,
                        Some(self.secret.clone()),
                    )
                    .await?;
                    let out = json!({ "url": handle.url, "origin": handle.origin });
                    *guard = Some(handle);
                    return Ok(out);
                }
                "integration.status" => {
                    let proj = self.store.call(
                        true,
                        "project.resolve",
                        &json!({ "project_id": params["project_id"] }),
                        scope,
                    )?;
                    return self.integration_status(&proj).await;
                }
                "integration.overview" => return self.integration_overview().await,
                "integration.open" => {
                    open_client_application(params["harness"].as_str().unwrap_or_default()).await?;
                    return Ok(json!({}));
                }
                "integration.connect" => {
                    demand!(self.agents.sharing(params["harness"].as_str().unwrap_or("dsh")), "AGENT_PAUSED", "此 Agent 的历史读取已暂停，请先在「设置 → Agent 设置」中开启。");
                    let proj = self.store.call(
                        true,
                        "project.resolve",
                        &json!({ "project_id": params["project_id"] }),
                        scope,
                    )?;
                    let pid = proj["id"].as_str().unwrap_or("");
                    let harness = params["harness"].as_str().unwrap_or("dsh");
                    if harness != "dsh" {
                        let installed = self.install_client(&proj, harness).await?;
                        let status = self.integration_status(&proj).await?;
                        *self.overview_cache.lock().await = None;
                        let mut client_obj = status["clients"][harness].as_object().cloned().unwrap_or_default();
                        let changed = installed["changed"].as_bool() == Some(true);
                        let req_reload = changed
                            || if harness == "codex" {
                                client_obj.get("receiver").and_then(|r| r.get("last_report_at")).map_or(true, |v| v.is_null())
                            } else {
                                client_obj.get("receiver").and_then(|r| r.get("status")).and_then(|v| v.as_str()) != Some("connected")
                            };
                        let msg = match harness {
                            "codex" => {
                                if changed {
                                    "Codex 接入设置已更新。首次或设置变化时，请在 Codex 确认允许连接，再重新打开会话。"
                                } else if client_obj.get("receiver").and_then(|r| r.get("last_report_at")).map_or(false, |v| !v.is_null()) {
                                    "Codex 已接通，无需重复设置；回到同项目继续提问即可。"
                                } else {
                                    "Codex 接入设置已保存，等待首次连接。若尚未授权，请按 Codex 的提示确认后重新打开会话。"
                                }
                            }
                            "claude-code" => "Claude Code CLI 项目级 .mcp.json 已保存。进入项目目录重开 Claude Code 会话并允许本服务即可；建议将 .mcp.json 加入 .gitignore。",
                            "claude" => "Claude Desktop 项目读取配置已保存。首次完全退出并重新打开 Claude Desktop，在连接器中启用对应的 Sessora 服务，再让它读取本项目历史。",
                            "antigravity" => "Antigravity 官方只读插件（~/.gemini/config/plugins/sessora/）已保存。下一轮对话直接生效，可随时在扩展面板热开关；未改账号凭据与 config.json。",
                            _ => "ZCode 项目读取配置已保存。重载 MCP 或重新打开此项目会话后，可直接让它读取其他 Agent 的历史。",
                        };
                        client_obj.insert("project_id".into(), Value::String(pid.to_string()));
                        client_obj.insert(
                            "setup".into(),
                            json!({
                                "changed": changed,
                                "backup": installed.get("backup").cloned().unwrap_or(Value::Null),
                                "requires_reload": req_reload,
                                "message": msg,
                            }),
                        );
                        return Ok(Value::Object(client_obj));
                    }

                    let current = self.dsh_sharing(pid).await?;
                    let base_rev = params["base_revision"].as_i64().unwrap_or(-1);
                    demand!(
                        current["revision"].as_i64() == Some(base_rev),
                        "CONFLICT",
                        "项目设置已变化，请刷新后重新确认接入。"
                    );
                    let installed = self.install_client(&proj, "dsh").await?;
                    if let Err(mut err) = self.store.call(
                        false,
                        "project.sharing.set",
                        &json!({ "project_id": pid, "enabled": true, "base_revision": base_rev }),
                        scope,
                    ) {
                        if err.code == "CONFLICT" {
                            err.message = "DSH 接入配置已保存，但项目设置已在其他窗口更改。请刷新后重新确认。".into();
                        }
                        return Err(err);
                    }
                    let mut full_policy = self.dsh_sharing(pid).await?;
                    *self.overview_cache.lock().await = None;
                    let fp_obj = full_policy.as_object_mut().unwrap();
                    fp_obj.insert(
                        "installation".into(),
                        dsh_installation(&self.home, self.options.integration_user_home.as_deref()),
                    );
                    let connected = fp_obj.get("receiver").and_then(|r| r.get("status")).and_then(|v| v.as_str()) == Some("connected");
                    let running = fp_obj.get("receiver").and_then(|r| r.get("connected_sessions")).and_then(|v| v.as_i64()).unwrap_or(0) > 0;
                    fp_obj.insert(
                        "setup".into(),
                        json!({
                            "changed": installed["changed"],
                            "backup": installed.get("backup").cloned().unwrap_or(Value::Null),
                            "requires_reload": !running,
                            "message": if connected {
                                "DSH 已连接，本项目历史共享已开启。"
                            } else if running {
                                "接入配置已保存，共享已开启。回到此项目的 DSH 会话继续提问即可。"
                            } else {
                                "接入配置已保存，本项目共享已开启。首次请重新打开 DSH，再在此项目提问。"
                            }
                        }),
                    );
                    return Ok(full_policy);
                }
                "integration.live" => {
                    let proj = self.store.call(
                        true,
                        "project.resolve",
                        &json!({ "project_id": params["project_id"] }),
                        scope,
                    )?;
                    return live_config(
                        &self.home,
                        &proj,
                        params["harness"].as_str().unwrap_or("codex"),
                        self.options.integration_user_home.as_deref(),
                    );
                }
                "integration.project" => {
                    let proj = self.store.call(
                        true,
                        "project.resolve",
                        &json!({ "project_id": params["project_id"] }),
                        scope,
                    )?;
                    return Ok(project_integration_config(
                        &self.home,
                        &proj,
                        params["harness"].as_str().unwrap_or("codex"),
                        self.options.integration_user_home.as_deref(),
                    ));
                }
                _ => {}
            }
        }

        let readonly = read_only_methods().contains(method);
        let mut result = match self.store.call(readonly, method, &params, scope) {
            Ok(val) => val,
            Err(err) if err.code == "PROJECT_UNKNOWN" && params["cwd"].is_string() && method.starts_with("project.") => {
                self.worktrees.resolve_unknown(params["cwd"].as_str().unwrap());
                self.store.call(readonly, method, &params, scope)?
            }
            Err(err) => return Err(err),
        };

        if matches!(method, "project.create" | "project.add-root") {
            *self.overview_cache.lock().await = None;
            if let Ok(cat) = self.store.call(true, "project.list", &json!({}), &Scope::admin_scope()) {
                if let Some(arr) = cat.as_array() {
                    self.live.lock().unwrap().set_catalog(arr.clone());
                }
            }
        }
        if method == "ui.summary" {
            let obj = result.as_object_mut().unwrap();
            obj.insert("agent_settings".into(), self.agent_status());
            obj.insert("product_mode".into(), json!("sharing-only"));
            obj.insert(
                "runtime".into(),
                json!({
                    "pid": std::process::id(),
                    "exec": installers::self_exe(),
                    "standalone": true,
                }),
            );
        }
        if method == "project.context" {
            let pid = result["project"]["id"].as_str().unwrap_or("").to_string();
            let act = self.live.lock().unwrap().list(&json!({ "project_id": pid, "limit": 20 }), scope)?;
            result.as_object_mut().unwrap().insert("activity".into(), act);
        }
        if matches!(method, "sync.status" | "ui.summary") {
            let watch_mode = self.ingest.watch_mode();
            let last_ev = self.ingest.last_watch_event_at();
            let poll_ms = self.ingest.poll_ms() as i64;
            let stale_threshold = if watch_mode == "watch" {
                60_000.max(poll_ms * 2)
            } else {
                5_000.max(poll_ms * 3)
            };
            let now = now_ms();

            let obj = result.as_object_mut().unwrap();
            obj.insert("watcher".into(), json!({ "mode": watch_mode, "last_event_at": last_ev }));
            if let Some(sources_arr) = obj.get_mut("sources").and_then(|v| v.as_array_mut()) {
                for src in sources_arr.iter_mut() {
                    if let Some(s_obj) = src.as_object_mut() {
                        let sid = s_obj.get("id").and_then(|v| v.as_str()).unwrap_or("").to_string();
                        if let Some(enabled) = self.ingest.collection_enabled(&sid) { s_obj.insert("collection_enabled".into(), json!(enabled)); }
                        if let Some(scan) = self.ingest.last_scan_for(&sid) {
                            if let Some(scan_obj) = scan.as_object() {
                                for (k, v) in scan_obj {
                                    s_obj.insert(k.clone(), v.clone());
                                }
                            }
                        }
                        let age = s_obj
                            .get("observed_at")
                            .and_then(|v| v.as_str())
                            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
                            .map(|dt| (now - dt.timestamp_millis()).max(0));
                        let freshness = match age {
                            None => "unknown",
                            Some(a) if a > stale_threshold => "stale_check",
                            Some(_) => "checked",
                        };
                        s_obj.insert("checked_ago_ms".into(), age.map(|a| json!(a)).unwrap_or(Value::Null));
                        s_obj.insert("freshness".into(), json!(freshness));
                        s_obj.insert("lag_ms".into(), Value::Null);
                    }
                }
            }
        }

        if let Some(receiver) = &scope.receiver { demand!(self.agents.sharing(receiver), "AGENT_PAUSED", "此 Agent 的历史读取已暂停。"); }
        Ok(result)
        })
    }

    async fn trigger_shutdown(&self) {
        if self.stopped.swap(true, Ordering::SeqCst) {
            return;
        }
        self.worktrees.stop();
        self.ingest.stop();
        if let Some(ui) = self.ui.lock().await.take() {
            ui.close();
        }
        let _ = self.shutdown_tx.send(true);
        let _ = fs::remove_file(&self.socket_path);
        let _ = fs::remove_dir_all(&self.lock_path);
    }
}

pub async fn run_daemon(home: Option<&str>, options: DaemonOptions) -> Result<()> {
    let p = match options.integration_user_home.as_deref() {
        Some(user_home) => initialize_for_user(home, user_home)?,
        None => initialize(home)?,
    };
    let agents = Arc::new(AgentSettings::new(&p.home)?);
    acquire_lock(&p.lock)?;

    let cleanup_guard = || {
        let _ = fs::remove_file(&p.socket);
        let _ = fs::remove_dir_all(&p.lock);
    };

    let config = match read_config(Some(&p.home)) {
        Ok(c) => c,
        Err(e) => {
            cleanup_guard();
            return Err(e);
        }
    };
    let secret = match fs::read_to_string(&p.secret) {
        Ok(s) => s,
        Err(e) => {
            cleanup_guard();
            return Err(SessoraError::new("IO", e.to_string()));
        }
    };

    let store = match StorePool::open(&p.db, 4) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            cleanup_guard();
            return Err(e);
        }
    };

    let coord_path = format!("{}/coordination.db", p.home);
    let _ = store.call(
        false,
        "sharing.import_legacy",
        &json!({ "path": coord_path }),
        &Scope::admin_scope(),
    );

    let ingest = Ingestor::new(store.clone(), config.clone(), agents.clone());
    if let Err(e) = ingest.start() {
        ingest.stop();
        cleanup_guard();
        return Err(e);
    }

    let catalog = store
        .call(true, "project.list", &json!({}), &Scope::admin_scope())
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let mut source_roots: Vec<String> = config.sources.iter().map(|s| s.root_path.clone()).collect();
    source_roots.insert(0, p.home.clone());
    let live = Arc::new(Mutex::new(LiveRegistry::new(catalog, source_roots)));
    let worktrees = Arc::new(WorktreeDiscovery::new(store.clone(), live.clone()));

    if Path::new(&p.socket).exists() {
        let is_sock = fs::symlink_metadata(&p.socket)
            .map(|m| m.file_type().is_socket())
            .unwrap_or(false);
        if !is_sock {
            ingest.stop();
            cleanup_guard();
            return Err(SessoraError::new(
                "SOCKET_CONFLICT",
                "Refusing to replace a non-socket at the daemon socket path",
            ));
        }
        let _ = fs::remove_file(&p.socket);
    }

    let listener = match UnixListener::bind(&p.socket) {
        Ok(l) => l,
        Err(e) => {
            ingest.stop();
            cleanup_guard();
            return Err(SessoraError::new("IO", format!("Failed binding daemon socket: {e}")));
        }
    };
    let _ = fs::set_permissions(&p.socket, fs::Permissions::from_mode(0o600));

    let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
    let ctx = Arc::new(DaemonCtx {
        home: p.home.clone(),
        db_path: p.db.clone(),
        socket_path: p.socket.clone(),
        lock_path: p.lock.clone(),
        secret,
        options: options.clone(),
        store: store.clone(),
        ingest: ingest.clone(),
        agents,
        live,
        worktrees,
        usage: Arc::new(ReceiverUsage::default()),
        ui: AsyncMutex::new(None),
        installing: AsyncMutex::new(HashMap::new()),
        source_changes: AsyncMutex::new(()),
        overview_cache: AsyncMutex::new(None),
        update_cache: AsyncMutex::new(None),
        shutdown_tx: shutdown_tx.clone(),
        stopped: AtomicBool::new(false),
    });

    // Periodic 300s idle orphan maintenance
    let maint_ctx = ctx.clone();
    let mut maint_rx = shutdown_tx.subscribe();
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(300));
        loop {
            tokio::select! {
                _ = maint_rx.changed() => {
                    if *maint_rx.borrow() { break; }
                }
                _ = interval.tick() => {
                    if !maint_ctx.ingest.is_busy() {
                        let _ = maint_ctx.store.call(
                            false,
                            "maintenance.cleanup",
                            &json!({ "apply": true, "orphans": true }),
                            &Scope::admin_scope(),
                        );
                    }
                }
            }
        }
    });

    if let Some(port) = options.ui_port {
        let _ = ctx.dispatch("ui.start", json!({ "port": port }), &Scope::admin_scope()).await;
    }

    let next_conn_id = Arc::new(AtomicUsize::new(1));

    // Signal handling (Ctrl+C)
    let sig_ctx = ctx.clone();
    tokio::spawn(async move {
        let _ = tokio::signal::ctrl_c().await;
        sig_ctx.trigger_shutdown().await;
    });

    loop {
        tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() { break; }
            }
            accepted = listener.accept() => {
                let Ok((stream, _)) = accepted else { continue; };
                let conn_id = next_conn_id.fetch_add(1, Ordering::Relaxed);
                let c_ctx = ctx.clone();
                tokio::spawn(async move {
                    let (read_half, write_half) = stream.into_split();
                    let writer = Arc::new(AsyncMutex::new(write_half));
                    let mut reader = BufReader::new(read_half);
                    let mut line = String::new();
                    loop {
                        line.clear();
                        match reader.read_line(&mut line).await {
                            Ok(0) | Err(_) => break,
                            Ok(_) => {
                                if line.len() > 2 * 1024 * 1024 {
                                    break;
                                }
                                let req: Value = match serde_json::from_str(&line) {
                                    Ok(v) => v,
                                    Err(e) => {
                                        let resp = json!({
                                            "jsonrpc": "2.0",
                                            "id": Value::Null,
                                            "error": { "code": -32700, "message": format!("Invalid JSON: {e}"), "data": { "code": "INVALID_PARAMS" } }
                                        });
                                        let mut w = writer.lock().await;
                                        let _ = w.write_all((resp.to_string() + "\n").as_bytes()).await;
                                        continue;
                                    }
                                };
                                let req_id = req.get("id").cloned().unwrap_or(Value::Null);
                                let auth = req.get("auth").and_then(|v| v.as_str()).unwrap_or("");
                                let method = req.get("method").and_then(|v| v.as_str()).unwrap_or("").to_string();
                                let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

                                let req_pid = params
                                    .get("project_id")
                                    .and_then(|v| v.as_str())
                                    .map(str::to_string);
                                let resp = match verify_token(&c_ctx.secret, auth) {
                                    Ok(scope) => {
                                        match c_ctx.dispatch(&method, params, &scope).await {
                                            Ok(res) => {
                                                let res_pid = res
                                                    .get("project_id")
                                                    .and_then(|v| v.as_str())
                                                    .or_else(|| {
                                                        res.get("project")
                                                            .and_then(|p| p.get("id"))
                                                            .and_then(|v| v.as_str())
                                                    })
                                                    .map(str::to_string);
                                                c_ctx.usage.record(
                                                    conn_id,
                                                    &scope,
                                                    &method,
                                                    res_pid.as_deref().or(req_pid.as_deref()),
                                                );
                                                json!({ "jsonrpc": "2.0", "id": req_id, "result": res })
                                            }
                                            Err(err) => {
                                                let rpc_code = match err.code.as_str() {
                                                    "METHOD_NOT_FOUND" => -32601,
                                                    "INVALID_PARAMS" => -32602,
                                                    _ => -32000,
                                                };
                                                json!({
                                                    "jsonrpc": "2.0",
                                                    "id": req_id,
                                                    "error": { "code": rpc_code, "message": err.message, "data": { "code": err.code } }
                                                })
                                            }
                                        }
                                    }
                                    Err(err) => {
                                        json!({
                                            "jsonrpc": "2.0",
                                            "id": req_id,
                                            "error": { "code": -32000, "message": err.message, "data": { "code": err.code } }
                                        })
                                    }
                                };
                                let mut w = writer.lock().await;
                                if w.write_all((resp.to_string() + "\n").as_bytes()).await.is_err() {
                                    break;
                                }
                            }
                        }
                    }
                    c_ctx.usage.close(conn_id);
                });
            }
        }
    }

    ctx.trigger_shutdown().await;
    let _ = &ctx.db_path;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs as unix_fs;

    use serde_json::json;
    use sessora_core::types::Scope;

    use crate::hooks::pending_tool_response;
    use crate::installers::{install_live, live_config};
    use crate::live_registry::LiveRegistry;

    #[test]
    fn live_registry_advisory_isolation_and_path_confinement() {
        let base = std::env::temp_dir().join(format!("sessora-daemon-live-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let ws = base.join("project");
        let src_dir = base.join("codex-home");
        fs::create_dir_all(&ws).unwrap();
        fs::create_dir_all(&src_dir).unwrap();
        let ws_canon = fs::canonicalize(&ws).unwrap();
        let src_canon = fs::canonicalize(&src_dir).unwrap();

        let catalog = vec![json!({
            "id": "p1",
            "name": "P1",
            "allowed_roots_json": serde_json::to_string(&vec![ws_canon.to_string_lossy()]).unwrap(),
        })];
        let mut reg = LiveRegistry::new(catalog, vec![src_canon.to_string_lossy().into_owned()]);
        let scope = Scope::admin_scope();

        let r1 = reg
            .join(&json!({ "cwd": ws_canon, "harness": "codex", "session_id": "s1" }), &scope)
            .unwrap();
        let r2 = reg
            .join(&json!({ "cwd": ws_canon, "harness": "dsh", "session_id": "s2" }), &scope)
            .unwrap();
        let id1 = r1["run_id"].as_str().unwrap();
        let id2 = r2["run_id"].as_str().unwrap();

        let ts1 = reg
            .before_tool(id1, Some("tc1"), &["src/main.rs".into()])
            .unwrap();
        assert_eq!(ts1["advisory"].as_array().unwrap().len(), 0);

        let ts2 = reg
            .before_tool(
                id2,
                Some("tc2"),
                &["src/main.rs".into(), "../outside.rs".into()],
            )
            .unwrap();
        // Path conflict detected cleanly while outside traversal stays confined out of paths
        assert!(!ts2["advisory"].as_array().unwrap().is_empty());
        assert_eq!(reg.runs.get(id2).unwrap().paths.len(), 1);
        reg.after_tool(id1, Some("tc1"), false);

        assert!(pending_tool_response(&json!({ "session_id": 123 })));
        assert!(!pending_tool_response(&json!({ "session_id": 123, "exit_code": 0 })));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn install_live_codex_idempotent_and_symlink_guard() {
        let base = std::env::temp_dir().join(format!("sessora-daemon-inst-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let uh = base.join("user");
        let home = base.join("sessora");
        fs::create_dir_all(&uh).unwrap();
        fs::create_dir_all(&home).unwrap();

        let proj = json!({ "id": "p1", "name": "Demo", "roots": [base.to_string_lossy()] });
        let cfg = live_config(
            home.to_str().unwrap(),
            &proj,
            "codex",
            Some(uh.to_str().unwrap()),
        )
        .unwrap();
        let first = install_live(&cfg).unwrap();
        assert_eq!(first["changed"], true);
        let second = install_live(&cfg).unwrap();
        assert_eq!(second["changed"], false);

        // Symlink config target must be rejected
        let link_loc = base.join("link-hooks.json");
        fs::write(base.join("real.json"), "{}").unwrap();
        unix_fs::symlink(base.join("real.json"), &link_loc).unwrap();
        let mut bad_cfg = cfg.clone();
        bad_cfg["location"] = json!(link_loc.to_string_lossy());
        assert!(install_live(&bad_cfg).is_err());

        // Antigravity plugin install + per-project receiver attribution under --all
        let agy_cfg = live_config(
            home.to_str().unwrap(),
            &proj,
            "antigravity",
            Some(uh.to_str().unwrap()),
        )
        .unwrap();
        let agy_inst = install_live(&agy_cfg).unwrap();
        assert_eq!(agy_inst["changed"], true);
        assert!(uh.join(".gemini/config/plugins/sessora/plugin.json").exists());
        assert!(uh.join(".gemini/config/plugins/sessora/mcp_config.json").exists());
        assert!(uh.join(".gemini/config/plugins/sessora/skills/sessora-history/SKILL.md").exists());
        assert!(uh.join(".gemini/config/plugins/sessora/assets/logo.svg").exists());
        assert_eq!(
            crate::installers::client_installation(
                home.to_str().unwrap(),
                &proj,
                "antigravity",
                Some(uh.to_str().unwrap())
            )["configured"],
            true
        );

        let usage = crate::installers::ReceiverUsage::default();
        let agy_scope = Scope {
            all: Some(true),
            receiver: Some("antigravity".into()),
            ..Default::default()
        };
        usage.record(99, &agy_scope, "project.context", Some("p1"));
        assert_eq!(usage.status("p1", "antigravity")["status"], "connected");

        let _ = fs::remove_dir_all(&base);
    }
}
