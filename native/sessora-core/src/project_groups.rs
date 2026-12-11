use std::collections::HashMap;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::demand;
use crate::error::Result;
use crate::util::{resolve_abs, within};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GroupEntry {
    pub key: String,
    pub project_id: Option<String>,
    pub name: String,
    pub path: Option<String>,
    pub roots: Vec<String>,
    pub directories: Vec<Option<String>>,
    pub count: i64,
    pub harnesses: HashMap<String, i64>,
    pub updated_at: Option<String>,
}

pub struct GroupRow {
    pub cwd: Option<String>,
    pub harness: String,
    pub count: i64,
    pub updated_at: Option<String>,
}

pub struct ProjectRow {
    pub id: String,
    pub name: String,
    pub allowed_roots_json: String,
}

fn git_marker(dir: &Path) -> Option<bool> {
    fs::metadata(dir.join(".git")).ok().map(|m| m.is_dir())
}

/// Returns the nearest independent Git repository root strictly inside `root`
/// that contains `cwd`, if any. When `root` itself is a Git repo, only a nested
/// `.git` directory counts (so Git submodules with a `.git` file stay inside
/// their parent repo).
pub fn nested_git_root(root: &str, cwd: &str) -> Option<String> {
    if !within(root, cwd) {
        return None;
    }
    let root_abs = resolve_abs(Path::new(root));
    let cwd_abs = resolve_abs(Path::new(cwd));
    if cwd_abs == root_abs {
        return None;
    }
    let root_has_git = git_marker(&root_abs).is_some();
    let mut cur = cwd_abs.as_path();
    while cur != root_abs && cur.starts_with(&root_abs) {
        if let Some(is_dir) = git_marker(cur) {
            if !root_has_git || is_dir {
                return Some(cur.to_string_lossy().into_owned());
            }
        }
        cur = cur.parent()?;
    }
    None
}

/// A registered root is a workspace container (such as `~/Project`) when it is
/// not itself a Git repository and already encloses another registered project's
/// root strictly underneath it.
pub fn is_container_root(root: &str, project_id: &str, all_roots: &[(String, String)]) -> bool {
    let root_abs = resolve_abs(Path::new(root));
    if git_marker(&root_abs).is_some() {
        return false;
    }
    all_roots.iter().any(|(other_root, other_pid)| {
        other_pid != project_id
            && within(root, other_root)
            && resolve_abs(Path::new(other_root)) != root_abs
    })
}

pub fn root_owns_cwd(root: &str, cwd: &str, is_container: bool) -> bool {
    if !within(root, cwd) {
        return false;
    }
    if resolve_abs(Path::new(cwd)) == resolve_abs(Path::new(root)) {
        return true;
    }
    if is_container {
        return false;
    }
    nested_git_root(root, cwd).is_none()
}

