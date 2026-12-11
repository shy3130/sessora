//! Playwright launches this example against a disposable center. Fixture writes
//! run through stdin and the real store; the browser uses the public Rust UI.
use std::{env, path::Path, time::Duration};

use serde_json::{json, Value};
use sessora_core::{config::paths, types::Scope};
use sessora_daemon::{client::DaemonClient, run_daemon, DaemonOptions};
use sessora_store::Store;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    time::{sleep, timeout},
};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [home, user] = args.as_slice() else {
        return Err("Expected fixture center and user directories".into());
    };
    let p = paths(Some(home));
    if Path::new(&p.db).exists() || Path::new(&p.socket).exists() {
        return Err("A UI test fixture requires a fresh center".into());
    }
    let store = Store::open(&p.db, false)?;
    let mut daemon = tokio::spawn({
        let home = home.clone();
        let integration_user_home = Some(user.clone());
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
    timeout(Duration::from_secs(5), async {
        while !Path::new(&p.socket).exists() && !daemon.is_finished() {
            sleep(Duration::from_millis(10)).await;
        }
    })
    .await?;
    if daemon.is_finished() {
        return daemon.await?.map_err(Into::into);
    }

    let scope = Scope::admin_scope();
    let mut stdout = tokio::io::stdout();
    stdout.write_all(b"ready\n").await?;
    stdout.flush().await?;
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    loop {
        tokio::select! {
            result = &mut daemon => return result?.map_err(Into::into),
            line = lines.next_line() => {
                let Some(line) = line? else { break; };
                let request: Value = serde_json::from_str(&line)?;
                let method = request["method"].as_str().unwrap_or_default();
                let response = match store.dispatch(method, &request["params"], &scope) {
                    Ok(result) => json!({ "result": result }),
                    Err(error) => json!({ "error": error.code, "message": error.message }),
                };
                stdout.write_all(format!("{response}\n").as_bytes()).await?;
                stdout.flush().await?;
            }
        }
    }
    DaemonClient::new(Some(home), scope)
        .call("daemon.stop", json!({}), false)
        .await?;
    daemon.await??;
    Ok(())
}
