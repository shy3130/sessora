use std::collections::{HashMap, HashSet};
use std::env;
use std::io::{self, IsTerminal, Read, Write};
use std::path::Path;
use std::process;
use std::time::Duration;

use serde_json::{json, Map, Value};

use sessora_core::config::{initialize, paths, read_config};
use sessora_core::error::{Result, SessoraError};
use sessora_core::types::Scope;
use sessora_core::util::{redact, resolve_abs};
use sessora_core::{is_sessora_disabled, VERSION};
use sessora_daemon::client::DaemonClient;
use sessora_daemon::installers::{install_live, project_integration_config};
use sessora_daemon::{run_daemon, DaemonOptions};
use sessora_mcp::run_mcp;
use sessora_store::backup::{create_backup, restore_backup};
use sessora_store::Store;

const HELP: &str = "\
Sessora — local project history sharing center (Rust v2 core)

  sessora init [--home DIR]
  sessora doctor [--print-config --project ID]
  sessora daemon start|run|status|stop [--ui-port PORT]
  sessora ui [--port PORT] [--open]
  sessora backup --out NEW_DIRECTORY
  sessora restore --from BACKUP_DIRECTORY --home NEW_HOME
  sessora maintenance metrics
  sessora maintenance cleanup [--apply] [--orphans] [--trim-fts] [--compact]
  sessora ingest [--source ID] [--full] [--wait]
  sessora sources list
  sessora project create --root DIR [--name NAME]
  sessora project list
  sessora project add-root ID --root OLD_DIRECTORY
  sessora project resolve|context [--project ID | --cwd DIR]
  sessora project search QUERY [--project ID | --cwd DIR] [--harness codex|dsh|zcode|claude|antigravity]
  sessora project updates [--project ID | --cwd DIR] [--cursor TOKEN]
  sessora project connect [--project ID | --cwd DIR] --harness codex|dsh|zcode|claude|claude-code|antigravity
  sessora project worktrees [--project ID | --cwd DIR] [--apply]
  sessora project sharing [on|off|inherit|default on|off] [--project ID | --cwd DIR]
  sessora live config|install [--project ID | --cwd DIR] --harness codex|dsh|claude-code|claude|zcode|antigravity
  sessora sessions list [--limit N --cursor TOKEN]
  sessora sessions read UID [--event ID --offset N --max-chars N]
  sessora sessions search QUERY [--project ID | --uid UID]
  sessora sessions exclude UID --on|--off
  sessora mcp --project ID [--receiver codex|dsh|zcode|claude|claude-code|antigravity] | --all [--receiver antigravity]
  sessora hook codex [--project ID] (native hook JSON on stdin; set SESSORA_OFF=1 to bypass)

History queries accept --direct to read an existing index without a socket,
credentials, initialization or starting the daemon. Run the center separately
to keep that index fresh. Direct mode is the local operator's filesystem access.
";

struct ParsedArgs {
    pos: Vec<String>,
    strs: HashMap<String, String>,
    flags: HashSet<String>,
}

fn parse_args(args: &[String]) -> Result<ParsedArgs> {
    let str_keys: HashSet<&str> = [
        "home", "root", "cwd", "name", "id", "project", "uid", "source", "harness",
        "max-chars", "limit", "cursor", "event", "offset", "query", "from", "out",
        "port", "ui-port", "after", "before", "receiver",
    ]
    .into_iter()
    .collect();
    let bool_keys: HashSet<&str> = [
        "full", "wait", "json", "all", "help", "print-config", "apply", "orphans",
        "trim-fts", "compact", "direct", "on", "off", "open", "no-open",
    ]
    .into_iter()
    .collect();

    let mut pos = Vec::new();
    let mut strs = HashMap::new();
    let mut flags = HashSet::new();
    let mut i = 0;
    while i < args.len() {
        let arg = &args[i];
        if arg == "-h" {
            flags.insert("help".into());
            i += 1;
        } else if let Some(rest) = arg.strip_prefix("--") {
            if let Some((k, v)) = rest.split_once('=') {
                if str_keys.contains(k) {
                    strs.insert(k.to_string(), v.to_string());
                } else if bool_keys.contains(k) {
                    flags.insert(k.to_string());
                } else {
                    return Err(SessoraError::new("INVALID_PARAMS", format!("Unknown option: --{k}")));
                }
                i += 1;
            } else if bool_keys.contains(rest) {
                flags.insert(rest.to_string());
                i += 1;
            } else if str_keys.contains(rest) {
                if i + 1 >= args.len() {
                    return Err(SessoraError::new("INVALID_PARAMS", format!("Option --{rest} requires a value")));
                }
                strs.insert(rest.to_string(), args[i + 1].clone());
                i += 2;
            } else {
                return Err(SessoraError::new("INVALID_PARAMS", format!("Unknown option: --{rest}")));
            }
        } else {
            pos.push(arg.clone());
            i += 1;
        }
    }
    Ok(ParsedArgs { pos, strs, flags })
}