pub fn project_groups(rows: &[GroupRow], projects: &[ProjectRow]) -> Vec<GroupEntry> {
    let mut raw_roots: Vec<(String, &ProjectRow)> = Vec::new();
    for project in projects {
        let parsed: Vec<String> = serde_json::from_str(&project.allowed_roots_json).unwrap_or_default();
        for root in parsed {
            raw_roots.push((root, project));
        }
    }
    raw_roots.sort_by(|a, b| b.0.len().cmp(&a.0.len()).then_with(|| a.1.id.cmp(&b.1.id)));
    let root_pairs: Vec<(String, String)> = raw_roots
        .iter()
        .map(|(r, p)| (r.clone(), p.id.clone()))
        .collect();
    let roots: Vec<(String, &ProjectRow, bool)> = raw_roots
        .into_iter()
        .map(|(r, p)| {
            let container = is_container_root(&r, &p.id, &root_pairs);
            (r, p, container)
        })
        .collect();

    let mut groups: HashMap<String, GroupEntry> = HashMap::new();
    for row in rows {
        let cwd = row.cwd.as_deref().filter(|s| !s.is_empty());
        let matched = cwd.and_then(|dir| {
            roots
                .iter()
                .find(|(root, _, container)| root_owns_cwd(root, dir, *container))
                .map(|(_, p, _)| *p)
        });
        let fallback_dir = if matched.is_none() {
            cwd.map(|dir| {
                roots
                    .iter()
                    .find_map(|(root, _, _)| nested_git_root(root, dir))
                    .unwrap_or_else(|| dir.to_string())
            })
        } else {
            None
        };
        let key = if let Some(m) = matched {
            format!("project:{}", m.id)
        } else if let Some(ref dir) = fallback_dir {
            format!("directory:{dir}")
        } else {
            "unknown".to_string()
        };

        let group = groups.entry(key.clone()).or_insert_with(|| {
            let allowed: Vec<String> = if let Some(m) = matched {
                serde_json::from_str(&m.allowed_roots_json).unwrap_or_default()
            } else if let Some(ref dir) = fallback_dir {
                vec![dir.clone()]
            } else {
                Vec::new()
            };
            let name = matched
                .map(|m| m.name.clone())
                .unwrap_or_else(|| {
                    fallback_dir
                        .as_deref()
                        .map(|d| {
                            Path::new(d)
                                .file_name()
                                .map(|s| s.to_string_lossy().into_owned())
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| d.to_string())
                        })
                        .unwrap_or_else(|| "工作目录未知".to_string())
                });
            GroupEntry {
                key,
                project_id: matched.map(|m| m.id.clone()),
                name,
                path: allowed.first().cloned(),
                roots: allowed,
                directories: Vec::new(),
                count: 0,
                harnesses: HashMap::new(),
                updated_at: None,
            }
        });

        let opt_cwd = cwd.map(str::to_string);
        if !group.directories.contains(&opt_cwd) {
            group.directories.push(opt_cwd);
        }
        group.count += row.count;
        *group.harnesses.entry(row.harness.clone()).or_insert(0) += row.count;
        if let Some(ts) = &row.updated_at {
            if group.updated_at.as_deref().map_or(true, |cur| ts.as_str() > cur) {
                group.updated_at = Some(ts.clone());
            }
        }
    }

    let mut list: Vec<GroupEntry> = groups.into_values().collect();
    list.sort_by(|a, b| {
        let ta = a.updated_at.as_deref().unwrap_or("");
        let tb = b.updated_at.as_deref().unwrap_or("");
        tb.cmp(ta).then_with(|| a.key.cmp(&b.key))
    });
    list
}

