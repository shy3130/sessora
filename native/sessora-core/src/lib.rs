pub mod config;
pub mod agent_settings;
pub mod error;
pub mod project_groups;
pub mod types;
pub mod util;
pub mod validation;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SCHEMA_VERSION: i64 = 5;

pub fn is_sessora_disabled() -> bool {
    matches!(
        std::env::var("SESSORA_OFF").ok().as_deref().map(str::to_ascii_lowercase).as_deref(),
        Some("1" | "true")
    )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::os::unix::fs as unix_fs;

    use crate::project_groups::{project_groups, GroupRow, ProjectRow};
    use crate::types::Scope;
    use crate::util::{issue_token, real_within, redact, verify_token, within};

    #[test]
    fn token_roundtrip_and_tamper_rejection() {
        let secret = "0123456789abcdef0123456789abcdef";
        let scope = Scope {
            project_id: Some("proj_1".into()),
            receiver: Some("zcode".into()),
            ..Default::default()
        };
        let signed = issue_token(secret, &scope);
        let verified = verify_token(secret, &signed).expect("valid token");
        assert_eq!(verified, scope);
        assert!(verify_token("wrong-secret", &signed).is_err());
        assert!(verify_token(secret, &format!("{signed}x")).is_err());
    }

    #[test]
    fn redact_secrets() {
        let raw = "key=sk-1234567890abcdef1234 token=ghp_1234567890123456789012 Bearer abcdef1234567890 api_key=mysecretvalue1234";
        let out = redact(raw);
        assert!(!out.contains("sk-1234567890abcdef1234"));
        assert!(!out.contains("ghp_1234567890123456789012"));
        assert!(!out.contains("abcdef1234567890"));
        assert!(!out.contains("mysecretvalue1234"));
        assert!(out.contains("[REDACTED]"));
    }

    #[test]
    fn path_confinement_rejects_symlinks() {
        let base = std::env::temp_dir().join(format!("sessora-core-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let root = base.join("root");
        let outside = base.join("outside");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&outside).unwrap();
        let target = outside.join("secret.txt");
        fs::write(&target, "top-secret").unwrap();
        let link = root.join("escape");
        unix_fs::symlink(&target, &link).unwrap();

        assert!(within("/a/b", "/a/b/c"));
        assert!(!within("/a/b", "/a/bc"));
        assert!(real_within(root.to_str().unwrap(), root.to_str().unwrap()).is_ok());
        assert!(real_within(root.to_str().unwrap(), link.to_str().unwrap()).is_err());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn project_groups_longest_prefix_and_fallbacks() {
        let projects = vec![
            ProjectRow {
                id: "p_parent".into(),
                name: "Parent".into(),
                allowed_roots_json: r#"["/repo"]"#.into(),
            },
            ProjectRow {
                id: "p_child".into(),
                name: "Child".into(),
                allowed_roots_json: r#"["/repo/sub"]"#.into(),
            },
        ];
        let rows = vec![
            GroupRow {
                cwd: Some("/repo/sub/app".into()),
                harness: "codex".into(),
                count: 3,
                updated_at: Some("2026-01-02T00:00:00Z".into()),
            },
            GroupRow {
                cwd: Some("/other/work".into()),
                harness: "dsh".into(),
                count: 2,
                updated_at: None,
            },
            GroupRow {
                cwd: None,
                harness: "claude".into(),
                count: 1,
                updated_at: None,
            },
        ];
        let groups = project_groups(&rows, &projects);
        assert_eq!(groups[0].key, "project:p_child");
        assert_eq!(groups[0].count, 3);
        assert!(groups.iter().any(|g| g.key == "directory:/other/work" && g.name == "work"));
        assert!(groups.iter().any(|g| g.key == "unknown" && g.count == 1));
    }
}
