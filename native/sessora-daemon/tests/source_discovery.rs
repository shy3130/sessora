use std::fs;
use std::path::Path;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::time::{sleep, timeout};

use sessora_core::config::paths;
use sessora_core::types::Scope;
use sessora_core::util::id;
use sessora_daemon::{client::DaemonClient, run_daemon, DaemonOptions};

const SESSION: &str = "11111111-1111-4111-8111-111111111111";
const PROMPT: &str = "Read this native fixture";

fn write_codex_history(root: &Path, project: &Path) {
    let sessions = root.join("sessions");
    fs::create_dir_all(&sessions).unwrap();
    let header = json!({
        "type": "session_meta",
        "timestamp": "2026-12-08T08:00:00Z",
        "payload": { "id": SESSION, "cwd": project, "cli_version": "0.174.0-alpha.17" }
    });
    let message =
        json!({ "type": "event_msg", "payload": { "type": "user_message", "message": PROMPT } });
    fs::write(
        sessions.join(format!("rollout-test-{SESSION}.jsonl")),
        format!("{header}\n{message}\n"),
    )
    .unwrap();
}

async fn assert_readable_source(client: &mut DaemonClient, source: &Value) {
    let source_id = source["id"].as_str().unwrap();
    let mut last_state = Value::Null;
    for _ in 0..120 {
        let status = client.call("sync.status", json!({}), false).await.unwrap();
        if let Some(state) = status["sources"]
            .as_array()
            .unwrap()
            .iter()
            .find(|state| state["id"] == source_id)
        {
            if state["health"] == "ok" && state["session_count"] == 1 {
                let uid = format!("{source_id}:{SESSION}");
                let result = client
                    .call(
                        "sessions.read",
                        json!({ "uid": uid, "messages_only": true }),
                        false,
                    )
                    .await
                    .unwrap();
                assert_eq!(result["events"][0]["text"], PROMPT);
                return;
            }
            last_state = state.clone();
        }
        sleep(Duration::from_millis(25)).await;
    }
    panic!("source {source_id} did not finish reading: {last_state}");
}

#[tokio::test]
async fn discover_and_add_sources_while_native_daemon_is_running() {
    let temp = std::env::temp_dir().join(&id("ss-src")[..15]);
    let user = temp.join("user");
    let home = temp.join("center").to_string_lossy().into_owned();
    let project = temp.join("project");
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&project).unwrap();
    let socket = paths(Some(&home)).socket;
    let mut client = DaemonClient::new(Some(&home), Scope::admin_scope());
    let daemon = tokio::spawn({
        let home = home.clone();
        let integration_user_home = Some(user.to_string_lossy().into_owned());
        async move {
            run_daemon(
                Some(&home),
                DaemonOptions {
                    integration_user_home,
                    ..Default::default()
                },
            )
            .await
        }
    });
    timeout(Duration::from_secs(3), async {
        while !Path::new(&socket).exists() {
            assert!(
                !daemon.is_finished(),
                "daemon exited before binding its socket"
            );
            sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .unwrap();
    let initial = client
        .call("sources.discover", json!({}), false)
        .await
        .unwrap();
    assert_eq!(initial["sources"], json!([]));

    write_codex_history(&user.join(".codex"), &project);
    let discovered = client
        .call("sources.discover", json!({}), false)
        .await
        .unwrap();
    assert_eq!(discovered["added"].as_array().unwrap().len(), 1);
    assert_readable_source(&mut client, &discovered["added"][0]).await;

    write_codex_history(&user.join("Codex 日志"), &project);
    let params = json!({ "harness": "codex", "root_path": "~/Codex 日志" });
    let added = client
        .call("sources.add", params.clone(), false)
        .await
        .unwrap();
    assert_eq!(added["added"].as_array().unwrap().len(), 1);
    let duplicate = client.call("sources.add", params, false).await.unwrap();
    assert_eq!(duplicate["added"], json!([]));
    assert_eq!(duplicate["sources"], added["sources"]);
    assert_readable_source(&mut client, &added["added"][0]).await;

    client.call("daemon.stop", json!({}), false).await.unwrap();
    timeout(Duration::from_secs(3), daemon)
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    fs::remove_dir_all(temp).unwrap();
}
