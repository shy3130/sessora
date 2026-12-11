use std::cmp::Ordering;
use std::time::Duration;

use serde_json::{json, Value};

use sessora_core::error::{Result, SessoraError};
use sessora_core::util::now_iso;
use sessora_core::VERSION;

pub const RELEASES_URL: &str = "https://github.com/shy3130/sessora/releases";
const DEFAULT_LATEST_API_URL: &str = "https://api.github.com/repos/shy3130/sessora/releases/latest";
const DEFAULT_LATEST_WEB_URL: &str = "https://github.com/shy3130/sessora/releases/latest";

pub fn idle_payload() -> Value {
    json!({
        "status": "idle",
        "current_version": VERSION,
        "latest_version": Value::Null,
        "has_update": false,
        "release_url": RELEASES_URL,
        "releases_url": RELEASES_URL,
        "release_name": Value::Null,
        "published_at": Value::Null,
        "checked_at": Value::Null,
    })
}

fn normalize_version(raw: &str) -> String {
    raw.trim().trim_start_matches(['v', 'V']).to_string()
}

#[derive(Debug, Eq, PartialEq)]
struct SemVer {
    major: u64,
    minor: u64,
    patch: u64,
    pre: Option<String>,
}

fn parse_semver(raw: &str) -> Option<SemVer> {
    let stripped = normalize_version(raw);
    let without_build = stripped.split('+').next().unwrap_or("");
    let (core, pre) = match without_build.split_once('-') {
        Some((c, p)) if !p.is_empty() => (c, Some(p.to_string())),
        _ => (without_build, None),
    };
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(SemVer { major, minor, patch, pre })
}

