use serde_json::{json, Value};
use sessora_core::{
    agent_settings::{AgentSettings, AGENT_HARNESSES},
    config::paths,
    types::Scope,
    util::id,
};
use sessora_daemon::{client::DaemonClient, run_daemon, DaemonOptions};
use std::{fs, path::Path, time::Duration};
use tokio::time::{sleep, timeout};

#[tokio::test]
async fn native_agent_switches_control_live_receivers_scans_and_survive_restart() {
    let temp = std::env::temp_dir().join(&id("ss-ag")[..14]);
    let home = temp.join("c").to_string_lossy().into_owned();
    let user = temp.join("user");
    let project = temp.join("project");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&user).unwrap();
    fs::create_dir_all(&project).unwrap();
    let source = user.join(".codex");
    fs::create_dir_all(source.join("sessions")).unwrap();
    let session = "11111111-1111-4111-8111-111111111111";
    fs::write(source.join("sessions").join(format!("rollout-{session}.jsonl")), format!("{}\n{}\n",
        json!({"type":"session_meta","payload":{"id":session,"cwd":project,"cli_version":"0.174.0-alpha.17"}}),
        json!({"type":"event_msg","payload":{"type":"user_message","message":"Native Agent history"}}))).unwrap();
    fs::write(format!("{home}/config.json"), json!({"version":1,"poll_ms":60000,"sources":[{"id":"codex-local","harness":"codex","root_path":source,"read_mode":"business_readonly"}]}).to_string()).unwrap();
    let settings = AgentSettings::new(&home).unwrap();
    settings
        .update(&json!({"harness":"codex","collect":false,"base_revision":0}))
        .unwrap();

    for restart in 0..2 {
        let daemon = tokio::spawn({
            let home = home.clone();
            let user = user.to_string_lossy().into_owned();
            async move {
                run_daemon(
                    Some(&home),
                    DaemonOptions {
                        integration_user_home: Some(user),
                        ..Default::default()
                    },
                )
                .await
            }
        });
        let socket = paths(Some(&home)).socket;
        timeout(Duration::from_secs(5), async {
            while !Path::new(&socket).exists() {
                assert!(!daemon.is_finished());
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap();
        let mut client = DaemonClient::new(Some(&home), Scope::admin_scope());
        let mut value = client
            .call("agents.settings.get", json!({}), false)
            .await
            .unwrap();
        assert_eq!(value["agents"]["codex"]["collect"], false);
        assert_eq!(
            client
                .call("ingest.refresh", json!({"full":true}), false)
                .await
                .unwrap()["skipped"],
            true
        );
        assert_eq!(
            client
                .call("sources.discover", json!({}), false)
                .await
                .unwrap()["added"],
            json!([])
        );
        let sources = client.call("sync.status", json!({}), false).await.unwrap();
        assert_eq!(sources["sources"][0]["collection_enabled"], false);
        if restart == 0 {
            let registered = client
                .call("project.create", json!({"root":project}), false)
                .await
                .unwrap();
            let pid = registered["id"].as_str().unwrap();
            let run = client
                .call(
                    "activity.join",
                    json!({"project_id":pid,"harness":"dsh","session_id":"dsh-test","cwd":project}),
                    false,
                )
                .await
                .unwrap();
            let policy = client
                .call("project.sharing.get", json!({"project_id":pid}), false)
                .await
                .unwrap();
            client
                .call(
                    "project.sharing.set",
                    json!({"project_id":pid,"enabled":true,"base_revision":policy["revision"]}),
                    false,
                )
                .await
                .unwrap();
            for kind in AGENT_HARNESSES {
                let mut reader = DaemonClient::new(
                    Some(&home),
                    Scope {
                        project_id: if *kind == "antigravity" {
                            None
                        } else {
                            Some(pid.into())
                        },
                        all: if *kind == "antigravity" {
                            Some(true)
                        } else {
                            None
                        },
                        receiver: Some(kind.to_string()),
                        ..Default::default()
                    },
                );
                reader
                    .call("project.context", json!({"project_id":pid}), false)
                    .await
                    .unwrap();
                assert_eq!(
                    reader
                        .call("agents.settings.get", json!({}), false)
                        .await
                        .unwrap_err()
                        .code,
                    "FORBIDDEN"
                );
                value = client
                    .call(
                        "agents.settings.set",
                        json!({"harness":kind,"share":false,"base_revision":value["revision"]}),
                        false,
                    )
                    .await
                    .unwrap();
                for (method, params) in [
                    ("project.context", json!({"project_id":pid})),
                    ("sessions.list", json!({})),
                    ("sessions.read", json!({"uid":"missing"})),
                    ("sessions.search", json!({"q":"history"})),
                ] {
                    assert_eq!(
                        reader.call(method, params, false).await.unwrap_err().code,
                        "AGENT_PAUSED"
                    );
                }
                assert_eq!(
                    client
                        .call("integration.status", json!({"project_id":pid}), false)
                        .await
                        .unwrap()["clients"][kind]["paused"],
                    true
                );
                assert_eq!(
                    client
                        .call(
                            "integration.connect",
                            json!({"project_id":pid,"harness":kind,"base_revision":1}),
                            false
                        )
                        .await
                        .unwrap_err()
                        .code,
                    "AGENT_PAUSED"
                );
                if *kind == "codex" {
                    assert_eq!(client.call("hook.codex", json!({"project_id":pid,"input":{"hook_event_name":"SessionStart","session_id":"codex-test","cwd":project}}), false).await.unwrap(), json!({}));
                }
                if *kind == "dsh" {
                    assert_eq!(
                        client
                            .call(
                                "sharing.check",
                                json!({"run_id":run["run_id"],"adapter_version":"test"}),
                                false
                            )
                            .await
                            .unwrap()["enabled"],
                        false
                    );
                    assert_eq!(
                        client
                            .call(
                                "sharing.prepare",
                                json!({"run_id":run["run_id"],"revision":1,"provided":true}),
                                false
                            )
                            .await
                            .unwrap()["accepted"],
                        false
                    );
                }
                value = client
                    .call(
                        "agents.settings.set",
                        json!({"harness":kind,"share":true,"base_revision":value["revision"]}),
                        false,
                    )
                    .await
                    .unwrap();
                reader
                    .call("project.context", json!({"project_id":pid}), false)
                    .await
                    .unwrap();
            }
            assert_eq!(
                client
                    .call(
                        "agents.settings.set",
                        json!({"harness":"codex","share":false,"base_revision":0}),
                        false
                    )
                    .await
                    .unwrap_err()
                    .code,
                "CONFLICT"
            );
            value = client
                .call(
                    "agents.settings.set",
                    json!({"harness":"codex","collect":true,"base_revision":value["revision"]}),
                    false,
                )
                .await
                .unwrap();
            timeout(Duration::from_secs(5), async {
                loop {
                    let list = client
                        .call("sessions.list", json!({}), false)
                        .await
                        .unwrap();
                    if list["sessions"].as_array().unwrap().len() == 1 {
                        break;
                    }
                    sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .unwrap();
            client
                .call(
                    "agents.settings.set",
                    json!({"harness":"codex","collect":false,"base_revision":value["revision"]}),
                    false,
                )
                .await
                .unwrap();
        } else {
            let history = client
                .call(
                    "sessions.read",
                    json!({"uid":format!("codex-local:{session}"),"messages_only":true}),
                    false,
                )
                .await
                .unwrap();
            assert_eq!(history["events"][0]["text"], "Native Agent history");
        }
        client
            .call("daemon.stop", Value::Null, false)
            .await
            .unwrap();
        timeout(Duration::from_secs(5), daemon)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
    }
    fs::remove_dir_all(temp).unwrap();
}
