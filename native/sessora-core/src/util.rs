use std::fs::{self, File};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine as _;
use chrono::{SecondsFormat, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::demand;
use crate::error::{Result, SessoraError};
use crate::types::Scope;

pub fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn id(prefix: &str) -> String {
    format!("{prefix}_{}", Uuid::new_v4())
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

pub fn stable_id(value: &serde_json::Value) -> String {
    let serialized = serde_json::to_string(value).unwrap_or_default();
    sha256_hex(serialized.as_bytes())
}

pub fn random_bytes_32() -> Result<[u8; 32]> {
    let mut buf = [0u8; 32];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut buf))
        .map_err(|e| SessoraError::new("INTERNAL", format!("CSPRNG read failed: {e}")))?;
    Ok(buf)
}

pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        let h = Sha256::digest(key);
        k[..32].copy_from_slice(&h);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Serialize, Deserialize)]
struct TokenClaims {
    scope: Scope,
    exp: i64,
}

pub fn issue_token(secret: &str, scope: &Scope) -> String {
    let claims = TokenClaims {
        scope: scope.clone(),
        exp: now_ms() + 60_000,
    };
    let payload = URL_SAFE_NO_PAD.encode(serde_json::to_vec(&claims).unwrap_or_default());
    let mac = hmac_sha256(secret.as_bytes(), payload.as_bytes());
    format!("{payload}.{}", URL_SAFE_NO_PAD.encode(mac))
}

pub fn verify_token(secret: &str, signed: &str) -> Result<Scope> {
    let (payload, sig) = signed
        .split_once('.')
        .ok_or_else(|| SessoraError::new("UNAUTHORIZED", "Missing access capability"))?;
    demand!(!payload.is_empty() && !sig.is_empty(), "UNAUTHORIZED", "Missing access capability");
    let expected = hmac_sha256(secret.as_bytes(), payload.as_bytes());
    let actual = URL_SAFE_NO_PAD
        .decode(sig.as_bytes())
        .map_err(|_| SessoraError::new("UNAUTHORIZED", "Invalid capability"))?;
    demand!(constant_time_eq(&actual, &expected), "UNAUTHORIZED", "Invalid capability");
    let decoded_bytes = URL_SAFE_NO_PAD
        .decode(payload.as_bytes())
        .map_err(|_| SessoraError::new("UNAUTHORIZED", "Invalid capability"))?;
    let claims: TokenClaims = serde_json::from_slice(&decoded_bytes)
        .map_err(|_| SessoraError::new("UNAUTHORIZED", "Invalid capability"))?;
    demand!(claims.exp > now_ms(), "UNAUTHORIZED", "Capability expired");
    Ok(claims.scope)
}

pub fn redact(value: &str) -> String {
    static RE1: OnceLock<Regex> = OnceLock::new();
    static RE2: OnceLock<Regex> = OnceLock::new();
    static RE3: OnceLock<Regex> = OnceLock::new();

    let re1 = RE1.get_or_init(|| {
        Regex::new(r"\b(?:sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9_]{20,})\b").unwrap()
    });
    let re2 = RE2.get_or_init(|| {
        Regex::new(r"(?i)\b(Bearer\s+)[A-Za-z0-9._~+/-]{12,}").unwrap()
    });
    let re3 = RE3.get_or_init(|| {
        Regex::new(r#"(?i)((?:api[_-]?key|access[_-]?token|password|secret)\s*[=:]\s*["']?)[A-Za-z0-9_./+~-]{12,}"#).unwrap()
    });

    let step1 = re1.replace_all(value, "[REDACTED]");
    let step2 = re2.replace_all(&step1, "${1}[REDACTED]");
    re3.replace_all(&step2, "${1}[REDACTED]").into_owned()
}

pub fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(Component::RootDir.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !out.has_root() {
                    out.push("..");
                }
            }
            Component::Normal(s) => out.push(s),
        }
    }
    if out.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        out
    }
}

pub fn resolve_abs(input: &Path) -> PathBuf {
    if input.is_absolute() {
        normalize_lexical(input)
    } else if let Ok(cwd) = std::env::current_dir() {
        normalize_lexical(&cwd.join(input))
    } else {
        normalize_lexical(input)
    }
}

pub fn canonical_fallback(input: &Path) -> PathBuf {
    let abs = resolve_abs(input);
    fs::canonicalize(&abs).unwrap_or(abs)
}

pub fn within(root: &str, candidate: &str) -> bool {
    let r = resolve_abs(Path::new(root));
    let c = resolve_abs(Path::new(candidate));
    c.starts_with(&r)
}

pub fn real_within(root: &str, candidate: &str) -> Result<String> {
    let real_root = fs::canonicalize(root)
        .map_err(|e| SessoraError::new("NOT_FOUND", format!("Cannot resolve root {root}: {e}")))?;
    let real_cand = fs::canonicalize(candidate)
        .map_err(|e| SessoraError::new("NOT_FOUND", format!("Cannot resolve path {candidate}: {e}")))?;
    demand!(
        real_cand.starts_with(&real_root),
        "FORBIDDEN",
        "Source path escapes its configured root"
    );
    Ok(real_cand.to_string_lossy().into_owned())
}

pub fn clamp_chars(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}
