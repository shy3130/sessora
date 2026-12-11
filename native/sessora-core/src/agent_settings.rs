use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::demand;
use crate::error::{Result, SessoraError};
use crate::types::Source;
use crate::util::id;

pub const AGENT_HARNESSES: &[&str] = &[
    "antigravity",
    "codex",
    "dsh",
    "zcode",
    "claude",
    "claude-code",
];

pub fn source_agent(source: &Source) -> &str {
    if source.harness != "claude" {
        return &source.harness;
    }
    let root = Path::new(&source.root_path);
    let desktop = source.id.starts_with("claude-desktop")
        || matches!(
            root.file_name().and_then(|s| s.to_str()),
            Some("Claude" | "Claude-3p")
        )
        || [
            "local-agent-mode-sessions",
            "claude-code-sessions",
            "claude_desktop_config.json",
        ]
        .iter()
        .any(|name| root.join(name).exists());
    if desktop {
        "claude"
    } else {
        "claude-code"
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub collect: bool,
    pub share: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Settings {
    pub version: u32,
    pub revision: u64,
    pub agents: BTreeMap<String, Policy>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: 1,
            revision: 0,
            agents: AGENT_HARNESSES
                .iter()
                .map(|kind| {
                    (
                        kind.to_string(),
                        Policy {
                            collect: true,
                            share: true,
                        },
                    )
                })
                .collect(),
        }
    }
}

pub struct AgentSettings {
    path: String,
    value: Mutex<Settings>,
}

impl AgentSettings {
    pub fn new(home: &str) -> Result<Self> {
        let path = format!("{home}/agent-settings.json");
        let value = Self::read(&path)?;
        Ok(Self {
            path,
            value: Mutex::new(value),
        })
    }
    fn read(path: &str) -> Result<Settings> {
        let meta = match fs::symlink_metadata(path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Settings::default()),
            Err(e) => return Err(SessoraError::new("CONFIG_INVALID", e.to_string())),
        };
        demand!(
            meta.is_file() && !meta.file_type().is_symlink() && meta.len() <= 32768,
            "CONFIG_INVALID",
            "Agent 设置必须是小于 32 KiB 的普通文件。"
        );
        let raw = fs::read_to_string(path)
            .map_err(|e| SessoraError::new("CONFIG_INVALID", e.to_string()))?;
        let mut value: Settings = serde_json::from_str(&raw).map_err(|_| {
            SessoraError::new(
                "CONFIG_INVALID",
                "Agent 设置格式无效，请检查 agent-settings.json。",
            )
        })?;
        demand!(
            value.version == 1
                && value.revision <= 9_007_199_254_740_991
                && value
                    .agents
                    .keys()
                    .all(|kind| AGENT_HARNESSES.contains(&kind.as_str())),
            "CONFIG_INVALID",
            "Agent 设置格式无效。"
        );
        for (kind, policy) in Settings::default().agents {
            value.agents.entry(kind).or_insert(policy);
        }
        Ok(value)
    }
    pub fn snapshot(&self) -> Value {
        serde_json::to_value(self.value.lock().unwrap().clone()).unwrap()
    }
    pub fn revision(&self) -> u64 {
        self.value.lock().unwrap().revision
    }
    pub fn sharing(&self, kind: &str) -> bool {
        self.value
            .lock()
            .unwrap()
            .agents
            .get(kind)
            .map_or(true, |policy| policy.share)
    }
    pub fn collects(&self, source: &Source) -> bool {
        self.value
            .lock()
            .unwrap()
            .agents
            .get(source_agent(source))
            .map_or(true, |policy| policy.collect)
    }
    pub fn update(&self, params: &Value) -> Result<Value> {
        let mut current = self.value.lock().unwrap();
        demand!(
            params["base_revision"].as_u64() == Some(current.revision)
                && Self::read(&self.path)? == *current,
            "CONFLICT",
            "Agent 设置已在其他窗口更改，请刷新后重试。"
        );
        let mut next = current.clone();
        let policy = next
            .agents
            .get_mut(params["harness"].as_str().unwrap_or(""))
            .ok_or_else(|| SessoraError::new("INVALID_PARAMS", "Unknown Agent"))?;
        if let Some(collect) = params["collect"].as_bool() {
            policy.collect = collect;
        }
        if let Some(share) = params["share"].as_bool() {
            policy.share = share;
        }
        if next == *current {
            return Ok(json!(next));
        }
        next.revision += 1;
        let temp = format!("{}.{}.tmp", self.path, id("settings"));
        let result = (|| -> Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&temp)
                .map_err(|e| SessoraError::new("IO", e.to_string()))?;
            file.write_all((serde_json::to_string_pretty(&next).unwrap() + "\n").as_bytes())
                .and_then(|_| file.sync_all())
                .map_err(|e| SessoraError::new("IO", e.to_string()))?;
            demand!(
                Self::read(&self.path)? == *current,
                "CONFLICT",
                "Agent 设置刚被修改，请刷新后重试。"
            );
            fs::rename(&temp, &self.path).map_err(|e| SessoraError::new("IO", e.to_string()))?;
            Ok(())
        })();
        let _ = fs::remove_file(&temp);
        result?;
        *current = next;
        Ok(json!(*current))
    }
}
