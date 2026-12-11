use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::demand;
use crate::error::{Result, SessoraError};
use crate::types::Source;
use crate::util::{id, random_bytes_32, resolve_abs, sha256_hex};

pub const SOURCE_HARNESSES: &[&str] = &["codex", "dsh", "zcode", "claude", "antigravity"];

#[derive(Debug, Clone)]
pub struct Paths {
    pub home: String,
    pub db: String,
    pub socket: String,
    pub config: String,
    pub secret: String,
    pub lock: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    pub version: u32,
    pub poll_ms: u64,
    pub sources: Vec<Source>,
}

pub fn user_home_dir() -> String {
    std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/tmp".to_string())
}

pub fn default_home() -> String {
    std::env::var("SESSORA_HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{}/.sessora", user_home_dir()))
}

pub fn paths(home: Option<&str>) -> Paths {
    let h = resolve_abs(Path::new(home.unwrap_or(&default_home())))
        .to_string_lossy()
        .into_owned();
    Paths {
        db: format!("{h}/sessora.db"),
        socket: format!("{h}/daemon.sock"),
        config: format!("{h}/config.json"),
        secret: format!("{h}/auth.key"),
        lock: format!("{h}/daemon.lock"),
        home: h,
    }
}

pub fn claude_desktop_root(user_home: &str) -> String {
    #[cfg(target_os = "macos")]
    let base = format!("{user_home}/Library/Application Support/Claude");
    #[cfg(target_os = "windows")]
    let base = format!("{user_home}\\AppData\\Roaming\\Claude");
    #[cfg(all(not(target_os = "macos"), not(target_os = "windows")))]
    let base = format!("{user_home}/.config/Claude");

    let cfg_path = format!("{base}/claude_desktop_config.json");
    if let Ok(meta) = fs::metadata(&cfg_path) {
        if meta.len() <= 512 * 1024 {
            if let Ok(text) = fs::read_to_string(&cfg_path) {
                if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
                    if val.get("deploymentMode").and_then(|v| v.as_str()) == Some("3p") {
                        return format!("{base}-3p");
                    }
                }
            }
        }
    }
    if !Path::new(&base).exists() && Path::new(&format!("{base}-3p")).exists() {
        format!("{base}-3p")
    } else {
        base
    }
}

pub fn claude_sources(user_home: &str) -> Vec<Source> {
    let root = claude_desktop_root(user_home);
    let base = root.strip_suffix("-3p").unwrap_or(&root);
    let claude_local = (user_home == user_home_dir())
        .then(|| std::env::var("CLAUDE_CONFIG_DIR").ok())
        .flatten()
        .filter(|s| !s.is_empty())
        .map(|p| resolve_abs(Path::new(&p)).to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("{user_home}/.claude"));

    let candidates = [
        ("claude-local", claude_local),
        ("claude-desktop", base.to_string()),
        ("claude-desktop-3p", format!("{base}-3p")),
    ];
    candidates
        .into_iter()
        .filter(|(_, p)| Path::new(p).exists())
        .map(|(id, root_path)| Source {
            id: id.to_string(),
            harness: "claude".to_string(),
            root_path,
            read_mode: Some("strict".to_string()),
        })
        .collect()
}

fn source_markers(harness: &str) -> &[&str] {
    match harness {
        "codex" => &["sessions", "archived_sessions", "state_5.sqlite"],
        "dsh" => &["sessions"],
        "zcode" => &["cli"],
        "claude" => &["projects", "local-agent-mode-sessions", "claude-code-sessions", "claude_desktop_config.json"],
        "antigravity" => &["brain", "conversation_summaries.db"],
        _ => &[],
    }
}

fn default_read_mode(harness: &str) -> String {
    if matches!(harness, "dsh" | "claude") { "strict" } else { "business_readonly" }.into()
}

fn canonical_path(path: &str) -> String {
    fs::canonicalize(path)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|_| path.to_string())
}