fn cmp_prerelease(a: &str, b: &str) -> Ordering {
    let mut ai = a.split('.');
    let mut bi = b.split('.');
    loop {
        match (ai.next(), bi.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let ord = match (x.parse::<u64>(), y.parse::<u64>()) {
                    (Ok(nx), Ok(ny)) => nx.cmp(&ny),
                    (Ok(_), Err(_)) => Ordering::Less,
                    (Err(_), Ok(_)) => Ordering::Greater,
                    (Err(_), Err(_)) => x.cmp(y),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

pub fn is_newer_version(latest: &str, current: &str) -> bool {
    let (Some(l), Some(c)) = (parse_semver(latest), parse_semver(current)) else {
        return false;
    };
    match (l.major, l.minor, l.patch).cmp(&(c.major, c.minor, c.patch)) {
        Ordering::Greater => true,
        Ordering::Less => false,
        Ordering::Equal => match (l.pre.as_deref(), c.pre.as_deref()) {
            (None, Some(_)) => true,
            (Some(_), None) | (None, None) => false,
            (Some(lp), Some(cp)) => cmp_prerelease(lp, cp) == Ordering::Greater,
        },
    }
}

pub fn sanitize_release_url(candidate: Option<&str>) -> String {
    let Some(raw) = candidate.map(str::trim) else {
        return RELEASES_URL.to_string();
    };
    if raw == RELEASES_URL || raw.starts_with("https://github.com/shy3130/sessora/releases/") {
        raw.to_string()
    } else {
        RELEASES_URL.to_string()
    }
}

fn build_result(
    current: &str,
    latest_raw: &str,
    release_url: Option<&str>,
    release_name: Option<&str>,
    published_at: Option<&str>,
) -> Result<Value> {
    let latest = normalize_version(latest_raw);
    if parse_semver(&latest).is_none() {
        return Err(SessoraError::new(
            "UPDATE_PARSE_FAILED",
            "无法解析远端版本号，请稍后重试或直接查看发布页。",
        ));
    }
    let has_update = is_newer_version(&latest, current);
    Ok(json!({
        "status": if has_update { "update_available" } else { "up_to_date" },
        "current_version": current,
        "latest_version": latest,
        "has_update": has_update,
        "release_url": sanitize_release_url(release_url),
        "releases_url": RELEASES_URL,
        "release_name": release_name.map(str::trim).filter(|s| !s.is_empty()),
        "published_at": published_at.map(str::trim).filter(|s| !s.is_empty()),
        "checked_at": now_iso(),
    }))
}

pub fn parse_release_payload(body: &str, current: &str) -> Result<Value> {
    let parsed: Value = serde_json::from_str(body).map_err(|_| {
        SessoraError::new("UPDATE_PARSE_FAILED", "GitHub 返回内容无法解析，请稍后重试。")
    })?;
    let tag = parsed["tag_name"].as_str().unwrap_or("");
    build_result(
        current,
        tag,
        parsed["html_url"].as_str(),
        parsed["name"].as_str(),
        parsed["published_at"].as_str(),
    )
}

pub fn extract_tag_from_redirect_url(url: &str) -> Option<String> {
    let trimmed = url.trim().trim_end_matches('/');
    let (_, tag) = trimmed.rsplit_once("/releases/tag/")?;
    let tag = tag.split(['?', '#']).next().unwrap_or("").trim();
    if tag.is_empty() {
        None
    } else {
        Some(tag.to_string())
    }
}

async fn fetch_via_api(url: &str) -> Result<String> {
    let ua = format!("sessora/{VERSION}");
    let mut cmd = tokio::process::Command::new("curl");
    cmd.args([
        "-fsSL",
        "--max-time",
        "6",
        "-H",
        "Accept: application/vnd.github+json",
        "-H",
        &format!("User-Agent: {ua}"),
        url,
    ])
    .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(8), cmd.output())
        .await
        .map_err(|_| {
            SessoraError::new("UPDATE_CHECK_FAILED", "检查更新超时，请检查网络或代理后重试。")
        })?
        .map_err(|_| {
            SessoraError::new("UPDATE_CHECK_FAILED", "无法调用本机 curl 检查更新，请直接查看发布页。")
        })?;
    if !output.status.success() {
        return Err(SessoraError::new(
            "UPDATE_CHECK_FAILED",
            "暂时无法连接 GitHub 检查更新，请检查网络或代理后重试。",
        ));
    }
    String::from_utf8(output.stdout).map_err(|_| {
        SessoraError::new("UPDATE_PARSE_FAILED", "GitHub 返回内容格式异常，请稍后重试。")
    })
}

async fn fetch_via_redirect(url: &str) -> Result<(String, String)> {
    let ua = format!("sessora/{VERSION}");
    let mut cmd = tokio::process::Command::new("curl");
    cmd.args([
        "-fsSIL",
        "--max-time",
        "6",
        "-o",
        "/dev/null",
        "-w",
        "%{url_effective}",
        "-H",
        &format!("User-Agent: {ua}"),
        url,
    ])
    .kill_on_drop(true);
    let output = tokio::time::timeout(Duration::from_secs(8), cmd.output())
        .await
        .map_err(|_| {
            SessoraError::new("UPDATE_CHECK_FAILED", "检查更新超时，请检查网络或代理后重试。")
        })?
        .map_err(|_| {
            SessoraError::new("UPDATE_CHECK_FAILED", "暂时无法连接 GitHub 检查更新，请检查网络或代理后重试。")
        })?;
    if !output.status.success() {
        return Err(SessoraError::new(
            "UPDATE_CHECK_FAILED",
            "暂时无法连接 GitHub 检查更新，请检查网络或代理后重试。",
        ));
    }
    let effective = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let tag = extract_tag_from_redirect_url(&effective).ok_or_else(|| {
        SessoraError::new("UPDATE_PARSE_FAILED", "尚未发现正式发布版本，可直接打开发布页查看。")
    })?;
    Ok((tag, effective))
}

pub async fn check_latest_release() -> Result<Value> {
    let custom_url = std::env::var("SESSORA_UPDATE_URL")
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let api_url = custom_url.as_deref().unwrap_or(DEFAULT_LATEST_API_URL);
    match fetch_via_api(api_url).await {
        Ok(body) => parse_release_payload(&body, VERSION),
        Err(api_err) => {
            // Only fall back to GitHub web redirect when using the default endpoint (e.g. API rate limit).
            if custom_url.is_some() {
                return Err(api_err);
            }
            match fetch_via_redirect(DEFAULT_LATEST_WEB_URL).await {
                Ok((tag, effective_url)) => {
                    build_result(VERSION, &tag, Some(&effective_url), Some(&tag), None)
                }
                Err(_) => Err(api_err),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_stable_and_prerelease() {
        assert!(is_newer_version("0.0.2", "0.0.1"));
        assert!(is_newer_version("v0.1.0", "0.0.9"));
        assert!(is_newer_version("1.0.0", "0.9.9"));
        assert!(is_newer_version("0.1.0", "0.1.0-rc.1"));
        assert!(is_newer_version("0.1.0-rc.2", "0.1.0-rc.1"));
        assert!(is_newer_version("0.1.0-beta.10", "0.1.0-beta.2"));

        assert!(!is_newer_version("v0.0.1", "0.0.1"));
        assert!(!is_newer_version("0.0.1", "0.0.2"));
        assert!(!is_newer_version("0.1.0-rc.1", "0.1.0"));
        assert!(!is_newer_version("not-a-version", "0.0.1"));
    }

    #[test]
    fn parse_release_payload_detects_update_and_sanitizes_url() {
        let body = r#"{
            "tag_name": "v0.2.0",
            "name": "Sessora v0.2.0",
            "html_url": "https://github.com/shy3130/sessora/releases/tag/v0.2.0",
            "published_at": "2026-12-12T10:00:00Z"
        }"#;
        let res = parse_release_payload(body, "0.0.1").unwrap();
        assert_eq!(res["status"], "update_available");
        assert_eq!(res["has_update"], true);
        assert_eq!(res["latest_version"], "0.2.0");
        assert_eq!(res["release_url"], "https://github.com/shy3130/sessora/releases/tag/v0.2.0");

        let untrusted = r#"{
            "tag_name": "v0.0.1",
            "html_url": "https://evil.example/download"
        }"#;
        let same = parse_release_payload(untrusted, "0.0.1").unwrap();
        assert_eq!(same["status"], "up_to_date");
        assert_eq!(same["has_update"], false);
        assert_eq!(same["release_url"], RELEASES_URL);
    }

    #[test]
    fn extract_tag_from_redirect_url_works() {
        assert_eq!(
            extract_tag_from_redirect_url("https://github.com/shy3130/sessora/releases/tag/v0.1.3"),
            Some("v0.1.3".to_string())
        );
        assert_eq!(
            extract_tag_from_redirect_url("https://github.com/shy3130/sessora/releases"),
            None
        );
    }
}