impl ParsedArgs {
    fn str(&self, k: &str) -> Option<&str> {
        self.strs.get(k).map(String::as_str)
    }
    fn num(&self, k: &str) -> Result<Option<i64>> {
        let Some(s) = self.str(k) else { return Ok(None); };
        s.parse::<i64>()
            .map(Some)
            .map_err(|_| SessoraError::new("INVALID_PARAMS", format!("--{k} must be an integer")))
    }
    fn flag(&self, k: &str) -> bool {
        self.flags.contains(k)
    }
    fn arg(&self, idx: usize) -> Option<&str> {
        self.pos.get(idx).map(String::as_str)
    }
}

fn print_json(val: &Value) {
    let text = redact(&serde_json::to_string_pretty(val).unwrap_or_else(|_| "null".into()));
    let _ = io::stdout().write_all(format!("{text}\n").as_bytes());
}

enum Caller {
    Socket(DaemonClient),
    Direct(Store),
}

impl Caller {
    async fn call(&mut self, method: &str, params: Value, autostart: bool) -> Result<Value> {
        match self {
            Caller::Socket(c) => c.call(method, params, autostart).await,
            Caller::Direct(store) => store.dispatch(method, &params, &Scope::admin_scope()),
        }
    }
}

async fn run_cli(parsed: &ParsedArgs) -> Result<()> {
    let home = parsed.str("home");

    if parsed.pos.is_empty() || parsed.flag("help") {
        print!("{HELP}");
        return Ok(());
    }

    let p0 = parsed.arg(0).unwrap_or("");
    let p1 = parsed.arg(1).unwrap_or("");

    if parsed.flag("direct") {
        let ok = (p0 == "project" && matches!(p1, "resolve" | "context" | "search" | "updates" | "list"))
            || (p0 == "sessions" && matches!(p1, "list" | "read" | "search"))
            || p0 == "version";
        if !ok {
            return Err(SessoraError::new(
                "READ_ONLY_MODE",
                "--direct supports read-only project/session queries",
            ));
        }
    }

    match (p0, p1) {
        ("init", _) => {
            let p = initialize(home)?;
            let store = Store::open(&p.db, false)?;
            let info = store.dispatch("info", &json!({}), &Scope::admin_scope())?;
            print_json(&json!({
                "home": p.home,
                "db": p.db,
                "socket": p.socket,
                "config": p.config,
                "secret": p.secret,
                "lock": p.lock,
                "name": info["name"],
                "version": info["version"],
                "schema": info["schema"],
                "capabilities": info["capabilities"],
                "scope": info["scope"],
            }));
            return Ok(());
        }
        ("version", _) => {
            print_json(&json!({ "version": VERSION, "runtime": "rust" }));
            return Ok(());
        }
        ("daemon", "run") => {
            let ui_port = parsed.num("ui-port")?.map(|n| n as u16);
            run_daemon(
                home,
                DaemonOptions {
                    ui_port,
                    ..Default::default()
                },
            )
            .await?;
            return Ok(());
        }
        ("mcp", _) => {
            let receiver = parsed.str("receiver").map(str::to_string);
            if let Some(ref r) = receiver {
                if !matches!(r.as_str(), "codex" | "dsh" | "zcode" | "claude" | "claude-code" | "antigravity") {
                    return Err(SessoraError::new("INVALID_PARAMS", "Unknown MCP receiver"));
                }
            }
            let scope = Scope {
                admin: None,
                project_id: parsed.str("project").map(str::to_string),
                all: if parsed.flag("all") { Some(true) } else { None },
                receiver,
            };
            run_mcp(home, scope).await?;
            return Ok(());
        }
        ("hook", "codex") => {
            if is_sessora_disabled() {
                print_json(&json!({}));
                return Ok(());
            }
            let mut raw = Vec::new();
            let mut stdin = io::stdin().take(3 * 1024 * 1024 + 1);
            stdin
                .read_to_end(&mut raw)
                .map_err(|e| SessoraError::new("IO", e.to_string()))?;
            if raw.len() > 3 * 1024 * 1024 {
                return Err(SessoraError::new("TOO_LARGE", "Hook payload exceeds 3 MiB"));
            }
            let input: Value = serde_json::from_slice(&raw)
                .map_err(|e| SessoraError::new("INVALID_PARAMS", e.to_string()))?;
            let mut client = DaemonClient::new(home, Scope::admin_scope());
            let mut params = json!({ "input": input });
            if let Some(pid) = parsed.str("project") {
                params.as_object_mut().unwrap().insert("project_id".into(), Value::String(pid.to_string()));
            }
            match tokio::time::timeout(Duration::from_secs(4), client.call("hook.codex", params, true)).await {
                Ok(Ok(out)) => print_json(&out),
                Ok(Err(e)) => print_json(&json!({ "systemMessage": format!("Sessora: {}", e.message) })),
                Err(_) => print_json(&json!({ "systemMessage": "Sessora 本机连接暂时未就绪。" })),
            }
            return Ok(());
        }
        ("backup", _) => {
            let out = parsed
                .str("out")
                .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "--out NEW_DIRECTORY is required"))?;
            print_json(&create_backup(home, out)?);
            return Ok(());
        }
        ("restore", _) => {
            let from = parsed
                .str("from")
                .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "--from BACKUP_DIRECTORY and --home NEW_HOME is required"))?;
            if home.is_none() {
                return Err(SessoraError::new(
                    "INVALID_PARAMS",
                    "--from BACKUP_DIRECTORY and --home NEW_HOME is required",
                ));
            }
            print_json(&restore_backup(from, home)?);
            return Ok(());
        }
        ("doctor", _) => {
            let p = initialize(home)?;
            if parsed.flag("print-config") {
                let pid = parsed.str("project").unwrap_or("<PROJECT_ID>");
                let project = json!({ "id": pid, "roots": [env::current_dir().unwrap_or_default()] });
                let mut clients = Map::new();
                for &harness in sessora_core::agent_settings::AGENT_HARNESSES {
                    let mut stdio = project_integration_config(&p.home, &project, harness, None)["stdio"].clone();
                    if harness == "zcode" { stdio["type"] = json!("stdio"); }
                    if harness == "dsh" { stdio["serverName"] = json!("sessora"); stdio["transport"] = json!("stdio"); }
                    clients.insert(harness.to_string(), stdio);
                }
                print_json(&Value::Object(clients));
            } else {
                let cfg = read_config(home)?;
                let srcs: Vec<Value> = cfg
                    .sources
                    .into_iter()
                    .map(|s| {
                        let exists = Path::new(&s.root_path).exists();
                        json!({
                            "id": s.id,
                            "harness": s.harness,
                            "root_path": s.root_path,
                            "read_mode": s.read_mode,
                            "exists": exists,
                            "context_delivery": "MCP / live hooks",
                        })
                    })
                    .collect();
                print_json(&json!({
                    "runtime": "rust",
                    "version": VERSION,
                    "home": p.home,
                    "sources": srcs,
                    "note": "doctor does not start or modify any native harness",
                }));
            }
            return Ok(());
        }
        _ => {}
    }

    if matches!(p0, "shared" | "workspace" | "agent" | "collab" | "messages") {
        return Err(SessoraError::new(
            "FEATURE_RETIRED",
            "Sessora 已聚焦为轻量项目会话共享中心，旧多智能体协作/分支/租约命令已退役。",
        ));
    }

    let mut caller = if parsed.flag("direct") {
        let p = paths(home);
        if !Path::new(&p.db).exists() {
            return Err(SessoraError::new("NOT_FOUND", "Sessora index database does not exist yet"));
        }
        Caller::Direct(Store::open(&p.db, true)?)
    } else {
        Caller::Socket(DaemonClient::new(home, Scope::admin_scope()))
    };

    if p0 == "project" && p1 == "sharing" {
        if parsed.arg(2) == Some("default") {
            let current = caller.call("sharing.default.get", json!({}), true).await?;
            let Some(mode) = parsed.arg(3) else {
                print_json(&current);
                return Ok(());
            };
            if !matches!(mode, "on" | "off") {
                return Err(SessoraError::new("INVALID_PARAMS", "Choose default on or off"));
            }
            let out = caller
                .call(
                    "sharing.default.set",
                    json!({ "enabled": mode == "on", "base_revision": current["revision"] }),
                    true,
                )
                .await?;
            print_json(&out);
            return Ok(());
        }
        let cwd_opt = match parsed.str("cwd") {
            Some(c) => Some(resolve_abs(Path::new(c)).to_string_lossy().into_owned()),
            None if parsed.str("project").is_none() => env::current_dir()
                .ok()
                .map(|d| d.to_string_lossy().into_owned()),
            None => None,
        };
        let mut scope_obj = Map::new();
        if let Some(pid) = parsed.str("project") {
            scope_obj.insert("project_id".into(), Value::String(pid.to_string()));
        }
        if let Some(c) = cwd_opt {
            scope_obj.insert("cwd".into(), Value::String(c));
        }
        let current = caller
            .call("project.sharing.get", Value::Object(scope_obj.clone()), true)
            .await?;
        let Some(mode) = parsed.arg(2) else {
            print_json(&current);
            return Ok(());
        };
        if !matches!(mode, "on" | "off" | "inherit") {
            return Err(SessoraError::new("INVALID_PARAMS", "Choose sharing on, off, or inherit"));
        }
        let en = match mode {
            "on" => Value::Bool(true),
            "off" => Value::Bool(false),
            _ => Value::Null,
        };
        scope_obj.insert("enabled".into(), en);
        scope_obj.insert("base_revision".into(), current["revision"].clone());
        let out = caller
            .call("project.sharing.set", Value::Object(scope_obj), true)
            .await?;
        print_json(&out);
        return Ok(());
    }

    if p0 == "live" && matches!(p1, "config" | "install") {
        let mut scope_obj = Map::new();
        if let Some(pid) = parsed.str("project") {
            scope_obj.insert("project_id".into(), Value::String(pid.to_string()));
        }
        if let Some(c) = parsed.str("cwd") {
            scope_obj.insert("cwd".into(), Value::String(resolve_abs(Path::new(c)).to_string_lossy().into_owned()));
        } else if parsed.str("project").is_none() {
            if let Ok(d) = env::current_dir() {
                scope_obj.insert("cwd".into(), Value::String(d.to_string_lossy().into_owned()));
            }
        }
        let project = caller.call("project.resolve", Value::Object(scope_obj), true).await?;
        let cfg = caller
            .call(
                "integration.live",
                json!({ "project_id": project["id"], "harness": parsed.str("harness").unwrap_or("codex") }),
                true,
            )
            .await?;
        let out = if p1 == "install" { install_live(&cfg)? } else { cfg };
        print_json(&out);
        return Ok(());
    }

    if p0 == "ui" {
        let port = parsed.num("port")?;
        let out = caller
            .call(
                "ui.start",
                port.map(|n| json!({ "port": n })).unwrap_or_else(|| json!({})),
                true,
            )
            .await?;
        if parsed.flag("open") || parsed.flag("no-open") {
            if !parsed.flag("no-open") {
                let url = out["url"].as_str().ok_or_else(|| SessoraError::new("UI_ERROR", "无法取得本机访问链接。"))?;
                open_browser(url).await?;
            }
            println!("Sessora 已就绪。");
        } else {
            print_json(&out);
        }
        return Ok(());
    }

    if p0 == "project" && matches!(p1, "resolve" | "context" | "search" | "updates" | "connect" | "worktrees") {
        let mut scope_obj = Map::new();
        if let Some(pid) = parsed.str("project") {
            scope_obj.insert("project_id".into(), Value::String(pid.to_string()));
        }
        if let Some(c) = parsed.str("cwd") {
            scope_obj.insert("cwd".into(), Value::String(resolve_abs(Path::new(c)).to_string_lossy().into_owned()));
        } else if parsed.str("project").is_none() {
            if let Ok(d) = env::current_dir() {
                scope_obj.insert("cwd".into(), Value::String(d.to_string_lossy().into_owned()));
            }
        }
        if p1 == "worktrees" {
            scope_obj.insert("apply".into(), Value::Bool(parsed.flag("apply")));
            print_json(&caller.call("project.worktrees", Value::Object(scope_obj), true).await?);
            return Ok(());
        }
        if p1 == "connect" {
            let proj = caller.call("project.resolve", Value::Object(scope_obj), true).await?;
            let out = caller
                .call(
                    "integration.project",
                    json!({ "project_id": proj["id"], "harness": parsed.str("harness").unwrap_or("codex") }),
                    true,
                )
                .await?;
            print_json(&out);
            return Ok(());
        }
        if p1 == "search" {
            if let Some(q) = parsed.arg(2).or(parsed.str("query")) {
                scope_obj.insert("q".into(), Value::String(q.to_string()));
            }
            if let Some(u) = parsed.str("uid") { scope_obj.insert("uid".into(), Value::String(u.to_string())); }
            if let Some(h) = parsed.str("harness") { scope_obj.insert("harness".into(), Value::String(h.to_string())); }
            if let Some(s) = parsed.str("source") { scope_obj.insert("source_id".into(), Value::String(s.to_string())); }
            if let Some(a) = parsed.str("after") { scope_obj.insert("after".into(), Value::String(a.to_string())); }
            if let Some(b) = parsed.str("before") { scope_obj.insert("before".into(), Value::String(b.to_string())); }
            if let Some(l) = parsed.num("limit")? { scope_obj.insert("limit".into(), json!(l)); }
        }
        if p1 == "updates" {
            if let Some(c) = parsed.str("cursor") { scope_obj.insert("cursor".into(), Value::String(c.to_string())); }
            if let Some(l) = parsed.num("limit")? { scope_obj.insert("limit".into(), json!(l)); }
        }
        if p1 != "resolve" {
            if let Some(mc) = parsed.num("max-chars")? { scope_obj.insert("max_chars".into(), json!(mc)); }
        }
        let method = format!("project.{p1}");
        print_json(&caller.call(&method, Value::Object(scope_obj), true).await?);
        return Ok(());
    }

    if p0 == "maintenance" && p1 == "metrics" {
        print_json(&caller.call("db.metrics", json!({}), true).await?);
        return Ok(());
    }
    if p0 == "maintenance" && p1 == "cleanup" {
        print_json(
            &caller
                .call(
                    "maintenance.cleanup",
                    json!({
                        "apply": parsed.flag("apply"),
                        "orphans": parsed.flag("orphans"),
                        "trim_fts": parsed.flag("trim-fts"),
                        "compact": parsed.flag("compact"),
                    }),
                    true,
                )
                .await?,
        );
        return Ok(());
    }
    if p0 == "daemon" {
        if p1 == "stop" {
            print_json(&caller.call("daemon.stop", json!({}), false).await?);
        } else {
            print_json(&caller.call("info", json!({}), p1 != "status").await?);
        }
        return Ok(());
    }
    if p0 == "ingest" {
        let mut params = Map::new();
        if let Some(s) = parsed.str("source") { params.insert("source_id".into(), Value::String(s.to_string())); }
        params.insert("full".into(), Value::Bool(parsed.flag("full")));
        let run = caller.call("ingest.refresh", Value::Object(params), true).await?;
        if !parsed.flag("wait") || run["skipped"].as_bool() == Some(true) {
            print_json(&run);
            return Ok(());
        }
        let rid = run["run_id"].as_str().ok_or_else(|| SessoraError::new("INGEST_FAILED", "Missing ingest job ID"))?;
        loop {
            let status = caller.call("sync.status", json!({}), true).await?;
            if let Some(job) = status["jobs"]
                .as_array()
                .and_then(|arr| arr.iter().find(|j| j["id"].as_str() == Some(rid)))
            {
                let state = job["state"].as_str().unwrap_or("");
                if !matches!(state, "running" | "queued") {
                    let mut out = job.as_object().cloned().unwrap_or_default();
                    let parsed_stats: Value = serde_json::from_str(job["stats_json"].as_str().unwrap_or("{}")).unwrap_or(json!({}));
                    out.insert("stats".into(), parsed_stats);
                    print_json(&Value::Object(out));
                    if state != "ok" {
                        process::exit(1);
                    }
                    return Ok(());
                }
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    let (method, params): (&str, Value) = match (p0, p1) {
        ("sources", "list") => ("sources.list", json!({})),
        ("project", "create") => (
            "project.create",
            json!({
                "root": parsed.str("root"),
                "name": parsed.str("name"),
                "id": parsed.str("id"),
            }),
        ),
        ("project", "list") => ("project.list", json!({})),
        ("project", "add-root") => (
            "project.add-root",
            json!({
                "project_id": parsed.arg(2).or(parsed.str("project")),
                "root": parsed.str("root"),
            }),
        ),
        ("sessions", "list") => (
            "sessions.list",
            json!({
                "source_id": parsed.str("source"),
                "harness": parsed.str("harness"),
                "limit": parsed.num("limit")?,
                "cursor": parsed.str("cursor"),
                "project_id": parsed.str("project"),
                "q": parsed.str("query"),
            }),
        ),
        ("sessions", "read") => (
            "sessions.read",
            json!({
                "uid": parsed.arg(2).or(parsed.str("uid")),
                "event_id": parsed.str("event"),
                "offset": parsed.num("offset")?,
                "max_chars": parsed.num("max-chars")?,
                "limit": parsed.num("limit")?,
                "cursor": parsed.str("cursor"),
            }),
        ),
        ("sessions", "search") => (
            "sessions.search",
            json!({
                "q": parsed.arg(2).or(parsed.str("query")),
                "uid": parsed.str("uid"),
                "project_id": parsed.str("project"),
                "harness": parsed.str("harness"),
                "source_id": parsed.str("source"),
                "after": parsed.str("after"),
                "before": parsed.str("before"),
                "max_chars": parsed.num("max-chars")?,
                "limit": parsed.num("limit")?,
            }),
        ),
        ("sessions", "exclude") => (
            "sessions.exclude",
            json!({
                "uid": parsed.arg(2).or(parsed.str("uid")),
                "excluded": !parsed.flag("off"),
            }),
        ),
        ("sessions", _) => return Err(SessoraError::new("INVALID_PARAMS", "Unknown sessions command")),
        _ => return Err(SessoraError::new("INVALID_PARAMS", "Unknown command; run sessora --help")),
    };

    print_json(&caller.call(method, params, true).await?);
    Ok(())
}

async fn open_browser(url: &str) -> Result<()> {
    let program = if cfg!(target_os = "macos") { "/usr/bin/open" } else { "xdg-open" };
    let mut opener = tokio::process::Command::new(program);
    opener.arg(url).kill_on_drop(true);
    // Browser launch diagnostics can echo the private pairing link.
    let status = tokio::time::timeout(Duration::from_secs(10), opener.output()).await;
    if matches!(status, Ok(Ok(output)) if output.status.success()) {
        Ok(())
    } else {
        Err(SessoraError::new("UI_OPEN_FAILED", "Sessora 已启动，浏览器未能打开。"))
    }
}

fn main() {
    let mut args = env::args();
    let invoked_path = args.next();
    let invoked_as_hook = invoked_path.as_deref().and_then(|path| Path::new(path).file_name())
        == Some(std::ffi::OsStr::new("sessora-hook"));
    let launched_from_app_bundle = cfg!(target_os = "macos")
        && invoked_path
            .as_deref()
            .is_some_and(|path| path.contains(".app/Contents/MacOS/"))
        && !io::stdin().is_terminal()
        && !io::stdout().is_terminal();
    let mut argv: Vec<String> = args.collect();
    // Existing trusted hook commands still invoke this basename through a symlink.
    if invoked_as_hook {
        argv.splice(..0, ["hook".into(), "codex".into()]);
    } else if launched_from_app_bundle {
        // macOS LaunchServices passes -psn_0_... when launching an .app bundle.
        argv.retain(|arg| !arg.starts_with("-psn_"));
        if argv.is_empty() {
            argv.extend(["ui".into(), "--open".into()]);
        }
    }
    let result = parse_args(&argv).and_then(|parsed| {
        let mut runtime = if parsed.arg(0) == Some("daemon") && parsed.arg(1) == Some("run") {
            tokio::runtime::Builder::new_multi_thread()
        } else {
            tokio::runtime::Builder::new_current_thread()
        };
        runtime.enable_all().build()
            .map_err(|err| SessoraError::new("RUNTIME", err.to_string()))?
            .block_on(run_cli(&parsed))
    });
    if let Err(err) = result {
        let msg = json!({ "error": err.code, "message": err.message });
        let _ = io::stderr().write_all(format!("{}\n", msg).as_bytes());
        process::exit(1);
    }
}