pub fn discover_sources(user_home: &str) -> Vec<Source> {
    let codex_home = (user_home == user_home_dir()).then(|| std::env::var("CODEX_HOME").ok())
        .flatten().filter(|path| !path.is_empty())
        .map(|path| resolve_abs(Path::new(&path)))
        .filter(|path| path.is_dir());
    let mut sources: Vec<Source> = ["codex", "dsh", "zcode"]
        .into_iter()
        .map(|harness| {
            let root_path = match (harness, codex_home.as_ref()) {
                ("codex", Some(path)) => path.to_string_lossy().into_owned(),
                _ => format!("{user_home}/.{harness}"),
            };
            Source {
                id: format!("{harness}-local"),
                harness: harness.into(),
                root_path,
                read_mode: Some(default_read_mode(harness)),
            }
        })
        .collect();
    sources.extend(claude_sources(user_home));
    let agy_root = format!("{user_home}/.gemini/antigravity");
    if source_markers("antigravity").iter().any(|marker| Path::new(&agy_root).join(marker).exists()) {
        sources.push(Source {
            id: "antigravity-local".into(),
            harness: "antigravity".into(),
            root_path: agy_root,
            read_mode: Some("business_readonly".into()),
        });
    }
    sources.retain(|source| Path::new(&source.root_path).is_dir());
    sources
}

pub fn read_source_directory(path: &Path) -> Result<PathBuf> {
    let folder_error = |error: std::io::Error| match error.kind() {
        ErrorKind::NotFound | ErrorKind::NotADirectory => SessoraError::new("SOURCE_MISSING", "找不到这个目录，请检查路径。"),
        ErrorKind::PermissionDenied => SessoraError::new("SOURCE_PERMISSION", "没有读取这个目录的权限，请检查系统权限。"),
        _ => SessoraError::new("IO", error.to_string()),
    };
    let root = fs::canonicalize(path).map_err(folder_error)?;
    demand!(fs::metadata(&root).map_err(folder_error)?.is_dir(), "SOURCE_DIRECTORY", "请选择日志文件夹。");
    fs::read_dir(&root).map_err(folder_error)?;
    Ok(root)
}

pub fn source_from_directory(user_home: &str, harness: &str, input: &str) -> Result<Source> {
    let value = input.trim();
    let path = match value.strip_prefix("~/") {
        Some(rest) => Path::new(user_home).join(rest),
        None => PathBuf::from(value),
    };
    demand!(
        path.is_absolute() && !value.contains('\0'),
        "SOURCE_PATH",
        "请输入日志目录的完整路径，也可以用 ~/ 开头。"
    );
    let root = read_source_directory(&path)?;
    let root_path = root.to_string_lossy().into_owned();
    let known = discover_sources(user_home).into_iter().any(|source| {
        source.harness == harness && canonical_path(&source.root_path) == root_path
    });
    demand!(
        known || source_markers(harness).iter().any(|marker| root.join(marker).exists()),
        "SOURCE_LAYOUT",
        "这个文件夹里没有所选工具的日志结构，请检查是否选到了正确的上一级目录。"
    );
    Ok(Source {
        id: format!("{harness}-local"),
        harness: harness.into(),
        root_path,
        read_mode: Some(default_read_mode(harness)),
    })
}

pub fn initialize(home: Option<&str>) -> Result<Paths> {
    initialize_for_user(home, &user_home_dir())
}

pub fn initialize_for_user(home: Option<&str>, user_home: &str) -> Result<Paths> {
    let p = paths(home);
    fs::create_dir_all(&p.home)
        .map_err(|e| SessoraError::new("IO", format!("Failed creating home dir: {e}")))?;
    let _ = fs::set_permissions(&p.home, fs::Permissions::from_mode(0o700));

    if !Path::new(&p.secret).exists() {
        let key_hex = hex::encode(random_bytes_32()?);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&p.secret)
        {
            Ok(mut f) => {
                f.write_all(key_hex.as_bytes())
                    .map_err(|e| SessoraError::new("IO", format!("Failed writing auth.key: {e}")))?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(SessoraError::new("IO", format!("Failed creating auth.key: {e}"))),
        }
    }

    if !Path::new(&p.config).exists() {
        let cfg = Config {
            version: 1,
            poll_ms: 60_000,
            sources: discover_sources(user_home),
        };
        let text = serde_json::to_string_pretty(&cfg).unwrap() + "\n";
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&p.config)
        {
            Ok(mut f) => {
                f.write_all(text.as_bytes())
                    .map_err(|e| SessoraError::new("IO", format!("Failed writing config.json: {e}")))?;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(SessoraError::new("IO", format!("Failed creating config.json: {e}"))),
        }
    }
    Ok(p)
}

pub fn read_config(home: Option<&str>) -> Result<Config> {
    let p = paths(home);
    let raw = fs::read_to_string(&p.config)
        .map_err(|e| SessoraError::new("CONFIG_INVALID", format!("Cannot read config.json: {e}")))?;
    parse_config(&raw)
}

