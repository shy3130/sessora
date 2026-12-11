use std::{fs, os::unix::fs::symlink, path::Path, process::Stdio, time::Duration};

use serde_json::{json, Value};
use sessora_core::util::id;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::{sleep, timeout},
};

const BINARY: &str = env!("CARGO_BIN_EXE_sessora");

async fn cli(center: &Path, args: &[&str]) -> Value {
    let output = Command::new(BINARY)
        .args(args)
        .arg("--home")
        .arg(center)
        .output()
        .await
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[tokio::test]
async fn single_binary_serves_cli_mcp_ui_and_existing_codex_hooks() {
    let root = std::env::temp_dir().join(&id("ss-rt")[..13]);
    let center = root.join("c");
    let project = root.join("project");
    fs::create_dir_all(&center).unwrap();
    fs::create_dir(&project).unwrap();
    fs::write(
        center.join("config.json"),
        "{\"version\":1,\"poll_ms\":60000,\"sources\":[]}",
    )
    .unwrap();
    let legacy = b"archived execution data";
    fs::write(center.join("messages.db"), legacy).unwrap();
    assert_eq!(cli(&center, &["version"]).await["runtime"], "rust");
    assert_eq!(
        cli(&center, &["init"]).await["schema"],
        sessora_core::SCHEMA_VERSION
    );
    assert!(!center.join("daemon.sock").exists());
    let mut daemon = Command::new(BINARY)
        .args(["daemon", "run", "--home"])
        .arg(&center)
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    timeout(Duration::from_secs(5), async {
        while !center.join("daemon.sock").exists() {
            assert!(daemon.try_wait().unwrap().is_none());
            sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    let pid = "rust-project";
    let cmd = [
        "project",
        "create",
        "--root",
        project.to_str().unwrap(),
        "--id",
        pid,
    ];
    assert_eq!(cli(&center, &cmd).await["id"], pid);
    let overview = cli(
        &center,
        &["project", "context", "--project", pid, "--direct"],
    )
    .await;
    assert_eq!(overview["project"]["id"], pid);
    let launcher = Command::new(BINARY)
        .args(["ui", "--port", "0", "--no-open", "--home"])
        .arg(&center)
        .output()
        .await
        .unwrap();
    assert!(launcher.status.success());
    let status = String::from_utf8_lossy(&launcher.stdout);
    assert!(status.contains("已就绪") && !status.contains("#access="));
    let browser = cli(&center, &["ui", "--port", "0"]).await;
    assert!(browser["url"]
        .as_str()
        .unwrap()
        .starts_with("http://127.0.0.1:"));

    let old_hook = root.join("sessora-hook");
    symlink(BINARY, &old_hook).unwrap();
    let mut hook = Command::new(&old_hook)
        .arg("--home")
        .arg(&center)
        .args(["--project", pid])
        .env_remove("SESSORA_OFF")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    hook.stdin
        .take()
        .unwrap()
        .write_all(
            serde_json::to_string(&json!({
                "hook_event_name":"SessionStart", "session_id":"rust-codex", "cwd":project,
            }))
            .unwrap()
            .as_bytes(),
        )
        .await
        .unwrap();
    let hook = timeout(Duration::from_secs(5), hook.wait_with_output())
        .await
        .unwrap()
        .unwrap();
    assert!(hook.status.success());
    let hook_reply: Value = serde_json::from_slice(&hook.stdout).unwrap();
    assert!(hook_reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap()
        .contains(pid));

    let mut mcp = Command::new(BINARY)
        .args(["mcp", "--project", pid, "--receiver", "zcode", "--home"])
        .arg(&center)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut input = mcp.stdin.take().unwrap();
    let mut output = BufReader::new(mcp.stdout.take().unwrap()).lines();
    for request in [
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"rust-test","version":"1"}}}),
        json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"project_context","arguments":{}}}),
    ] {
        input
            .write_all(format!("{request}\n").as_bytes())
            .await
            .unwrap();
        let line = timeout(Duration::from_secs(5), output.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        let reply: Value = serde_json::from_str(&line).unwrap();
        assert!(reply.get("error").is_none(), "{reply}");
        if reply["id"] == 2 {
            let context: Value =
                serde_json::from_str(reply["result"]["content"][0]["text"].as_str().unwrap())
                    .unwrap();
            assert_eq!(context["project"]["id"], pid);
        }
    }
    drop(input);
    assert!(timeout(Duration::from_secs(5), mcp.wait())
        .await
        .unwrap()
        .unwrap()
        .success());
    assert_eq!(fs::read(center.join("messages.db")).unwrap(), legacy);
    cli(&center, &["daemon", "stop"]).await;
    assert!(timeout(Duration::from_secs(5), daemon.wait())
        .await
        .unwrap()
        .unwrap()
        .success());
    fs::remove_dir_all(root).unwrap();
}