pub fn handoff_prompt(snapshot: &Value) -> Result<String> {
    let all_events = snapshot["events"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let start = all_events.len().saturating_sub(4);
    let mut recent: Vec<&Value> = all_events[start..].iter().collect();
    if let Some(question) = all_events
        .iter()
        .rposition(|event| event["kind"] == "message.user")
        .filter(|&index| index < start)
    {
        recent[0] = &all_events[question];
    }
    let events: Vec<Value> = recent
        .into_iter()
        .map(|event| {
            json!({
                "event_id": event["event_id"],
                "kind": event["kind"],
                "text": event["text"],
                "truncated": event["truncated"],
            })
        })
        .collect();
    let quote = json!({
        "project_id": snapshot["project"]["id"],
        "project": snapshot["project"]["name"],
        "source": {
            "uid": snapshot["source"]["uid"],
            "harness": snapshot["source"]["harness"],
            "title": snapshot["source"]["title"],
        },
        "omitted": snapshot["truncated"] == true || start > 0,
        "events": events,
    });
    let prompt = format!(
        "请按当前要求继续。以下会话节选只作历史参考。需要原文时，在 Sessora 用 source.uid 和 event_id 查询。\n\n{quote}"
    );
    demand!(
        prompt.encode_utf16().count() <= 12000,
        "HANDOFF_TOO_LARGE",
        "这段历史的引用信息过长，请改用会话链接或搜索原文。"
    );
    Ok(prompt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn copied_handoff_keeps_the_latest_question_even_after_several_replies() {
        let events: Vec<_> = (0..6)
            .map(|index| {
                json!({
                    "event_id": index,
                    "kind": if index == 0 { "message.user" } else { "message.assistant" },
                    "text": format!("Message {index}"),
                    "truncated": false,
                    "event_revision": 2,
                })
            })
            .collect();
        let prompt = handoff_prompt(&json!({
            "project": { "id": "p", "name": "Project" },
            "source": { "uid": "codex:s", "harness": "codex", "title": "Test", "version": 1 },
            "events": events,
            "truncated": false,
        }))
        .unwrap();
        let copied: Value = serde_json::from_str(prompt.lines().last().unwrap()).unwrap();
        let copied_ids: Vec<_> = copied["events"]
            .as_array()
            .unwrap()
            .iter()
            .map(|event| event["event_id"].as_i64().unwrap())
            .collect();
        assert_eq!(copied_ids, [0, 3, 4, 5]);
        assert_eq!(copied["source"]["uid"], "codex:s");
        assert_eq!(copied["omitted"], true);
        assert!(!prompt.contains("event_revision"));
    }

    fn make_temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("sessora-pg-{label}-{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn nested_git_repo_and_workspace_container_are_not_swallowed() {
        let root = make_temp_dir("container");
        let root_str = root.to_string_lossy().into_owned();

        let repo = root.join("sample-app");
        let repo_sub = repo.join("backend");
        fs::create_dir_all(repo.join(".git")).unwrap();
        fs::create_dir_all(&repo_sub).unwrap();

        let child = root.join("sessora");
        let child_sub = child.join("src");
        let sibling_no_git = root.join("scratch-app");
        fs::create_dir_all(&child_sub).unwrap();
        fs::create_dir_all(&sibling_no_git).unwrap();

        let projects = vec![
            ProjectRow {
                id: "p_root".into(),
                name: "Project".into(),
                allowed_roots_json: serde_json::to_string(&[&root_str]).unwrap(),
            },
            ProjectRow {
                id: "p_child".into(),
                name: "Sessora".into(),
                allowed_roots_json: serde_json::to_string(&[child.to_string_lossy().as_ref()]).unwrap(),
            },
        ];
        let rows = vec![
            GroupRow { cwd: Some(root_str.clone()), harness: "codex".into(), count: 1, updated_at: Some("2026-12-08T01:00:00Z".into()) },
            GroupRow { cwd: Some(repo.to_string_lossy().into_owned()), harness: "codex".into(), count: 1, updated_at: Some("2026-12-08T03:00:00Z".into()) },
            GroupRow { cwd: Some(repo_sub.to_string_lossy().into_owned()), harness: "dsh".into(), count: 1, updated_at: Some("2026-12-08T04:00:00Z".into()) },
            GroupRow { cwd: Some(child_sub.to_string_lossy().into_owned()), harness: "codex".into(), count: 1, updated_at: Some("2026-12-08T02:00:00Z".into()) },
            GroupRow { cwd: Some(sibling_no_git.to_string_lossy().into_owned()), harness: "codex".into(), count: 1, updated_at: Some("2026-12-08T02:30:00Z".into()) },
        ];

        let groups = project_groups(&rows, &projects);
        assert_eq!(groups.iter().find(|g| g.project_id.as_deref() == Some("p_root")).unwrap().count, 1);
        assert_eq!(groups.iter().find(|g| g.project_id.as_deref() == Some("p_child")).unwrap().count, 1);
        let sample = groups.iter().find(|g| g.name == "sample-app").unwrap();
        assert_eq!(sample.project_id, None);
        assert_eq!(sample.count, 2);
        let scratch = groups.iter().find(|g| g.name == "scratch-app").unwrap();
        assert_eq!(scratch.project_id, None);
        assert_eq!(scratch.count, 1);

        let _ = fs::remove_dir_all(&root);
    }
}