fn parse_config(raw: &str) -> Result<Config> {
    let mut cfg: Config = serde_json::from_str(raw)
        .map_err(|e| SessoraError::new("CONFIG_INVALID", format!("Unsupported configuration: {e}")))?;
    demand!(cfg.version == 1, "CONFIG_INVALID", "Unsupported configuration");
    demand!(cfg.poll_ms >= 250, "CONFIG_INVALID", "poll_ms must be at least 250");
    let mut seen = HashSet::new();
    for source in &mut cfg.sources {
        let valid_id = !source.id.is_empty()
            && source.id.len() <= 80
            && source
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
        let valid_harness = SOURCE_HARNESSES.contains(&source.harness.as_str());
        let valid_mode = match source.read_mode.as_deref() {
            None | Some("strict" | "business_readonly") => true,
            _ => false,
        };
        demand!(
            valid_id && valid_harness && seen.insert(source.id.clone()),
            "CONFIG_INVALID",
            "Invalid or duplicate source"
        );
        demand!(valid_mode, "CONFIG_INVALID", "read_mode must be strict or business_readonly");
        source.root_path = resolve_abs(PathBuf::from(&source.root_path).as_path())
            .to_string_lossy()
            .into_owned();
    }
    Ok(cfg)
}

pub struct SourceRegistration {
    pub added: Vec<Source>,
    pub sources: Vec<Source>,
}

// The daemon serializes these writes. Keep existing source IDs and user settings.
pub fn add_sources_to_config(home: &str, candidates: Vec<Source>) -> Result<SourceRegistration> {
    let p = paths(Some(home));
    let original = fs::read_to_string(&p.config)
        .map_err(|e| SessoraError::new("CONFIG_INVALID", format!("Cannot read config.json: {e}")))?;
    let current = parse_config(&original)?.sources;
    let mut ids: HashSet<String> = current.iter().map(|source| source.id.clone()).collect();
    let mut by_path: HashMap<(String, String), Source> = current.into_iter()
        .map(|source| ((source.harness.clone(), canonical_path(&source.root_path)), source))
        .collect();
    let mut added = Vec::new();
    let mut selected = Vec::new();
    let mut selected_ids = HashSet::new();
    for mut candidate in candidates {
        candidate.root_path = canonical_path(&candidate.root_path);
        let path_key = (candidate.harness.clone(), candidate.root_path.clone());
        if let Some(prior) = by_path.get(&path_key) {
            if selected_ids.insert(prior.id.clone()) {
                selected.push(prior.clone());
            }
            continue;
        }
        let base = format!("{}-{}", candidate.harness, &sha256_hex(candidate.root_path.as_bytes())[..16]);
        let mut source_id = base.clone();
        let mut suffix = 2;
        while !ids.insert(source_id.clone()) {
            source_id = format!("{base}-{suffix}");
            suffix += 1;
        }
        candidate.id = source_id;
        selected_ids.insert(candidate.id.clone());
        by_path.insert(path_key, candidate.clone());
        selected.push(candidate.clone());
        added.push(candidate);
    }
    if !added.is_empty() {
        let mut raw: Value = serde_json::from_str(&original)
            .map_err(|e| SessoraError::new("CONFIG_INVALID", e.to_string()))?;
        let list = raw["sources"].as_array_mut()
            .ok_or_else(|| SessoraError::new("CONFIG_INVALID", "Invalid sources configuration"))?;
        for source in &added {
            list.push(serde_json::to_value(source).map_err(|e| SessoraError::new("IO", e.to_string()))?);
        }
        let text = serde_json::to_string_pretty(&raw).map_err(|e| SessoraError::new("IO", e.to_string()))? + "\n";
        let temporary = Path::new(&p.home).join(format!("{}.tmp", id("config")));
        let io = |e: std::io::Error| SessoraError::new("IO", e.to_string());
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600)
            .open(&temporary).map_err(io)?;
        let written = (|| {
            file.write_all(text.as_bytes()).map_err(io)?;
            file.sync_all().map_err(io)?;
            drop(file);
            demand!(
                fs::read_to_string(&p.config).map_err(io)? == original,
                "CONFIG_CHANGED",
                "来源配置已被修改，请重新操作。"
            );
            fs::rename(&temporary, &p.config).map_err(io)?;
            Ok(())
        })();
        if written.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        written?;
    }
    Ok(SourceRegistration { added, sources: selected })
}
